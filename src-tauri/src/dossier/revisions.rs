//! M2.1–M2.3 版本四分离与定稿保护。
//!
//! 设计依据：设计文档 §3.3；实施计划 §7 M2.1 / M2.2 / M2.3。
//!
//! 本模块的硬边界：
//! - **版本四分离**（M2.2）。这四件事必须分开，合在一起就会出错：
//!   1. 原地保存 vs 打快照。默认原地保存**不升文件版本号**（NetDocuments 模式：
//!      "Using regular Save (Ctrl+S) does not create a new version. It simply
//!      updates the document in place"）。只有显式 check-in 才产生新 revision。
//!   2. major/minor **由用户在 check-in 时选**，不是系统自动决定（LogicalDOC /
//!      OpenKM 模式）。系统自动决定的版本号会把编辑历史变成猜谜。
//!   3. 元数据双计数器。`metadata_version` 任何变更都递增；文件版本仅新版本时递增。
//!      少了这一条，"只改个案号，文件版本号就从 3 跳到 4"。
//!   4. 版本来源 `source` 四值：manual / auto / export / revert。
//! - **回滚建模为新 revision**（Flare Online 模式）。回滚不是把 v5 改回 v3，
//!   而是产生一个新 revision：内容等于 v3，`supersedes_id` 指向 v3，
//!   `reverted_from_id` 记下 v5。**回滚这个动作本身不能被回滚抹掉**——作者、
//!   说明、时间三件套都是新的，所以再次回滚只是再加一行。
//! - **修改说明强制**。定稿类操作必须填 `change_note`，不允许默认占位文本
//!   （Perforce 模式：Description 是 mandatory，且 "must be changed before
//!   submission"）。占位文本比没有说明更危险，因为它看起来像说明。
//! - **不可篡改与不可删除是两个独立开关**（不变量 17 / Worldox F-Lock 教训）。
//!   见 [`is_immutable`] 与 [`is_undeletable`]——两个函数，不是一个 if。
//! - **未知留空**。`version_label_raw` 没有证据就留空，不用 mtime / 文件名 /
//!   当前位置猜版本号。

use crate::db;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

// ── 枚举 ─────────────────────────────────────────────────────────────────────

/// 版本来源（`dossier_revisions.source`）。
pub const REVISION_SOURCES: [&str; 4] = ["manual", "auto", "export", "revert"];

/// 定稿三档（`dossier_revisions.protection`）。
pub const PROTECTION_LEVELS: [&str; 3] = ["none", "final", "regulatory"];

/// 版本顺序依据（`dossier_revisions.order_basis`）。
pub const ORDER_BASES: [&str; 4] = ["checkin_time", "version_label", "blob_hash", "user_set"];

/// **不可篡改开关**。与不可删除各自独立（Worldox F-Lock 教训：把两件事
/// 做成一个开关，就会出现"能改但不能删"或"不能改但能删"这两种都要命的组合）。
///
/// `regulatory`：内容与元数据均不可改。
pub fn is_immutable(protection: &str) -> bool {
    protection == "regulatory"
}

/// **不可删除开关**。`final` 与 `regulatory` 都不可删——定稿的意义就是
/// "这一版要一直在"，只有"能不能改"的差别。
pub fn is_undeletable(protection: &str) -> bool {
    matches!(protection, "final" | "regulatory")
}

/// 默认占位文本清单。填这些等于没填（Perforce 的 "must be changed before
/// submission" 就是这么来的：默认值会被一路提交上去）。
const PLACEHOLDER_NOTES: [&str; 10] = [
    "无", "无说明", "none", "n/a", "na", "-", "--", "test", "测试", "asdf",
];

fn change_note_is_placeholder(note: &str) -> bool {
    let trimmed = note.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_lowercase();
    PLACEHOLDER_NOTES.iter().any(|p| lower == *p)
}

// ── 数据结构 ─────────────────────────────────────────────────────────────────

const REVISION_COLUMNS: &str = "
    id, document_id, file_id, blob_sha256,
    version_major, version_minor, version_label_raw, version_sort, order_basis,
    scope_hash, supersedes_id, reverted_from_id,
    author, change_note, source, protection, metadata_version, metadata_status,
    created_at, updated_at
";

/// 一条版本记录（`dossier_revisions` 全列）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierRevision {
    pub id: String,
    pub document_id: Option<String>,
    pub file_id: Option<String>,
    pub blob_sha256: Option<String>,
    /// 文件版本号 major。**用户在 check-in 时选**，不是系统自动决定。
    pub version_major: i64,
    /// 文件版本号 minor。
    pub version_minor: i64,
    /// 原文里的版本串。未核定就留空（不变量 3）。
    pub version_label_raw: Option<String>,
    pub version_sort: Option<String>,
    pub order_basis: String,
    /// 范围指纹：`V2` 不证明范围不变（§3.3）。
    pub scope_hash: Option<String>,
    /// 本版取代的版本。普通 check-in 指向前一版；回滚时指向被回滚到的版本。
    pub supersedes_id: Option<String>,
    /// 仅 `source='revert'` 有值：回滚前的那一版。
    pub reverted_from_id: Option<String>,
    pub author: Option<String>,
    pub change_note: Option<String>,
    pub source: String,
    pub protection: String,
    /// 元数据双计数器的元数据一侧：这一版每次被原地改动都 +1（内容或元数据），
    /// 新建 revision 时重置为 1。文件版本号**不因此变化**。
    pub metadata_version: i64,
    pub metadata_status: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// 版本查询条件。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierRevisionQuery {
    pub document_id: Option<String>,
    pub file_id: Option<String>,
    pub blob_sha256: Option<String>,
    /// 只列某一档保护的
    pub protection: Option<String>,
    /// 只列某一来源的（`revert` 就是"所有回滚事件"）
    pub source: Option<String>,
    /// 是否包含被取代的旧版。默认 false = 只给当前链。
    pub include_superseded: Option<bool>,
    pub limit: Option<i64>,
}

