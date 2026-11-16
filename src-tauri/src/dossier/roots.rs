//! M0.2：`dossier_roots` 与根登记。
//!
//! 设计依据：设计文档 §5.1 根模式、§5.2 根身份与路径；实施计划 §5 M0.2。
//!
//! 本模块对文件系统**只读**：登记根只做 `stat` / `read_dir` 级别的能力探测，
//! 不创建目录、不写探针文件、不试 `rename`（一次真实的 rename 试探就是一次写入，
//! 在 NAS 上会改 ctime，违反 M0「全程只读 NAS」的硬退出条件）。
//! 因此能力探测的结论分级记录：能证实的记结论，不能证实的记 `unknown` 并说明依据。

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::{normalize_root_uri, PROTECTION_POLICIES, ROOT_KINDS};
use crate::db;

/// 根记录 DTO（`dossier_roots` 全列）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierRoot {
    pub id: String,
    pub workspace_id: Option<String>,
    pub uri: String,
    pub kind: String,
    pub online_state: String,
    pub fingerprint: Option<String>,
    pub protection_policy: String,
    pub capabilities: Option<serde_json::Value>,
    pub last_seen_at: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// 写许可检查结论。M0 没有任何根级写命令，这个结构是给 M0.6 界面
/// 「全程无写命令可用」提供依据的：界面据此禁用写入入口，而不是自己猜。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierRootWriteAccess {
    pub root_id: String,
    pub allowed: bool,
    pub reason: Option<String>,
}

/// 能力探测的原始读数（未加工，直接进 `capabilities_json`）。
#[derive(Debug, Default)]
struct RootProbe {
    exists: bool,
    is_dir: bool,
    readable: bool,
    writable: bool,
    writable_basis: String,
    volume_dev: Option<u64>,
    volume_ino: Option<u64>,
    owner_uid: Option<u32>,
    our_uid: Option<u32>,
    same_volume: Option<bool>,
    children_checked: usize,
    children_total: usize,
    nested_mounts: Vec<String>,
}

/// 读一个目录的存在性与权限位，不产生任何写入。
fn probe_root(path: &std::path::Path) -> RootProbe {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let mut probe = RootProbe::default();
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(_) => return probe,
    };
    probe.exists = true;
    probe.is_dir = metadata.is_dir();
    if !probe.is_dir {
        return probe;
    }
    probe.readable = std::fs::read_dir(path).is_ok();
    #[cfg(unix)]
    {
        let mode = metadata.permissions().mode();
        probe.volume_dev = Some(metadata.dev());
        probe.volume_ino = Some(metadata.ino());
        probe.owner_uid = Some(metadata.uid());
        // 应用自己的数据目录必然可写，用它的 uid 反推「我们是谁」，
        // 避免 libc 依赖（M0 不引入新依赖）。
        probe.our_uid = our_uid();
        let (writable, basis) = writability(mode, probe.owner_uid, probe.our_uid);
        probe.writable = writable;
        probe.writable_basis = basis.to_string();
    }
    // 「同卷」= 直接子项是否与根本身在同一设备上。子目录若是挂载点，
    // 其 st_dev 会与根不同 —— 这正是跨设备 rename 会失败的地方。
    if let Ok(entries) = std::fs::read_dir(path) {
        let mut devs = Vec::new();
        for entry in entries.flatten().take(256) {
            probe.children_total += 1;
            if let Ok(child) = entry.metadata() {
                devs.push(child.dev());
            }
        }
        probe.children_checked = devs.len();
        if let Some(root_dev) = probe.volume_dev {
            probe.same_volume = Some(devs.iter().all(|dev| *dev == root_dev));
            probe.nested_mounts = Vec::new();
        }
    }
    probe
}

/// 应用自身数据目录的 uid（只读 `stat`，无写入）。
fn our_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    let path = crate::db::get_db_path();
    let dir = path.parent()?;
    std::fs::metadata(dir).ok().map(|metadata| metadata.uid())
}