/// check-in（存为新版本）的输入。
#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierCheckInInput {
    pub document_id: Option<String>,
    pub file_id: Option<String>,
    /// 这一版的内容。NULL = 纯元数据版本（允许，但要说明）。
    pub blob_sha256: Option<String>,
    /// **必填**：用户选的 major/minor。系统不给默认值（M2.2 第 2 条）。
    pub version_major: i64,
    pub version_minor: i64,
    /// 原文版本串，有就填，没有就留空。
    pub version_label_raw: Option<String>,
    pub order_basis: Option<String>,
    pub scope_hash: Option<String>,
    pub author: Option<String>,
    /// 定稿类操作必填（M2.2 修改说明强制）。
    pub change_note: Option<String>,
    /// 默认 `manual`。
    pub source: Option<String>,
    /// 默认 `none`。
    pub protection: Option<String>,
}

/// 原地保存的输入。**没有版本号字段**——那正是重点。
#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierInPlaceSaveInput {
    pub file_id: String,
    /// 原地保存后的内容。NULL = 只改元数据。
    pub blob_sha256: Option<String>,
    pub author: Option<String>,
    /// 改了什么。原地保存同样要说一句，否则这一版的历史只剩一个计数器。
    pub change_note: Option<String>,
}

/// 回滚的输入。
#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierRevertInput {
    /// 回滚到哪一版。
    pub target_revision_id: String,
    pub author: Option<String>,
    /// **必填**：为什么退回去。
    pub change_note: Option<String>,
    /// 退回去之后这一版的保护档位。默认继承目标版本的档位。
    pub protection: Option<String>,
}

/// 元数据变更的输入。**没有版本号字段，也不产生新 revision。**
#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierMetadataPatch {
    pub document_id: Option<String>,
    pub scope_hash: Option<String>,
    pub version_label_raw: Option<String>,
    pub metadata_status: Option<String>,
    pub author: Option<String>,
    /// 改了什么。必填——"只改了个案号"也值得写一句。
    pub change_note: Option<String>,
}

// ── 读取 ─────────────────────────────────────────────────────────────────────

/// 版本链查询。默认只给当前链（不含被取代的旧版），按版本号降序。
pub fn list_revisions(
    conn: &rusqlite::Connection,
    query: &DossierRevisionQuery,
) -> Result<Vec<DossierRevision>, anyhow::Error> {
    let mut sql = format!("SELECT {REVISION_COLUMNS} FROM dossier_revisions WHERE 1 = 1");
    let mut conditions: Vec<String> = Vec::new();
    let mut params_vec: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

    if let Some(document_id) = &query.document_id {
        conditions.push("document_id = ?".to_string());
        params_vec.push(Box::new(document_id.clone()));
    }
    if let Some(file_id) = &query.file_id {
        conditions.push("file_id = ?".to_string());
        params_vec.push(Box::new(file_id.clone()));
    }
    if let Some(blob) = &query.blob_sha256 {
        conditions.push("blob_sha256 = ?".to_string());
        params_vec.push(Box::new(blob.clone()));
    }
    if let Some(protection) = &query.protection {
        conditions.push("protection = ?".to_string());
        params_vec.push(Box::new(protection.clone()));
    }
    if let Some(source) = &query.source {
        conditions.push("source = ?".to_string());
        params_vec.push(Box::new(source.clone()));
    }
    // 默认只给当前链：被自己后继取代掉的版本不进列表，
    // 否则"这一版还在不在"要在界面上重算一遍。
    if !query.include_superseded.unwrap_or(false) {
        conditions.push(
            "id NOT IN (SELECT supersedes_id FROM dossier_revisions WHERE supersedes_id IS NOT NULL)"
                .to_string(),
        );
    }
    if !conditions.is_empty() {
        sql.push_str(" AND ");
        sql.push_str(&conditions.join(" AND "));
    }
    sql.push_str(" ORDER BY version_major DESC, version_minor DESC, created_at DESC");
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    sql.push_str(&format!(" LIMIT {limit}"));

    let mut statement = conn.prepare(&sql)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(params_vec), |row| {
            Ok(DossierRevision {
                id: row.get("id")?,
                document_id: row.get("document_id")?,
                file_id: row.get("file_id")?,
                blob_sha256: row.get("blob_sha256")?,
                version_major: row.get("version_major")?,
                version_minor: row.get("version_minor")?,
                version_label_raw: row.get("version_label_raw")?,
                version_sort: row.get("version_sort")?,
                order_basis: row.get("order_basis")?,
                scope_hash: row.get("scope_hash")?,
                supersedes_id: row.get("supersedes_id")?,
                reverted_from_id: row.get("reverted_from_id")?,
                author: row.get("author")?,
                change_note: row.get("change_note")?,
                source: row.get("source")?,
                protection: row.get("protection")?,
                metadata_version: row.get("metadata_version")?,
                metadata_status: row.get("metadata_status")?,
                created_at: row.get("created_at")?,
                updated_at: row.get("updated_at")?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 读一条版本。
pub fn load_revision(
    conn: &rusqlite::Connection,
    revision_id: &str,
) -> Result<DossierRevision, anyhow::Error> {
    let sql = format!("SELECT {REVISION_COLUMNS} FROM dossier_revisions WHERE id = ?1");
    conn.query_row(&sql, params![revision_id], |row| {
        Ok(DossierRevision {
            id: row.get("id")?,
            document_id: row.get("document_id")?,
            file_id: row.get("file_id")?,
            blob_sha256: row.get("blob_sha256")?,
            version_major: row.get("version_major")?,
            version_minor: row.get("version_minor")?,
            version_label_raw: row.get("version_label_raw")?,
            version_sort: row.get("version_sort")?,
            order_basis: row.get("order_basis")?,
            scope_hash: row.get("scope_hash")?,
            supersedes_id: row.get("supersedes_id")?,
            reverted_from_id: row.get("reverted_from_id")?,
            author: row.get("author")?,
            change_note: row.get("change_note")?,
            source: row.get("source")?,
            protection: row.get("protection")?,
            metadata_version: row.get("metadata_version")?,
            metadata_status: row.get("metadata_status")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
        })
    })
    .optional()?
    .ok_or_else(|| anyhow::anyhow!("版本记录不存在：{revision_id}"))
}

/// 某个文件实例的当前版本（链上版本号最高、且没被取代的那一条）。
pub fn head_revision(
    conn: &rusqlite::Connection,
    file_id: &str,
) -> Result<Option<DossierRevision>, anyhow::Error> {
    let revisions = list_revisions(
        conn,
        &DossierRevisionQuery {
            file_id: Some(file_id.to_string()),
            include_superseded: Some(false),
            limit: Some(1),
            ..Default::default()
        },
    )?;
    Ok(revisions.into_iter().next())
}

/// 某个文件实例的全部回滚事件。`source='revert'` 即"谁在什么时候退到了哪一版"。
pub fn list_reverts(
    conn: &rusqlite::Connection,
    file_id: &str,
) -> Result<Vec<DossierRevision>, anyhow::Error> {
    list_revisions(
        conn,
        &DossierRevisionQuery {
            file_id: Some(file_id.to_string()),
            source: Some("revert".to_string()),
            include_superseded: Some(true),
            limit: Some(500),
            ..Default::default()
        },
    )
}

// ── 校验 ─────────────────────────────────────────────────────────────────────

fn validate_source(source: &str) -> Result<(), anyhow::Error> {
    if !REVISION_SOURCES.contains(&source) {
        anyhow::bail!(
            "未知版本来源 {source}；只接受 {}",
            REVISION_SOURCES.join(" / ")
        );
    }
    Ok(())
}

fn validate_protection(protection: &str) -> Result<(), anyhow::Error> {
    if !PROTECTION_LEVELS.contains(&protection) {
        anyhow::bail!(
            "未知保护档位 {protection}；只接受 {}",
            PROTECTION_LEVELS.join(" / ")
        );
    }
    Ok(())
}

fn validate_order_basis(basis: &str) -> Result<(), anyhow::Error> {
    if !ORDER_BASES.contains(&basis) {
        anyhow::bail!("未知顺序依据 {basis}；只接受 {}", ORDER_BASES.join(" / "));
    }
    Ok(())
}

/// 定稿类操作的修改说明强制。**占位文本不算填了。**
fn require_change_note(note: &Option<String>, what: &str) -> Result<String, anyhow::Error> {
    let note = note.clone().unwrap_or_default();
    if change_note_is_placeholder(&note) {
        anyhow::bail!(
            "{what}必须填修改说明，且不能是占位文本（「无」「测试」「n/a」之类）。\
             没有说明的定稿，将来没人说得清它为什么是这样。"
        );
    }
    Ok(note.trim().to_string())
}

/// blob 必须登记过。没登记的内容不猜大小、不猜类型，直接拒。
fn assert_blob_known(conn: &rusqlite::Connection, blob: &str) -> Result<(), anyhow::Error> {
    let known: Option<i64> = conn
        .query_row(
            "SELECT size FROM dossier_blobs WHERE sha256 = ?1",
            params![blob],
            |row| row.get(0),
        )
        .optional()?;
    if known.is_none() {
        anyhow::bail!("内容 {blob} 未登记在 dossier_blobs，先登记再建版本");
    }
    Ok(())
}

/// 文件实例是否存在。
fn assert_file_known(conn: &rusqlite::Connection, file_id: &str) -> Result<(), anyhow::Error> {
    let known: Option<String> = conn
        .query_row(
            "SELECT id FROM case_files WHERE id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .optional()?;
    if known.is_none() {
        anyhow::bail!("文件实例不存在：{file_id}");
    }
    Ok(())
}

/// 定稿类操作指：定档（protection != none）与回滚。这两类不写清楚理由，
/// 将来说不清这一版为什么锁、为什么退。
fn is_finalizing(protection: &str) -> bool {
    protection != "none"
}

// ── 写 ───────────────────────────────────────────────────────────────────────

/// check-in：显式「存为新版本」。**版本号由调用方给**，系统不补默认值。
///
/// 与 [`save_in_place`] 的区别就在版本号：这里一定产生新 revision 并要求
/// 人选 major/minor；那边一定不产生新 revision 也一定不问版本号。
pub fn check_in(
    conn: &rusqlite::Connection,
    input: &DossierCheckInInput,
) -> Result<DossierRevision, anyhow::Error> {
    let source = input.source.clone().unwrap_or_else(|| "manual".to_string());
    validate_source(&source)?;
    let protection = input
        .protection
        .clone()
        .unwrap_or_else(|| "none".to_string());
    validate_protection(&protection)?;
    let order_basis = input
        .order_basis
        .clone()
        .unwrap_or_else(|| "checkin_time".to_string());
    validate_order_basis(&order_basis)?;

    if input.version_major < 1 || input.version_minor < 0 {
        anyhow::bail!("版本号不合法：major 从 1 起，minor 从 0 起");
    }
    if input.document_id.is_none() && input.file_id.is_none() {
        anyhow::bail!("一条版本至少要挂在一个 document 或一个文件实例上");
    }
    if let Some(file_id) = &input.file_id {
        assert_file_known(conn, file_id)?;
    }
    if let Some(blob) = &input.blob_sha256 {
        assert_blob_known(conn, blob)?;
    }

    // 定档必须写说明（M2.2 修改说明强制）。
    let note = if is_finalizing(&protection) {
        Some(require_change_note(&input.change_note, "定档")?)
    } else {
        match &input.change_note {
            Some(note) if !change_note_is_placeholder(note) => Some(note.trim().to_string()),
            _ => None,
        }
    };

    // 同一文件实例下版本号不得重复：重复的版本号会让"哪一版是新的"变成猜谜。
    if let Some(file_id) = &input.file_id {
        let clash: Option<String> = conn
            .query_row(
                "SELECT id FROM dossier_revisions
                 WHERE file_id = ?1 AND version_major = ?2 AND version_minor = ?3
                 LIMIT 1",
                params![file_id, input.version_major, input.version_minor],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(existing) = clash {
            anyhow::bail!(
                "文件 {file_id} 已经有 v{}.{} 了（{existing}）。版本号由你选，但选了就不能重。",
                input.version_major,
                input.version_minor
            );
        }
    }

    // 新版本取代当前链上版本号最高的那一条。
    let previous = match &input.file_id {
        Some(file_id) => head_revision(conn, file_id)?,
        None => None,
    };

    let id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_revisions
           (id, document_id, file_id, blob_sha256,
            version_major, version_minor, version_label_raw, version_sort, order_basis,
            scope_hash, supersedes_id, reverted_from_id,
            author, change_note, source, protection, metadata_version, metadata_status,
            created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7,
                 ?5 || '.' || ?6, ?8, ?9, ?10, NULL,
                 ?11, ?12, ?13, ?14, 1, 'unknown',
                 datetime('now','localtime'), datetime('now','localtime'))",
        params![
            id,
            input.document_id,
            input.file_id,
            input.blob_sha256,
            input.version_major,
            input.version_minor,
            input.version_label_raw,
            order_basis,
            input.scope_hash,
            previous.as_ref().map(|revision| revision.id.clone()),
            input.author,
            note,
            source,
            protection,
        ],
    )?;
    load_revision(conn, &id)
}

/// 原地保存：**不产生新 revision，不升文件版本号**（NetDocuments 模式）。
///
/// 只做两件事：把当前版本的内容指针改到新 blob，把 `metadata_version` +1。
/// `metadata_version` 是元数据双计数器里粗的那一头——"这一版被原地改过"
/// 与"改的是内容还是元数据"无关，所以两种改动都递增；文件版本号**不因此变化**，
/// 否则"只改个案号，文件版本号就从 3 跳到 4"。
pub fn save_in_place(
    conn: &rusqlite::Connection,
    input: &DossierInPlaceSaveInput,
) -> Result<DossierRevision, anyhow::Error> {
    assert_file_known(conn, &input.file_id)?;
    if let Some(blob) = &input.blob_sha256 {
        assert_blob_known(conn, blob)?;
    }
    let head = head_revision(conn, &input.file_id)?.ok_or_else(|| {
        anyhow::anyhow!(
            "文件 {} 还没有任何版本。第一次入库请用 check-in（显式选 major/minor），\
             不要用原地保存——没有第一版就无从谈「不升版本号」。",
            input.file_id
        )
    })?;
    if is_immutable(&head.protection) {
        anyhow::bail!(
            "当前版本 v{}.{} 是 {} 档：内容与元数据均不可改。要改就新 check-in 一版，\
             或者先由有权限的人把档位调低。",
            head.version_major,
            head.version_minor,
            head.protection
        );
    }
    if is_undeletable(&head.protection) && input.blob_sha256.is_some() {
        anyhow::bail!(
            "当前版本 v{}.{} 是 {} 档：这一版的内容已经定稿，不能再原地改写。\
             请显式「存为新版本」。",
            head.version_major,
            head.version_minor,
            head.protection
        );
    }
    // 原地保存也要说一句改了什么，否则这一版的历史只剩一个计数器。
    let note = match &input.change_note {
        Some(note) if !change_note_is_placeholder(note) => Some(note.trim().to_string()),
        _ => None,
    };

    conn.execute(
        "UPDATE dossier_revisions
         SET blob_sha256 = COALESCE(?1, blob_sha256),
             metadata_version = metadata_version + 1,
             author = COALESCE(?2, author),
             change_note = COALESCE(?3, change_note),
             updated_at = datetime('now','localtime')
         WHERE id = ?4",
        params![input.blob_sha256, input.author, note, head.id],
    )?;
    load_revision(conn, &head.id)
}

/// 只改元数据：`metadata_version` 递增，**文件版本号不变，也不产生新 revision**。
///
/// 自检 2 的直接落点。个案号、范围指纹、版本串原文、元数据完整度全走这里。
pub fn patch_metadata(
    conn: &rusqlite::Connection,
    revision_id: &str,
    patch: &DossierMetadataPatch,
) -> Result<DossierRevision, anyhow::Error> {
    let revision = load_revision(conn, revision_id)?;
    if is_immutable(&revision.protection) {
        anyhow::bail!(
            "v{}.{} 是 {} 档：元数据也不可改（不可篡改开关）。",
            revision.version_major, revision.version_minor, revision.protection
        );
    }
    let note = require_change_note(&patch.change_note, "改元数据")?;
    if let Some(status) = &patch.metadata_status {
        if !matches!(
            status.as_str(),
            "unknown" | "partial" | "complete" | "conflicted"
        ) {
            anyhow::bail!("未知元数据完整度 {status}");
        }
    }
    conn.execute(
        "UPDATE dossier_revisions
         SET document_id = COALESCE(?1, document_id),
             scope_hash = COALESCE(?2, scope_hash),
             version_label_raw = COALESCE(?3, version_label_raw),
             metadata_status = COALESCE(?4, metadata_status),
             metadata_version = metadata_version + 1,
             author = COALESCE(?5, author),
             change_note = ?6,
             updated_at = datetime('now','localtime')
         WHERE id = ?7",
        params![
            patch.document_id,
            patch.scope_hash,
            patch.version_label_raw,
            patch.metadata_status,
            patch.author,
            note,
            revision_id,
        ],
    )?;
    load_revision(conn, revision_id)
}

/// 回滚：产生**新 revision**，`supersedes_id` 指向被回滚到的版本，
/// `reverted_from_id` 记下回滚前的那一版（Flare Online 模式）。
///
/// 回滚动作本身不可被回滚抹掉：新 revision 的作者/说明/时间三件套都是新的，
/// 所以再次回滚只是再加一行 `source='revert'`，第一次那行原样留在链上。
pub fn revert_to(
    conn: &rusqlite::Connection,
    input: &DossierRevertInput,
) -> Result<DossierRevision, anyhow::Error> {
    let target = load_revision(conn, &input.target_revision_id)?;
    let note = require_change_note(&input.change_note, "回滚")?;
    let current = match &target.file_id {
        Some(file_id) => head_revision(conn, file_id)?,
        None => None,
    };
    if let Some(current) = &current {
        if current.id == target.id {
            anyhow::bail!("当前就已经是这一版了，不需要回滚");
        }
    }
    // 回滚到定稿版本：新版本的档位默认继承目标，否则一次回滚就把锁解开了。
    let protection = input
        .protection
        .clone()
        .unwrap_or_else(|| target.protection.clone());
    validate_protection(&protection)?;

    // 新版本号：在当前最高版上进一位 minor。**这不是系统在决定版本语义**，
    // 而是"往回退"这个动作本身需要一个区别于两头的编号——内容来自 target，
    // 编号必须新，否则链上出现两个相同的版本号。
    let (major, minor) = match &current {
        Some(current) => (current.version_major, current.version_minor + 1),
        None => (target.version_major, target.version_minor + 1),
    };
    // 文件实例必须已知才能查重（target 可能只挂了 document）。
    let file_id = target.file_id.clone();
    if let Some(file_id) = &file_id {
        assert_file_known(conn, file_id)?;
        let clash: Option<String> = conn
            .query_row(
                "SELECT id FROM dossier_revisions
                 WHERE file_id = ?1 AND version_major = ?2 AND version_minor = ?3
                 LIMIT 1",
                params![file_id, major, minor],
                |row| row.get(0),
            )
            .optional()?;
        if clash.is_some() {
            anyhow::bail!(
                "回滚会产生的 v{major}.{minor} 已存在。请先手动指定一个空号再回滚。"
            );
        }
    }

    let id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_revisions
           (id, document_id, file_id, blob_sha256,
            version_major, version_minor, version_label_raw, version_sort, order_basis,
            scope_hash, supersedes_id, reverted_from_id,
            author, change_note, source, protection, metadata_version, metadata_status,
            created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7,
                 ?5 || '.' || ?6, ?8, ?9, ?10, ?11,
                 ?12, ?13, 'revert', ?14, 1, ?15,
                 datetime('now','localtime'), datetime('now','localtime'))",
        params![
            id,
            target.document_id,
            file_id,
            target.blob_sha256,
            major,
            minor,
            target.version_label_raw,
            target.order_basis,
            target.scope_hash,
            // 任务 05 自检 6：supersedes_id 指向被回滚到的版本。
            target.id,
            current.map(|revision| revision.id),
            input.author,
            note,
            protection,
            target.metadata_status,
        ],
    )?;
    load_revision(conn, &id)
}

/// 改保护档位。`none → final → regulatory` 是收紧，反向必须显式且带说明。
pub fn set_protection(
    conn: &rusqlite::Connection,
    revision_id: &str,
    protection: &str,
    actor: Option<&str>,
    reason: &str,
) -> Result<DossierRevision, anyhow::Error> {
    validate_protection(protection)?;
    let revision = load_revision(conn, revision_id)?;
    if is_immutable(&revision.protection) && protection != revision.protection {
        anyhow::bail!(
            "v{}.{} 已是 {} 档：不可篡改开关生效，连档位本身都不许改。",
            revision.version_major, revision.version_minor, revision.protection
        );
    }
    let note = require_change_note(&Some(reason.to_string()), "改保护档位")?;
    conn.execute(
        "UPDATE dossier_revisions
         SET protection = ?1,
             author = COALESCE(?2, author),
             change_note = ?3,
             updated_at = datetime('now','localtime')
         WHERE id = ?4",
        params![protection, actor.unwrap_or_default(), note, revision_id],
    )?;
    load_revision(conn, revision_id)
}

/// 删除一条版本。定稿两档在 DB 层就被触发器拦住，这里给一句人话。
pub fn delete_revision(
    conn: &rusqlite::Connection,
    revision_id: &str,
) -> Result<(), anyhow::Error> {
    let revision = load_revision(conn, revision_id)?;
    if is_undeletable(&revision.protection) {
        anyhow::bail!(
            "v{}.{} 是 {} 档：定稿版本不可删除（不变量 17 的不可删除开关）。\
             要让它消失只能先调低档位，而那一步本身要留说明。",
            revision.version_major, revision.version_minor, revision.protection
        );
    }
    conn.execute(
        "DELETE FROM dossier_revisions WHERE id = ?1",
        params![revision_id],
    )?;
    Ok(())
}

/// 文件能否改名。`regulatory` 版本**连改名都被拒**（M2.3 完成判据）。
///
/// 改名是 `case_files` 一侧的操作，本函数只在动手之前回答这一个问题。
/// 它不自己改任何东西。
pub fn assert_file_renamable(
    conn: &rusqlite::Connection,
    file_id: &str,
) -> Result<(), anyhow::Error> {
    let blocking: Vec<DossierRevision> = list_revisions(
        conn,
        &DossierRevisionQuery {
            file_id: Some(file_id.to_string()),
            protection: Some("regulatory".to_string()),
            include_superseded: Some(true),
            limit: Some(10),
            ..Default::default()
        },
    )?;
    if let Some(first) = blocking.first() {
        anyhow::bail!(
            "文件 {file_id} 有 regulatory 档的版本 v{}.{}（{}）：该版本不可改名。\
             要先改名就得先调低那一版的档位，而那一步要留说明。",
            first.version_major,
            first.version_minor,
            first.id
        );
    }
    Ok(())
}

/// 版本链的完整性检查：每一版的 `supersedes_id` 都应指向同一条文件实例上的
/// 另一版，且链上不出现环。给界面与自检用，**不修任何东西**。
pub fn chain_report(
    conn: &rusqlite::Connection,
    file_id: &str,
) -> Result<DossierRevisionChain, anyhow::Error> {
    let all = list_revisions(
        conn,
        &DossierRevisionQuery {
            file_id: Some(file_id.to_string()),
            include_superseded: Some(true),
            limit: Some(2000),
            ..Default::default()
        },
    )?;
    let ids: std::collections::HashSet<&str> = all.iter().map(|r| r.id.as_str()).collect();
    let mut dangling: Vec<String> = Vec::new();
    for revision in &all {
        for pointer in [&revision.supersedes_id, &revision.reverted_from_id].into_iter().flatten() {
            if !ids.contains(pointer.as_str()) {
                dangling.push(format!("{} → {}", revision.id, pointer));
            }
        }
    }
    // 环检测：沿 supersedes_id 走，步数超过节点数即有环。
    let mut cyclic: Vec<String> = Vec::new();
    for revision in &all {
        let mut steps = 0usize;
        let mut cursor = revision.supersedes_id.clone();
        while let Some(current) = cursor {
            steps += 1;
            if steps > all.len() {
                cyclic.push(revision.id.clone());
                break;
            }
            cursor = all
                .iter()
                .find(|candidate| candidate.id == current)
                .and_then(|found| found.supersedes_id.clone());
        }
    }
    Ok(DossierRevisionChain {
        file_id: file_id.to_string(),
        revision_count: all.len() as i64,
        revert_count: all.iter().filter(|r| r.source == "revert").count() as i64,
        dangling_pointers: dangling,
        cyclic_pointers: cyclic,
        head_version: all
            .first()
            .map(|revision| format!("v{}.{}", revision.version_major, revision.version_minor)),
    })
}

/// 版本链完整性报告。`dangling_pointers` / `cyclic_pointers` 都必须为空。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierRevisionChain {
    pub file_id: String,
    pub revision_count: i64,
    /// 链上的回滚事件数。**这个数不会因为再次回滚而变小。**
    pub revert_count: i64,
    pub dangling_pointers: Vec<String>,
    pub cyclic_pointers: Vec<String>,
    pub head_version: Option<String>,
}

// ── 测试 ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    fn seed_file(conn: &rusqlite::Connection, id: &str, name: &str) -> String {
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, category)
             VALUES (?1, NULL, ?2, ?3, 'evidence')",
            params![id, name, format!("/nas/{name}")],
        )
        .unwrap();
        id.to_string()
    }

    fn seed_blob(conn: &rusqlite::Connection, sha: &str) -> String {
        conn.execute(
            "INSERT OR IGNORE INTO dossier_blobs (sha256, size) VALUES (?1, 32)",
            params![sha],
        )
        .unwrap();
        sha.to_string()
    }

    fn check_in(conn: &rusqlite::Connection, file_id: &str, major: i64, minor: i64) -> DossierRevision {
        let blob = seed_blob(conn, &format!("blob-{major}-{minor}"));
        let input = DossierCheckInInput {
            file_id: Some(file_id.to_string()),
            blob_sha256: Some(blob),
            version_major: major,
            version_minor: minor,
            change_note: Some(format!("check-in v{major}.{minor}")),
            ..Default::default()
        };
        super::check_in(conn, &input).unwrap()
    }

    // ── 自检 2：只改元数据 → metadata_version 递增、文件版本号不变 ──────────

    #[test]
    fn a_metadata_only_change_bumps_metadata_version_and_never_the_file_version() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-meta", "甲意见陈述.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        assert_eq!(first.metadata_version, 1);

        let patched = patch_metadata(
            &conn,
            &first.id,
            &DossierMetadataPatch {
                document_id: None,
                scope_hash: Some("scope-1".to_string()),
                version_label_raw: Some("V2".to_string()),
                metadata_status: Some("partial".to_string()),
                author: Some("界面操作".to_string()),
                change_note: Some("补个案号".to_string()),
            },
        )
        .unwrap();

        assert_eq!(patched.metadata_version, 2, "元数据改动必须递增");
        assert_eq!(patched.version_major, 1, "文件版本号不许因元数据改动而变");
        assert_eq!(patched.version_minor, 0);
        assert_eq!(patched.scope_hash.as_deref(), Some("scope-1"));
        // 没有产生新 revision：整条链还是一条。
        let all = list_revisions(
            &conn,
            &DossierRevisionQuery {
                file_id: Some(file_id.clone()),
                include_superseded: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(all.len(), 1, "改元数据不得产生新版本");
    }

    #[test]
    fn a_metadata_change_without_a_note_is_refused() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-meta-note", "a.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        for note in [None, Some("".to_string()), Some("   ".to_string()), Some("无".to_string()), Some("n/a".to_string())] {
            let error = patch_metadata(
                &conn,
                &first.id,
                &DossierMetadataPatch {
                    change_note: note,
                    ..Default::default()
                },
            )
            .unwrap_err();
            assert!(error.to_string().contains("必须填修改说明"), "{error}");
        }
    }

    // ── 自检 3：原地保存不升版本；显式存为新版本才递增且要选 major/minor ────

    #[test]
    fn an_in_place_save_never_bumps_the_file_version() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-inplace", "a.pdf");
        let first = check_in(&conn, &file_id, 3, 4);
        let new_blob = seed_blob(&conn, "blob-inplace");

        let saved = save_in_place(
            &conn,
            &DossierInPlaceSaveInput {
                file_id: file_id.clone(),
                blob_sha256: Some(new_blob),
                author: Some("界面操作".to_string()),
                change_note: Some("改了正文第三段".to_string()),
            },
        )
        .unwrap();

        assert_eq!(saved.id, first.id, "原地保存不产生新 revision");
        assert_eq!(saved.version_major, 3, "原地保存不升文件版本号");
        assert_eq!(saved.version_minor, 4);
        assert_eq!(saved.blob_sha256.as_deref(), Some("blob-inplace"));
        assert_eq!(saved.metadata_version, 2, "这一版被原地改过，计数器要动");
        let all = list_revisions(
            &conn,
            &DossierRevisionQuery {
                file_id: Some(file_id),
                include_superseded: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn an_explicit_check_in_creates_a_new_version_with_the_users_own_numbers() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-checkin", "a.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        // major/minor 由用户选：1.0 → 2.0 是"大改"，1.0 → 1.1 是"小改"，
        // 系统不替人决定这件事。
        let second = check_in(&conn, &file_id, 1, 1);
        assert_eq!(second.version_major, 1);
        assert_eq!(second.version_minor, 1);
        assert_eq!(second.supersedes_id.as_deref(), Some(first.id.as_str()));
        assert_eq!(second.metadata_version, 1, "新版本从 1 开始，不继承旧版的改动计数");
    }

    #[test]
    fn a_check_in_cannot_reuse_a_version_number() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-dup", "a.pdf");
        check_in(&conn, &file_id, 2, 0);
        let error = super::check_in(
            &conn,
            &DossierCheckInInput {
                file_id: Some(file_id.clone()),
                blob_sha256: Some(seed_blob(&conn, "blob-2-0")),
                version_major: 2,
                version_minor: 0,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("已经有"), "{error}");
        assert!(error.to_string().contains("不能重"), "{error}");
    }

    #[test]
    fn an_in_place_save_on_a_file_with_no_version_is_refused() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-noversion", "a.pdf");
        let error = save_in_place(
            &conn,
            &DossierInPlaceSaveInput {
                file_id,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("还没有任何版本"), "{error}");
        assert!(error.to_string().contains("check-in"), "{error}");
    }

    // ── 自检 4：定稿操作不填 change_note → 被拒 ────────────────────────────

    #[test]
    fn finalizing_without_a_change_note_is_refused() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-final-note", "a.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        for note in [None, Some("".to_string()), Some("测试".to_string()), Some("-".to_string())] {
            let error = set_protection(&conn, &first.id, "final", Some("界面操作"), &note.unwrap_or_default())
                .unwrap_err();
            assert!(error.to_string().contains("必须填修改说明"), "{error}");
        }
        // 定档为 none 也要说明：从有档降到无档同样是定档类操作。
        let error = set_protection(&conn, &first.id, "none", Some("界面操作"), "").unwrap_err();
        assert!(error.to_string().contains("必须填修改说明"), "{error}");
    }

    #[test]
    fn a_final_check_in_requires_a_note_but_a_plain_one_does_not() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-final-checkin", "a.pdf");
        let blob = seed_blob(&conn, "blob-final");
        let without = super::check_in(
            &conn,
            &DossierCheckInInput {
                file_id: Some(file_id.clone()),
                blob_sha256: Some(blob.clone()),
                version_major: 1,
                version_minor: 0,
                protection: Some("final".to_string()),
                change_note: None,
                ..Default::default()
            },
        );
        assert!(without.is_err(), "定档必须带说明");
        assert!(without.unwrap_err().to_string().contains("必须填修改说明"));

        let with = super::check_in(
            &conn,
            &DossierCheckInInput {
                file_id: Some(file_id.clone()),
                blob_sha256: Some(blob),
                version_major: 1,
                version_minor: 0,
                protection: Some("final".to_string()),
                change_note: Some("提交审查稿".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(with.protection, "final");
        assert_eq!(with.change_note.as_deref(), Some("提交审查稿"));
    }

    // ── 自检 5：final 不可删、regulatory 不可改名 ──────────────────────────

    #[test]
    fn a_final_version_cannot_be_deleted_and_says_why() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-final-del", "a.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        set_protection(&conn, &first.id, "final", Some("界面操作"), "提交审查稿").unwrap();
        let error = delete_revision(&conn, &first.id).unwrap_err();
        assert!(error.to_string().contains("不可删除"), "{error}");
        assert!(error.to_string().contains("final"), "{error}");
        // Rust 层拒完之后，DB 层还要再拒一次（触发器）。
        let db_error = conn
            .execute("DELETE FROM dossier_revisions WHERE id = ?1", params![first.id])
            .unwrap_err();
        assert!(db_error.to_string().contains("不可删除"), "{db_error}");
        assert_eq!(load_revision(&conn, &first.id).unwrap().id, first.id);
    }

    #[test]
    fn a_regulatory_version_cannot_be_renamed() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-reg-rename", "a.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        set_protection(&conn, &first.id, "regulatory", Some("界面操作"), "监管备案锁定").unwrap();
        let error = assert_file_renamable(&conn, &file_id).unwrap_err();
        assert!(error.to_string().contains("不可改名"), "{error}");
        // 换成没有 regulatory 版本的文件就能改名。
        let other = seed_file(&conn, "f-reg-ok", "b.pdf");
        check_in(&conn, &other, 1, 0);
        assert!(assert_file_renamable(&conn, &other).is_ok());
    }

    #[test]
    fn a_regulatory_version_rejects_metadata_edits_too() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-reg-meta", "a.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        set_protection(&conn, &first.id, "regulatory", Some("界面操作"), "监管备案锁定").unwrap();
        let error = patch_metadata(
            &conn,
            &first.id,
            &DossierMetadataPatch {
                change_note: Some("补个案号".to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("元数据也不可改"), "{error}");
        // 原地保存同样被拒。
        let error = save_in_place(
            &conn,
            &DossierInPlaceSaveInput {
                file_id,
                blob_sha256: Some(seed_blob(&conn, "blob-reg")),
                change_note: Some("改正文".to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("均不可改"), "{error}");
    }

    #[test]
    fn a_final_version_refuses_in_place_content_edits_but_allows_metadata() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-final-edit", "a.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        set_protection(&conn, &first.id, "final", Some("界面操作"), "提交审查稿").unwrap();
        // final 的内容已定稿：不能再原地改写，只能新 check-in 一版。
        let error = save_in_place(
            &conn,
            &DossierInPlaceSaveInput {
                file_id: file_id.clone(),
                blob_sha256: Some(seed_blob(&conn, "blob-final-edit")),
                change_note: Some("改正文".to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("存为新版本"), "{error}");
        // 元数据不受 final 的不可篡改开关管（那两个开关是独立的）。
        assert!(patch_metadata(
            &conn,
            &first.id,
            &DossierMetadataPatch {
                change_note: Some("补个案号".to_string()),
                ..Default::default()
            },
        )
        .is_ok());
    }

    #[test]
    fn a_regulatory_version_cannot_even_have_its_protection_lowered() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-reg-lower", "a.pdf");
        let first = check_in(&conn, &file_id, 1, 0);
        set_protection(&conn, &first.id, "regulatory", Some("界面操作"), "监管备案锁定").unwrap();
        let error = set_protection(&conn, &first.id, "none", Some("管理员"), "解锁").unwrap_err();
        assert!(error.to_string().contains("不可篡改"), "{error}");
        assert!(error.to_string().contains("档位本身"), "{error}");
    }

    // ── 自检 6：回滚产生新 revision，回滚事件不被再次回滚抹掉 ──────────────

    #[test]
    fn a_revert_creates_a_new_revision_and_keeps_the_rollback_auditable() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-revert", "a.pdf");
        let v1 = check_in(&conn, &file_id, 1, 0);
        let v2 = check_in(&conn, &file_id, 2, 0);
        let v3 = check_in(&conn, &file_id, 3, 0);

        let reverted = revert_to(
            &conn,
            &DossierRevertInput {
                target_revision_id: v1.id.clone(),
                author: Some("界面操作".to_string()),
                change_note: Some("发现 v2/v3 引错了专利号，退回到 v1 重做".to_string()),
                protection: None,
            },
        )
        .unwrap();

        // 新 revision，内容来自 v1。
        assert_eq!(reverted.source, "revert");
        assert_eq!(reverted.blob_sha256, v1.blob_sha256);
        // 自检 6 的字面要求：supersedes_id 指向被回滚到的版本。
        assert_eq!(reverted.supersedes_id.as_deref(), Some(v1.id.as_str()));
        // 回滚前的那一版也要在，否则"从 v3 退到 v1"中的 v3 无据可查。
        assert_eq!(reverted.reverted_from_id.as_deref(), Some(v3.id.as_str()));
        assert_eq!(reverted.change_note.as_deref(), Some("发现 v2/v3 引错了专利号，退回到 v1 重做"));
        assert_eq!(reverted.author.as_deref(), Some("界面操作"));

        // 链完整：v1/v2/v3 都还在，回滚版是新的一条。
        let all = list_revisions(
            &conn,
            &DossierRevisionQuery {
                file_id: Some(file_id.clone()),
                include_superseded: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(all.len(), 4, "回滚不是删掉后面的版本，是再加一条");
        let chain = chain_report(&conn, &file_id).unwrap();
        assert_eq!(chain.revert_count, 1);
        assert!(chain.dangling_pointers.is_empty(), "{:?}", chain.dangling_pointers);
        assert!(chain.cyclic_pointers.is_empty());

        // 再次回滚不会抹掉第一次。
        let again = revert_to(
            &conn,
            &DossierRevertInput {
                target_revision_id: v2.id.clone(),
                author: Some("界面操作".to_string()),
                change_note: Some("退到 v2".to_string()),
                protection: None,
            },
        )
        .unwrap();
        assert_eq!(again.source, "revert");
        let reverts = list_reverts(&conn, &file_id).unwrap();
        assert_eq!(reverts.len(), 2, "两次回滚，两条记录，第一条还在");
        assert!(reverts.iter().any(|r| r.change_note.as_deref() == Some("发现 v2/v3 引错了专利号，退回到 v1 重做")));
        // 第二次的 reverted_from_id 指向第一次回滚产生的那一版。
        assert_eq!(again.reverted_from_id.as_deref(), Some(reverted.id.as_str()));
    }

    #[test]
    fn reverting_to_the_current_version_is_refused() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-revert-noop", "a.pdf");
        let v1 = check_in(&conn, &file_id, 1, 0);
        let error = revert_to(
            &conn,
            &DossierRevertInput {
                target_revision_id: v1.id,
                author: None,
                change_note: Some("无事可做".to_string()),
                protection: None,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("不需要回滚"), "{error}");
    }

    #[test]
    fn a_revert_without_a_reason_is_refused() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-revert-note", "a.pdf");
        let v1 = check_in(&conn, &file_id, 1, 0);
        check_in(&conn, &file_id, 2, 0);
        let error = revert_to(
            &conn,
            &DossierRevertInput {
                target_revision_id: v1.id,
                author: None,
                change_note: Some("测试".to_string()),
                protection: None,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("必须填修改说明"), "{error}");
    }

    #[test]
    fn reverting_to_a_final_version_keeps_the_lock() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-revert-lock", "a.pdf");
        let v1 = check_in(&conn, &file_id, 1, 0);
        set_protection(&conn, &v1.id, "final", Some("界面操作"), "提交审查稿").unwrap();
        check_in(&conn, &file_id, 2, 0);
        let reverted = revert_to(
            &conn,
            &DossierRevertInput {
                target_revision_id: v1.id,
                author: Some("界面操作".to_string()),
                change_note: Some("退回到定稿版".to_string()),
                protection: None,
            },
        )
        .unwrap();
        assert_eq!(reverted.protection, "final", "回滚不该把定稿档解开");
    }

    // ── 其他不变量 ─────────────────────────────────────────────────────────

    #[test]
    fn unknown_enums_are_refused_before_any_write() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-enum", "a.pdf");
        let blob = seed_blob(&conn, "blob-enum");
        let base = DossierCheckInInput {
            file_id: Some(file_id.clone()),
            blob_sha256: Some(blob.clone()),
            version_major: 1,
            version_minor: 0,
            ..Default::default()
        };
        for source in ["teleport", "MANUAL", ""] {
            let error = super::check_in(
                &conn,
                &DossierCheckInInput {
                    source: Some(source.to_string()),
                    ..base.clone()
                },
            )
            .unwrap_err();
            assert!(error.to_string().contains("未知版本来源"), "{error}");
        }
        for protection in ["locked", "final ", "None"] {
            let error = super::check_in(
                &conn,
                &DossierCheckInInput {
                    protection: Some(protection.to_string()),
                    change_note: Some("x".to_string()),
                    ..base.clone()
                },
            )
            .unwrap_err();
            assert!(error.to_string().contains("未知保护档位"), "{error}");
        }
        let error = super::check_in(
            &conn,
            &DossierCheckInInput {
                order_basis: Some("vibes".to_string()),
                ..base.clone()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("未知顺序依据"), "{error}");
    }

    #[test]
    fn an_unregistered_blob_or_file_is_refused() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-unknown-blob", "a.pdf");
        let error = super::check_in(
            &conn,
            &DossierCheckInInput {
                file_id: Some(file_id),
                blob_sha256: Some("not-registered".to_string()),
                version_major: 1,
                version_minor: 0,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("未登记"), "{error}");

        let error = super::check_in(
            &conn,
            &DossierCheckInInput {
                file_id: Some("no-such-file".to_string()),
                version_major: 1,
                version_minor: 0,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("文件实例不存在"), "{error}");
    }

    #[test]
    fn a_version_must_hang_off_a_document_or_a_file() {
        let conn = conn();
        let error = super::check_in(
            &conn,
            &DossierCheckInInput {
                version_major: 1,
                version_minor: 0,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("至少要挂在"), "{error}");
    }

    #[test]
    fn the_two_protection_switches_are_independent_functions() {
        // Worldox F-Lock 教训：把"不可篡改"和"不可删除"做成一个开关，
        // 就会出现"能改但不能删"和"不能改但能删"这两种都要命的组合。
        assert!(!is_immutable("none"));
        assert!(!is_undeletable("none"));
        assert!(!is_immutable("final"), "final 不拦修改");
        assert!(is_undeletable("final"), "final 拦删除");
        assert!(is_immutable("regulatory"));
        assert!(is_undeletable("regulatory"));
    }

    #[test]
    fn placeholder_notes_are_not_notes() {
        for note in ["", "   ", "无", "none", "N/A", "测试", "-", "--", "asdf"] {
            assert!(change_note_is_placeholder(note), "{note} 不该算填了说明");
        }
        for note in ["提交审查稿", "补个案号", "退回请求方补正", "x"] {
            assert!(!change_note_is_placeholder(note), "{note} 是真说明");
        }
    }

    #[test]
    fn the_head_is_the_highest_unreplaced_version() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-head", "a.pdf");
        check_in(&conn, &file_id, 1, 0);
        check_in(&conn, &file_id, 2, 0);
        let head = head_revision(&conn, &file_id).unwrap().unwrap();
        assert_eq!(head.version_major, 2);
        // 默认列表只给当前链：v1 被 v2 取代，不该出现在"当前链"里。
        let current = list_revisions(
            &conn,
            &DossierRevisionQuery {
                file_id: Some(file_id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].version_major, 2);
    }
}