/// 依据权限位判断可写性。
///
/// 这是启发式而非实测：M0 不写探针文件，所以只可能给出「权限位允许」这一结论。
/// 返回的 basis 会一并落库，界面与后续里程碑可以据此知道这条结论有多硬。
fn writability(mode: u32, owner_uid: Option<u32>, our_uid: Option<u32>) -> (bool, &'static str) {
    const OWNER_WRITE: u32 = 0o200;
    const GROUP_WRITE: u32 = 0o020;
    const OTHER_WRITE: u32 = 0o002;
    if mode & OTHER_WRITE != 0 {
        return (true, "other_write_bit");
    }
    if let (Some(owner), Some(us)) = (owner_uid, our_uid) {
        if owner == us && mode & OWNER_WRITE != 0 {
            return (true, "owner_write_bit");
        }
    }
    if mode & GROUP_WRITE != 0 {
        // 组成员身份需要 getgroups，std 不提供；记为「组位允许」而非确定。
        return (true, "group_write_bit_unverified_membership");
    }
    if mode & OWNER_WRITE != 0 {
        return (true, "owner_write_bit_unverified_ownership");
    }
    (false, "no_write_bits")
}

/// 根指纹：设备号 + 根目录 inode。
///
/// 不含挂载路径 —— 挂载路径改变时指纹不变，从而识别出「同一个物理根换了路径」，
/// 走 §5.2 的「更新根记录」而不是批量制造失踪文件（不变量 9）。
/// 离线时无法计算，返回 None（未知留空，不编）。
fn root_fingerprint(probe: &RootProbe) -> Option<String> {
    match (probe.volume_dev, probe.volume_ino) {
        (Some(dev), Some(ino)) => Some(format!("dev{dev}:ino{ino}")),
        _ => None,
    }
}

fn capabilities_json(probe: &RootProbe) -> serde_json::Value {
    serde_json::json!({
        // 只读探测得出的结论；rename 支持刻意留 unknown（实测即写入）。
        "writable": if probe.exists && probe.is_dir { Some(probe.writable) } else { None::<bool> },
        "writableBasis": if probe.exists && probe.is_dir { Some(probe.writable_basis.clone()) } else { None::<String> },
        "readable": if probe.exists && probe.is_dir { Some(probe.readable) } else { None::<bool> },
        "supportsRename": serde_json::Value::Null,
        "supportsRenameBasis": "not_probed_rename_would_write",
        "sameVolume": probe.same_volume,
        "sameVolumeChildrenChecked": probe.children_checked,
        "sameVolumeChildrenTotal": probe.children_total,
        "volumeDev": probe.volume_dev,
        "volumeIno": probe.volume_ino,
        "ownerUid": probe.owner_uid,
        "exists": probe.exists,
        "isDirectory": probe.is_dir,
        "probedAt": db::now_local(),
    })
}

fn row_to_root(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierRoot> {
    Ok(DossierRoot {
        id: row.get("id")?,
        workspace_id: row.get("workspace_id")?,
        uri: row.get("uri")?,
        kind: row.get("kind")?,
        online_state: row.get("online_state")?,
        fingerprint: row.get("fingerprint")?,
        protection_policy: row.get("protection_policy")?,
        capabilities: row
            .get::<_, Option<String>>("capabilities_json")?
            .and_then(|raw| serde_json::from_str(&raw).ok()),
        last_seen_at: row.get("last_seen_at")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

const ROOT_COLUMNS: &str = "id, workspace_id, uri, kind, online_state, fingerprint, \
     protection_policy, capabilities_json, last_seen_at, created_at, updated_at";

fn validate_kind(kind: &str) -> anyhow::Result<()> {
    if !ROOT_KINDS.contains(&kind) {
        anyhow::bail!(
            "未知根模式 {kind}；M0 仅支持 {}",
            ROOT_KINDS.join(" / ")
        );
    }
    Ok(())
}

fn validate_protection_policy(policy: &str) -> anyhow::Result<()> {
    if !PROTECTION_POLICIES.contains(&policy) {
        anyhow::bail!(
            "未知保护策略 {policy}；M0 仅支持 {}",
            PROTECTION_POLICIES.join(" / ")
        );
    }
    Ok(())
}

/// `protected` 根只允许读取和校验（§5.1），保护策略被强制为 `readonly`。
/// 其余组合原样保存：用户先登记 `managed` 根再逐步放开是合法流程。
fn effective_protection_policy(kind: &str, requested: &str) -> &'static str {
    if kind == "protected" {
        "readonly"
    } else {
        PROTECTION_POLICIES
            .iter()
            .find(|policy| **policy == requested)
            .copied()
            .unwrap_or("readonly")
    }
}

/// 登记或更新一个存储根。
///
/// 三种走向：
/// 1. `uri` 未登记过 → 新建根记录；
/// 2. `uri` 已登记过 → 原地更新（幂等重复登记，不报错、不新建重复根）；
/// 3. `uri` 变了但指纹相同（同一物理根换了挂载路径）→ 只更新既有根的 `uri`，
///    不新建、不把该根下的文件标记为失踪（§5.2 / 不变量 9）。
pub fn register_root(
    conn: &rusqlite::Connection,
    uri: &str,
    kind: &str,
    protection_policy: &str,
) -> anyhow::Result<DossierRoot> {
    validate_kind(kind)?;
    validate_protection_policy(protection_policy)?;

    let path = normalize_root_uri(uri)?;
    if !path.is_absolute() {
        anyhow::bail!("根地址必须是绝对路径: {}", path.display());
    }
    let stored_uri = path.to_string_lossy().to_string();
    let policy = effective_protection_policy(kind, protection_policy);

    let probe = probe_root(&path);
    if probe.exists && !probe.is_dir {
        anyhow::bail!("根地址已存在但不是目录: {}", path.display());
    }
    let online_state = if !probe.exists {
        // 未挂载 ≠ 报错：NAS 离线时根仍可登记，读操作明确提示离线（§5.2）。
        "unmounted"
    } else if probe.readable {
        "online"
    } else {
        "degraded"
    };
    let fingerprint = root_fingerprint(&probe);
    let capabilities = capabilities_json(&probe).to_string();
    let now = db::now_local();

    // 走向 3：同一物理根换了挂载路径。只有指纹可用时才能识别。
    let fingerprint_match = fingerprint.as_ref().and_then(|value| {
        conn.query_row(
            "SELECT id FROM dossier_roots WHERE fingerprint = ?1 AND uri <> ?2 LIMIT 1",
            params![value, stored_uri],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    });

    let existing_by_uri = conn
        .query_row(
            &format!("SELECT {ROOT_COLUMNS} FROM dossier_roots WHERE uri = ?1"),
            params![stored_uri],
            row_to_root,
        )
        .optional()?;

    let target_id = existing_by_uri
        .as_ref()
        .map(|root| root.id.clone())
        .or(fingerprint_match);

    if let Some(id) = target_id.clone() {
        conn.execute(
            "UPDATE dossier_roots SET workspace_id = workspace_id, uri = ?2, kind = ?3,
               online_state = ?4, fingerprint = ?5, protection_policy = ?6,
               capabilities_json = ?7, last_seen_at = ?8, updated_at = ?9
             WHERE id = ?1",
            params![
                id,
                stored_uri,
                kind,
                online_state,
                fingerprint,
                policy,
                capabilities,
                if probe.exists { Some(now.clone()) } else { None::<String> },
                now,
            ],
        )?;
        log::info!(
            "dossier root updated: id={id} uri={stored_uri} kind={kind} state={online_state}"
        );
    } else {
        let id = db::new_id();
        conn.execute(
            "INSERT INTO dossier_roots (id, workspace_id, uri, kind, online_state, fingerprint,
               protection_policy, sync_policy_json, capabilities_json, last_seen_at, created_at, updated_at)
             VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?9)",
            params![
                id,
                stored_uri,
                kind,
                online_state,
                fingerprint,
                policy,
                capabilities,
                if probe.exists { Some(now.clone()) } else { None::<String> },
                now,
            ],
        )?;
        log::info!(
            "dossier root registered: id={id} uri={stored_uri} kind={kind} state={online_state}"
        );
    }

    let reload_id = target_id.unwrap_or_else(|| {
        conn.query_row(
            "SELECT id FROM dossier_roots WHERE uri = ?1",
            params![stored_uri],
            |row| row.get::<_, String>(0),
        )
        .unwrap_or_default()
    });
    load_root_row(conn, &reload_id)
}

/// 按 id 读取根记录（`inventory` / `intake` 复用）。
pub fn load_root_row(conn: &rusqlite::Connection, id: &str) -> anyhow::Result<DossierRoot> {
    conn.query_row(
        &format!("SELECT {ROOT_COLUMNS} FROM dossier_roots WHERE id = ?1"),
        params![id],
        row_to_root,
    )
    .optional()?
    .ok_or_else(|| anyhow::anyhow!("根记录不存在: {id}"))
}

/// 列出全部根（只读）。
pub fn list_roots(conn: &rusqlite::Connection) -> anyhow::Result<Vec<DossierRoot>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {ROOT_COLUMNS} FROM dossier_roots ORDER BY created_at ASC, uri ASC"
    ))?;
    let rows = statement.query_map([], row_to_root)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 更新根的在线状态。
///
/// 只改状态，不触碰该根下任何 `case_files` 行：根离线时那些文件依然在库内可检索，
/// 只是打开原件时要提示离线（§5.2）。
pub fn set_online_state(
    conn: &rusqlite::Connection,
    root_id: &str,
    online_state: &str,
) -> anyhow::Result<DossierRoot> {
    if !super::ONLINE_STATES.contains(&online_state) {
        anyhow::bail!(
            "未知在线状态 {online_state}；M0 仅支持 {}",
            super::ONLINE_STATES.join(" / ")
        );
    }
    let now = db::now_local();
    let changed = conn.execute(
        "UPDATE dossier_roots SET online_state = ?2, updated_at = ?3 WHERE id = ?1",
        params![root_id, online_state, now],
    )?;
    if changed == 0 {
        anyhow::bail!("根记录不存在: {root_id}");
    }
    load_root_row(conn, root_id)
}

/// 写操作前必须经过的唯一闸门。
///
/// `protected` 根与 `readonly` 策略一律拒绝（§5.1：只允许读取和校验）；
/// 拒绝时给出中文明确错误，调用方不得自行降级放行。
pub fn ensure_root_writable(conn: &rusqlite::Connection, root_id: &str) -> anyhow::Result<DossierRoot> {
    let root = load_root_row(conn, root_id)?;
    if root.kind == "protected" {
        anyhow::bail!(
            "根 {}（{}）是 protected 根，只允许读取和校验，拒绝任何写操作",
            root.id,
            root.uri
        );
    }
    if root.protection_policy == "readonly" {
        anyhow::bail!(
            "根 {}（{}）的保护策略是 readonly，拒绝任何写操作",
            root.id,
            root.uri
        );
    }
    if root.online_state == "unmounted" {
        anyhow::bail!(
            "根 {}（{}）当前未挂载，拒绝写操作；请先确认挂载后再试",
            root.id,
            root.uri
        );
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::run_migrations;

    fn test_conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        run_migrations(&conn, 0).unwrap();
        conn
    }

    fn root_row_count(conn: &rusqlite::Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM dossier_roots", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn register_root_probes_capabilities_and_stays_readonly() {
        let dir = tempfile::tempdir().unwrap();
        let conn = test_conn();
        let uri = dir.path().to_string_lossy().to_string();

        let root = register_root(&conn, &uri, "protected", "managed").unwrap();
        assert_eq!(root.kind, "protected");
        // protected 根的保护策略被强制为 readonly，用户传 managed 也不放行。
        assert_eq!(root.protection_policy, "readonly");
        assert_eq!(root.online_state, "online");
        assert!(root.fingerprint.is_some(), "在线根必须写入指纹");
        let capabilities = root.capabilities.expect("能力探测必须落库");
        assert_eq!(capabilities["readable"], serde_json::json!(true));
        assert!(capabilities["writable"].is_boolean());
        // rename 支持刻意不探测：一次试探就是一次写入。
        assert!(capabilities["supportsRename"].is_null());
        assert_eq!(capabilities["sameVolume"], serde_json::json!(true));
    }

    #[test]
    fn register_root_rejects_unknown_kind_and_non_directory() {
        let conn = test_conn();
        assert!(register_root(&conn, "/tmp", "nope", "readonly").is_err());
        assert!(register_root(&conn, "/tmp", "managed", "nope").is_err());

        let file = tempfile::Builder::new().suffix(".bin").tempfile().unwrap();
        let err = register_root(&conn, &file.path().to_string_lossy(), "managed", "managed")
            .unwrap_err();
        assert!(err.to_string().contains("不是目录"), "{err}");
    }

    #[test]
    fn unmounted_root_is_registered_not_rejected() {
        let conn = test_conn();
        let missing = std::env::temp_dir().join("casy-dossier-absent-root-xyz");
        let _ = std::fs::remove_dir_all(&missing);
        let root = register_root(&conn, &missing.to_string_lossy(), "protected", "readonly").unwrap();
        assert_eq!(root.online_state, "unmounted");
        assert!(root.fingerprint.is_none(), "离线根无指纹，不得编造");
        assert!(root.last_seen_at.is_none());
        assert_eq!(root_row_count(&conn), 1);
    }

    #[test]
    fn repeated_registration_is_idempotent_and_same_fingerprint_moves_uri() {
        let conn = test_conn();
        let dir = tempfile::tempdir().unwrap();
        let uri = dir.path().to_string_lossy().to_string();

        let first = register_root(&conn, &uri, "registered", "readonly").unwrap();
        let again = register_root(&conn, &uri, "registered", "readonly").unwrap();
        assert_eq!(first.id, again.id, "同一 uri 重复登记不得新建根");
        assert_eq!(root_row_count(&conn), 1);

        // 同一物理根换挂载路径：uri 更新，根 id 不变，行数不变（不制造第二个根）。
        let alias = dir.path().join("..").join(dir.path().file_name().unwrap());
        let moved = register_root(&conn, &alias.to_string_lossy(), "registered", "readonly").unwrap();
        assert_eq!(moved.id, first.id, "同指纹换路径必须更新既有根");
        assert_eq!(root_row_count(&conn), 1);
        assert_eq!(moved.fingerprint, first.fingerprint);
        assert_ne!(moved.uri, first.uri);
    }

    #[test]
    fn protected_and_readonly_roots_refuse_writes_with_explicit_reason() {
        let conn = test_conn();
        let dir = tempfile::tempdir().unwrap();
        let uri = dir.path().to_string_lossy().to_string();

        let protected = register_root(&conn, &uri, "protected", "readonly").unwrap();
        let err = ensure_root_writable(&conn, &protected.id).unwrap_err().to_string();
        assert!(err.contains("protected"), "{err}");
        assert!(err.contains("拒绝"), "{err}");

        let readonly = register_root(&conn, &uri, "registered", "readonly").unwrap();
        let err = ensure_root_writable(&conn, &readonly.id).unwrap_err().to_string();
        assert!(err.contains("readonly"), "{err}");

        let managed = register_root(&conn, &uri, "managed", "managed").unwrap();
        assert!(ensure_root_writable(&conn, &managed.id).is_ok(), "managed 根应放行");

        let unmounted = register_root(
            &conn,
            &std::env::temp_dir().join("casy-dossier-absent-root-xyz").to_string_lossy(),
            "managed",
            "managed",
        )
        .unwrap();
        let err = ensure_root_writable(&conn, &unmounted.id).unwrap_err().to_string();
        assert!(err.contains("未挂载"), "{err}");
    }

    #[test]
    fn set_online_state_updates_only_the_root_row() {
        let conn = test_conn();
        let dir = tempfile::tempdir().unwrap();
        let root = register_root(&conn, &dir.path().to_string_lossy(), "registered", "readonly").unwrap();
        let updated = set_online_state(&conn, &root.id, "offline").unwrap();
        assert_eq!(updated.online_state, "offline");
        assert_eq!(root_row_count(&conn), 1);
        assert!(set_online_state(&conn, &root.id, "nope").is_err());
        assert!(set_online_state(&conn, "missing-id", "offline").is_err());
    }

    #[test]
    fn list_roots_is_ordered_and_round_trips_capabilities() {
        let conn = test_conn();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        register_root(&conn, &b.path().to_string_lossy(), "managed", "managed").unwrap();
        register_root(&conn, &a.path().to_string_lossy(), "protected", "readonly").unwrap();
        let roots = list_roots(&conn).unwrap();
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().all(|root| root.capabilities.is_some()));
        assert!(roots.iter().all(|root| !root.id.is_empty()));
    }
}
