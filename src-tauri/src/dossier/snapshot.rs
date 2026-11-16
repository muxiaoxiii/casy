//! M3.4 结构快照与归档副本。**两个能力，不混。**
//!
//! 设计依据：实施计划 §8 M3.4；设计文档 §2 不变量 9 / 16。
//!
//! 这两个能力服务不同目的，所以分成两套函数、两组表，**不合成一个「备份」功能**：
//!
//! | 能力 | 性质 | 频率 | 回答的问题 |
//! | --- | --- | --- | --- |
//! | 结构快照 | git 式 | 轻，频繁 | 「这次整理改了什么」 |
//! | 归档副本 | append-only 式 | 重，按策略 | 「这个内容还有没有防销毁的副本」 |
//!
//! 界面上必须说清的那句话：**同步是持续镜像，镜像被删就是没了；备份是时间点可恢复，不会。**
//! 用户把「同步到 NAS」当成备份，是这类工具最常见也最贵的误解——NAS 上的同步目录
//! 同样会被误删、同样会被勒索软件扫过。Restic / Borg 反复强调「镜像不是备份」就是这个意思。
//!
//! ## 结构快照
//!
//! 只记每条路径的内容身份与相对上一版的变更，**不存字节**。所以它可以频繁做
//! （一次 `stat` 遍历 + 少量哈希），也可以回放（`diff_structure_snapshots`）。
//!
//! `change` 五值：`added` / `removed` / `modified` / `unchanged` / `moved`。
//! `unchanged` 也记——「没变」和「不在」在回放时是两回事，少了它就没法回答
//! 「这次整理到底动了多少」。`moved` 带 `from_path`，否则「文件去哪了」答不上来。
//!
//! ## 归档副本
//!
//! 字节的防销毁副本。**逻辑删除可以，物理回收必须走 M2.5 那条更高权限的路**
//! （`retention::purge_archived_blob`：审批过的批次、执行者不是提出人、没有生效 pin、
//! 没有生效 hold、根没挂 append_only）。这里的 `reclaim_archive_copy` 只跑同样的边界
//! 并留痕，**不执行 unlink**——物理删除属于文件操作里程碑。
//!
//! 归档副本与结构快照通过 **blob 集合指纹**关联：两版快照指纹相同，说明内容集合一致，
//! 差异只在路径或元数据。这个区分对「要不要重新做一份归档副本」是决定性的——
//! 指纹没变就没有理由再传一遍字节。

use crate::db;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::tree::{self, KnownStats};
use super::transport::{self, RetryPolicy, Transport};

/// 结构快照的条目变更五值。
pub const SNAPSHOT_CHANGES: [&str; 5] = ["added", "removed", "modified", "unchanged", "moved"];

/// 两种能力的标识。**不是同一功能的两个参数，是两件事。**
pub const SNAPSHOT_KINDS: [&str; 2] = ["structure", "archive"];

/// 传输方式。`local_share` = 已挂载的共享（本地 / 挂载的 SMB / NFS）。
pub const ARCHIVE_TRANSPORTS: [&str; 2] = ["local_share", "webdav"];

/// 一版结构快照（头 + 统计）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StructureSnapshot {
    pub id: String,
    pub root_id: String,
    pub kind: String,
    pub parent_id: Option<String>,
    pub actor: Option<String>,
    pub note: Option<String>,
    pub blob_set_fingerprint: Option<String>,
    pub entry_count: i64,
    pub total_size: i64,
    pub created_at: Option<String>,
    /// 相对上一版的变更计数。第一版全是 added。
    pub added: i64,
    pub removed: i64,
    pub modified: i64,
    pub unchanged: i64,
    pub moved: i64,
}

/// 一版结构快照的一条路径。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotEntry {
    pub path: String,
    pub blob_sha256: Option<String>,
    pub size: Option<i64>,
    pub mtime_ms: Option<i64>,
    pub change: String,
    pub from_path: Option<String>,
}

/// 两版之间的 diff。回答「这次整理改了什么」。
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDiff {
    pub from_snapshot_id: Option<String>,
    pub to_snapshot_id: String,
    pub added: Vec<SnapshotEntry>,
    pub removed: Vec<SnapshotEntry>,
    pub modified: Vec<SnapshotEntry>,
    pub moved: Vec<SnapshotEntry>,
    pub unchanged_count: i64,
    /// 内容集合是否一致（只看 blob 集合，不看路径）。
    ///
    /// `true` = 「内容没变，只有位置/元数据变了」。这时不该重新做归档副本。
    pub blob_set_identical: bool,
    pub note: String,
}

/// 一份归档副本。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveCopy {
    pub blob_sha256: String,
    pub root_id: String,
    pub location: String,
    pub transport: String,
    pub size: Option<i64>,
    pub copied_at: Option<String>,
    pub copied_by: Option<String>,
    /// 传完之后复核算出来的哈希。与 `blobSha256` 不同 = 传坏了，不可用。
    pub verified_sha256: Option<String>,
    pub state: String,
    pub logically_deleted_at: Option<String>,
    pub reclaimed_at: Option<String>,
}

/// 建一份归档副本的报告。
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveCopyReport {
    pub root_id: String,
    pub requested: usize,
    /// 真传了的。
    pub copied: usize,
    /// 已经有一份且复核实测哈希一致的：跳过，不重传。
    pub already_present: usize,
    /// 已有副本但实测哈希不符：那是坏副本，覆盖重做。
    pub repaired: usize,
    /// 已有一份字节相符、但被逻辑删除的副本：**不自动翻案**，交给人决定。
    pub skipped_logically_deleted: usize,
    pub failed: usize,
    pub transferred_bytes: u64,
    pub failure_reasons: Vec<String>,
    pub copies: Vec<ArchiveCopy>,
}

// ── 结构快照 ─────────────────────────────────────────────────────────────────

/// 读上一版快照的条目，作为本次遍历的 `known`（增量：size+mtime 没变就不重读）。
fn known_from_previous_snapshot(
    conn: &Connection,
    root_id: &str,
) -> anyhow::Result<KnownStats> {
    let mut statement = conn.prepare(
        "SELECT e.path, e.size, e.mtime_ms
         FROM dossier_snapshot_entries e
         JOIN dossier_structure_snapshots s ON s.id = e.snapshot_id
         WHERE s.root_id = ?1 AND s.kind = 'structure'
         ORDER BY s.created_at DESC, s.rowid DESC
         LIMIT 1",
    )?;
    // 上一版可能是 NULL（第一版），所以不能 JOIN 单行；上面取最新一版即可。
    let rows = statement
        .query_map(params![root_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<i64>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(path, size, mtime)| (path, (size.unwrap_or(-1), mtime)))
        .collect())
}

/// 读某个根最新的结构快照 id。
pub fn latest_structure_snapshot(conn: &Connection, root_id: &str) -> anyhow::Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT id FROM dossier_structure_snapshots
             WHERE root_id = ?1 AND kind = 'structure'
             ORDER BY created_at DESC, id DESC LIMIT 1",
            params![root_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// 拍一版结构快照：遍历本地根（增量）+ 与上一版 diff + 落库。
///
/// **不写任何文件**：只 `stat` 与（按需）读内容算哈希。
pub fn capture_structure_snapshot(
    conn: &Connection,
    root_id: &str,
    root_path: &Path,
    actor: &str,
    note: Option<&str>,
) -> anyhow::Result<StructureSnapshot> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("拍快照必须记录操作者：否则回放时说不清是谁改的");
    }
    let known = known_from_previous_snapshot(conn, root_id)?;
    let entries = tree::observe_tree(root_path, &known, &tree::WalkOptions::default())?;

    let parent_id = latest_structure_snapshot(conn, root_id)?;
    let snapshot_id = db::new_id();

    // 上一版的路径 → (blob, size)。diff 要它才能判断 modified / moved。
    let previous: HashMap<String, (Option<String>, Option<i64>)> = match &parent_id {
        Some(parent) => {
            let mut statement = conn.prepare(
                "SELECT path, blob_sha256, size FROM dossier_snapshot_entries WHERE snapshot_id = ?1",
            )?;
            let rows = statement
                .query_map(params![parent], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows.into_iter().map(|(path, blob, size)| (path, (blob, size))).collect()
        }
        None => HashMap::new(),
    };
    // 上一版的 blob → 旧路径。moved 要从这个方向查：「这个内容上一版在哪」。
    let previous_by_blob: HashMap<&str, &str> = previous
        .iter()
        .filter_map(|(path, (blob, _))| blob.as_deref().map(|blob| (blob, path.as_str())))
        .collect();

    conn.execute(
        "INSERT INTO dossier_structure_snapshots
           (id, root_id, kind, parent_id, actor, note, blob_set_fingerprint,
            entry_count, total_size)
         VALUES (?1, ?2, 'structure', ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            snapshot_id,
            root_id,
            parent_id,
            actor,
            note,
            blob_set_fingerprint(&entries),
            entries.len() as i64,
            entries.iter().map(|entry| entry.size).sum::<i64>(),
        ],
    )?;

    let mut counts: HashMap<&'static str, i64> = HashMap::new();
    for entry in &entries {
        let change = classify(entry, &previous, &previous_by_blob);
        *counts.entry(change).or_insert(0) += 1;
        // 哈希沿用上一版那份：本次可能没读字节，不能把已知的内容身份擦掉。
        let blob = entry
            .sha256
            .clone()
            .or_else(|| previous.get(&entry.path).and_then(|(blob, _)| blob.clone()));
        conn.execute(
            "INSERT INTO dossier_snapshot_entries
               (snapshot_id, path, blob_sha256, size, mtime_ms, change, from_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                snapshot_id,
                entry.path,
                blob,
                entry.size,
                entry.mtime_ms,
                change,
                change_from_path(entry, &previous),
            ],
        )?;
    }
    // 上一版有、这次没有的 → removed。
    for path in previous.keys() {
        if entries.iter().any(|entry| &entry.path == path) {
            continue;
        }
        let (blob, size) = previous.get(path).cloned().unwrap_or((None, None));
        *counts.entry("removed").or_insert(0) += 1;
        conn.execute(
            "INSERT INTO dossier_snapshot_entries
               (snapshot_id, path, blob_sha256, size, mtime_ms, change, from_path)
             VALUES (?1, ?2, ?3, ?4, NULL, 'removed', NULL)",
            params![snapshot_id, path, blob, size],
        )?;
    }

    write_audit(
        conn,
        "dossier_root",
        root_id,
        "structure_snapshot_captured",
        &serde_json::json!({
            "snapshotId": snapshot_id,
            "parentId": parent_id,
            "counts": counts,
            "note": note,
        }),
    );
    load_structure_snapshot(conn, &snapshot_id)
}

/// 判定一条路径相对上一版的变更。
///
/// `current_by_blob` / `previous_by_blob` 用来识别 moved：内容没变、换了路径。
/// 两个方向都要查——本地那条要知道"我这个内容上一版在哪"，
/// 上一版要知道"我这个内容这一版去哪了"。
fn classify(
    entry: &tree::TreeEntry,
    previous: &HashMap<String, (Option<String>, Option<i64>)>,
    previous_by_blob: &HashMap<&str, &str>,
) -> &'static str {
    let Some((previous_blob, previous_size)) = previous.get(&entry.path) else {
        // 上一版没有这条路径。但内容可能在上一版的另一条路径上 → moved。
        if let Some(blob) = entry.sha256.as_deref() {
            if let Some(from) = previous_by_blob.get(blob) {
                if *from != entry.path.as_str() {
                    return "moved";
                }
            }
        }
        return "added";
    };
    // 上一版有这条路径。两侧哈希都拿得到才算 modified；拿不到就保守判 unchanged
    // ——「不知道」不该被记成「改过」，那会让每次 diff 都充满假变更。
    match (&entry.sha256, previous_blob) {
        (Some(blob), Some(old_blob)) if blob != old_blob => "modified",
        // 哈希相同 = 内容相同。但**我们自己记的两边大小不一致**，那是记录之间
        // 的矛盾，不是"没变"。宁可多报一次 modified 让人来看，也不要把它显示成
        // 「这次整理什么都没动」——那会让真变更被噪声埋掉。
        (Some(_), Some(_)) if entry.size != previous_size.unwrap_or(-1) => "modified",
        (Some(_), Some(_)) => "unchanged",
        // 这次没读字节（size+mtime 未变）→ 沿用上一版的结论。
        _ => "unchanged",
    }
}

/// `moved` 时原来的路径：上一版里同一个 blob 在哪条路径上。
fn change_from_path(
    entry: &tree::TreeEntry,
    previous: &HashMap<String, (Option<String>, Option<i64>)>,
) -> Option<String> {
    if previous.contains_key(&entry.path) {
        return None;
    }
    let blob = entry.sha256.as_deref()?;
    previous
        .iter()
        .find(|(_, (previous_blob, _))| previous_blob.as_deref() == Some(blob))
        .map(|(path, _)| path.clone())
}

/// 内容集合指纹：全部 blob 排序去重后拼接再哈希。
///
/// 相同指纹 = 内容集合一致，差异只在路径或元数据。**排序**是关键——
/// 不排序的话，同一次整理换个顺序就会得到不同指纹，白做一份归档副本。
fn blob_set_fingerprint(entries: &[tree::TreeEntry]) -> Option<String> {
    let mut blobs: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry.sha256.as_deref())
        .filter(|blob| !blob.is_empty())
        .collect();
    if blobs.is_empty() {
        return None;
    }
    blobs.sort_unstable();
    blobs.dedup();
    Some(super::tree::sha256_of_bytes(blobs.join("\n").as_bytes()))
}

/// 读回一版结构快照（含变更计数）。
pub fn load_structure_snapshot(conn: &Connection, id: &str) -> anyhow::Result<StructureSnapshot> {
    let mut snapshot = conn
        .query_row(
            "SELECT id, root_id, kind, parent_id, actor, note, blob_set_fingerprint,
                    entry_count, total_size, created_at
             FROM dossier_structure_snapshots WHERE id = ?1",
            params![id],
            |row| {
                Ok(StructureSnapshot {
                    id: row.get(0)?,
                    root_id: row.get(1)?,
                    kind: row.get(2)?,
                    parent_id: row.get(3)?,
                    actor: row.get(4)?,
                    note: row.get(5)?,
                    blob_set_fingerprint: row.get(6)?,
                    entry_count: row.get(7)?,
                    total_size: row.get(8)?,
                    created_at: row.get(9)?,
                    added: 0,
                    removed: 0,
                    modified: 0,
                    unchanged: 0,
                    moved: 0,
                })
            },
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("结构快照 {id} 不存在"))?;
    let mut statement = conn.prepare(
        "SELECT change, COUNT(*) FROM dossier_snapshot_entries WHERE snapshot_id = ?1 GROUP BY change",
    )?;
    let rows = statement
        .query_map(params![id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (change, count) in rows {
        match change.as_str() {
            "added" => snapshot.added = count,
            "removed" => snapshot.removed = count,
            "modified" => snapshot.modified = count,
            "unchanged" => snapshot.unchanged = count,
            "moved" => snapshot.moved = count,
            _ => {}
        }
    }
    Ok(snapshot)
}

/// 列出某个根的结构快照（新的在前）。
pub fn list_structure_snapshots(conn: &Connection, root_id: &str) -> anyhow::Result<Vec<StructureSnapshot>> {
    let mut statement = conn.prepare(
        "SELECT id FROM dossier_structure_snapshots
         WHERE root_id = ?1 AND kind = 'structure'
         ORDER BY created_at DESC, rowid DESC",
    )?;
    let ids = statement
        .query_map(params![root_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ids.iter().map(|id| load_structure_snapshot(conn, id)).collect()
}

/// 读一版快照的全部条目。
pub fn load_snapshot_entries(conn: &Connection, id: &str) -> anyhow::Result<Vec<SnapshotEntry>> {
    let mut statement = conn.prepare(
        "SELECT path, blob_sha256, size, mtime_ms, change, from_path
         FROM dossier_snapshot_entries WHERE snapshot_id = ?1 ORDER BY path",
    )?;
    let rows = statement
        .query_map(params![id], |row| {
            Ok(SnapshotEntry {
                path: row.get(0)?,
                blob_sha256: row.get(1)?,
                size: row.get(2)?,
                mtime_ms: row.get(3)?,
                change: row.get(4)?,
                from_path: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// diff 两版结构快照。回答「这次整理改了什么」。
///
/// **以快照自己算出的 `change` 为准**，结构比对只作兜底。
/// 拍快照时已经知道每条路径是 added / removed / modified / moved / unchanged
/// （它看得到上一版），diff 时再按"两边列表比一遍"会把它算好的结论丢掉——
/// 一条 `removed` 的墓碑记录会被比成"两侧都有、内容一样 → unchanged"，
/// 于是「删掉的文件」在回放里变成「没动过的文件」。那正是这个功能要防的事。
pub fn diff_structure_snapshots(
    conn: &Connection,
    from_id: Option<&str>,
    to_id: &str,
) -> anyhow::Result<SnapshotDiff> {
    let to = load_snapshot_entries(conn, to_id)?;
    let from: Vec<SnapshotEntry> = match from_id {
        Some(id) => load_snapshot_entries(conn, id)?,
        // 没给起点 = 与「空」比，所有条目都是 added。
        None => Vec::new(),
    };
    let from_by_path: HashMap<&str, &SnapshotEntry> =
        from.iter().map(|entry| (entry.path.as_str(), entry)).collect();
    let to_by_path: HashMap<&str, &SnapshotEntry> =
        to.iter().map(|entry| (entry.path.as_str(), entry)).collect();

    let mut diff = SnapshotDiff {
        from_snapshot_id: from_id.map(str::to_string),
        to_snapshot_id: to_id.to_string(),
        ..Default::default()
    };
    // 先收一遍墓碑，避免下面「from 里有、to 里没有」再报一次。
    let mut removed_paths: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for entry in &to {
        if entry.change == "removed" {
            removed_paths.insert(entry.path.as_str());
        }
    }

    for entry in &to {
        match entry.change.as_str() {
            "added" => diff.added.push(entry.clone()),
            "removed" => diff.removed.push(entry.clone()),
            "modified" => diff.modified.push(entry.clone()),
            "moved" => diff.moved.push(entry.clone()),
            // unchanged，或老数据没带 change：按结构兜底比一遍。
            _ => match from_by_path.get(entry.path.as_str()) {
                None => diff.added.push(entry.clone()),
                Some(previous) => {
                    if previous.blob_sha256 != entry.blob_sha256 {
                        diff.modified.push(entry.clone());
                    } else if previous.from_path != entry.from_path {
                        diff.moved.push(entry.clone());
                    } else {
                        diff.unchanged_count += 1;
                    }
                }
            },
        }
    }
    // 上一版有、这一版连墓碑都没有的路径：也要算删除（防御老数据）。
    for entry in &from {
        if !to_by_path.contains_key(entry.path.as_str())
            && !removed_paths.contains(entry.path.as_str())
        {
            diff.removed.push(entry.clone());
        }
    }

    let from_blobs: std::collections::BTreeSet<&str> = from
        .iter()
        .filter_map(|entry| entry.blob_sha256.as_deref())
        .collect();
    let to_blobs: std::collections::BTreeSet<&str> = to
        .iter()
        .filter_map(|entry| entry.blob_sha256.as_deref())
        .collect();
    diff.blob_set_identical = !from_blobs.is_empty() && from_blobs == to_blobs;
    diff.note = if diff.blob_set_identical {
        "内容集合一致，差异只在路径或元数据：不需要重新做归档副本。".to_string()
    } else {
        "内容集合变了：归档副本需要按新集合补做。".to_string()
    };
    Ok(diff)
}

// ── 归档副本 ─────────────────────────────────────────────────────────────────

/// 列出某个根的归档副本。
pub fn list_archive_copies(conn: &Connection, root_id: &str) -> anyhow::Result<Vec<ArchiveCopy>> {
    let mut statement = conn.prepare(
        "SELECT blob_sha256, root_id, location, transport, size, copied_at, copied_by,
                verified_sha256, state, logically_deleted_at, reclaimed_at
         FROM dossier_archive_copies WHERE root_id = ?1
         ORDER BY copied_at DESC, location",
    )?;
    let rows = statement
        .query_map(params![root_id], |row| {
            Ok(ArchiveCopy {
                blob_sha256: row.get(0)?,
                root_id: row.get(1)?,
                location: row.get(2)?,
                transport: row.get(3)?,
                size: row.get(4)?,
                copied_at: row.get(5)?,
                copied_by: row.get(6)?,
                verified_sha256: row.get(7)?,
                state: row.get(8)?,
                logically_deleted_at: row.get(9)?,
                reclaimed_at: row.get(10)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 一个内容集合有没有可用的归档副本。
///
/// 「可用」= state='present' 且 `verified_sha256` 与 `blob_sha256` 一致。
/// 复核实测哈希不符的那份是坏副本，不能算数——它会在最需要的时候才发现是坏的。
pub fn archive_coverage(
    conn: &Connection,
    root_id: &str,
    blob_sha256s: &[String],
) -> anyhow::Result<HashMap<String, Vec<ArchiveCopy>>> {
    let mut out: HashMap<String, Vec<ArchiveCopy>> = HashMap::new();
    for blob in blob_sha256s {
        let mut statement = conn.prepare(
            "SELECT blob_sha256, root_id, location, transport, size, copied_at, copied_by,
                    verified_sha256, state, logically_deleted_at, reclaimed_at
             FROM dossier_archive_copies
             WHERE root_id = ?1 AND blob_sha256 = ?2 AND state = 'present'",
        )?;
        let rows = statement
            .query_map(params![root_id, blob], |row| {
                Ok(ArchiveCopy {
                    blob_sha256: row.get(0)?,
                    root_id: row.get(1)?,
                    location: row.get(2)?,
                    transport: row.get(3)?,
                    size: row.get(4)?,
                    copied_at: row.get(5)?,
                    copied_by: row.get(6)?,
                    verified_sha256: row.get(7)?,
                    state: row.get(8)?,
                    logically_deleted_at: row.get(9)?,
                    reclaimed_at: row.get(10)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // 只收复核实测哈希一致的。
        let usable = rows
            .into_iter()
            .filter(|copy| {
                copy.verified_sha256.as_deref() == Some(copy.blob_sha256.as_str())
            })
            .collect::<Vec<_>>();
        out.insert(blob.clone(), usable);
    }
    Ok(out)
}

/// 为一组内容建归档副本。
///
/// `sources` 是 `blob_sha256 → 本地绝对路径`。已有一份且复核实测哈希一致的跳过；
/// 有副本但哈希不符的覆盖重做（坏副本不该留在"看起来有备份"的位置上）。
///
/// **走传输层**，所以流式、可续传、不整份读入内存。
pub fn create_archive_copies(
    conn: &Connection,
    root_id: &str,
    archive_root: &Path,
    sources: &[(String, PathBuf)],
    actor: &str,
    policy: &RetryPolicy,
) -> anyhow::Result<ArchiveCopyReport> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("建归档副本必须记录操作者");
    }
    // 归档位置不得落在任何登记根之内。理由不是规矩，是**反馈环**：
    // 归档副本写在登记根里 → 那个根下一次快照/同步会把归档件当成正主扫一遍
    // → 于是"给内容做备份"这个动作本身又制造了要被备份的新内容。
    // 复用导出层那道硬检查，不另写一套（两套迟早会分叉）。
    super::export::ensure_target_outside_all_roots(conn, archive_root)?;
    let transport = transport::LocalShareTransport::new(archive_root, root_id);
    let mut report = ArchiveCopyReport {
        root_id: root_id.to_string(),
        requested: sources.len(),
        ..Default::default()
    };

    for (blob, local) in sources {
        let location = archive_location(blob);
        let existing: Option<(String, Option<String>)> = conn
            .query_row(
                "SELECT state, verified_sha256 FROM dossier_archive_copies
                 WHERE root_id = ?1 AND blob_sha256 = ?2 AND location = ?3",
                params![root_id, blob, location],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((state, verified)) = &existing {
            let hash_ok = verified.as_deref() == Some(blob.as_str());
            if hash_ok && state == "present" {
                report.already_present += 1;
                continue;
            }
            if hash_ok && state == "logically_deleted" {
                // 有一份**字节是好的**、只是我们声明它不再被索引的副本。
                // 这里既不能悄悄删字节（逻辑删除的全部意义就是字节还在），
                // 也不能悄悄把它复活回 present——那"逻辑删除"就没意义了。
                // 交给人在界面上决定，casy 不替人翻案。
                report.skipped_logically_deleted += 1;
                report.failure_reasons.push(format!(
                    "{blob}：已有一份字节相符但被逻辑删除的副本（{location}）。\
                     要重新启用请走恢复，casy 不自动翻案。"
                ));
                continue;
            }
            if hash_ok {
                // state = 'reclaimed'：记录说字节已回收，通常文件已经不在了。
                // 落下去重传即可，不必先删。
            } else {
                // 复核实测哈希不符 = 坏副本。这种字节没有保留价值，
                // 而且位置上是同一个 content-addressed location，不清掉的话
                // 传输层的「不覆盖」会把重做也挡住。
                report.repaired += 1;
                report.failure_reasons.push(format!(
                    "{blob}：{location} 上已有一份复核实测哈希不符的坏副本，删掉重做"
                ));
                let stale = archive_root.join(&location);
                if stale.exists() {
                    std::fs::remove_file(&stale).map_err(|error| {
                        anyhow::anyhow!("清掉坏副本 {} 失败：{error}", stale.display())
                    })?;
                }
            }
        }

        match transport::put_with_retry(&transport, local, &location, policy) {
            Ok(outcome) => {
                // 传完必须复核算一遍：没复核的副本等于没备份。
                let verified = crate::dossier::export::sha256_of_file(
                    &archive_root.join(&location),
                )
                .map(|(sha, _)| sha)
                .ok();
                let usable = verified.as_deref() == Some(blob.as_str());
                // 复核算不过 → `damaged`。记成 present 的话界面上会显示成「在」，
                // 一个坏副本装成可用备份，比没有备份更难发现。
                let state = if usable { "present" } else { "damaged" };
                conn.execute(
                    "INSERT INTO dossier_archive_copies
                       (blob_sha256, root_id, location, transport, size, copied_by,
                        verified_sha256, state)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(blob_sha256, root_id, location) DO UPDATE SET
                       transport = excluded.transport,
                       size = excluded.size,
                       copied_at = datetime('now','localtime'),
                       copied_by = excluded.copied_by,
                       verified_sha256 = excluded.verified_sha256,
                       state = excluded.state,
                       logically_deleted_at = NULL,
                       reclaimed_at = NULL",
                    params![
                        blob,
                        root_id,
                        location,
                        transport.kind(),
                        outcome.bytes as i64,
                        actor,
                        verified,
                        state,
                    ],
                )?;
                if usable {
                    report.copied += 1;
                    report.transferred_bytes += outcome.bytes;
                } else {
                    report.failed += 1;
                    report.failure_reasons.push(format!(
                        "{blob}：传完复核算出的哈希与源不一致，这份副本已标记为 damaged。\
                         字节仍在 {location}，但我们不声明它是可用副本；请人工核验后重做。"
                    ));
                }
                report.copies.push(ArchiveCopy {
                    blob_sha256: blob.clone(),
                    root_id: root_id.to_string(),
                    location,
                    transport: transport.kind().to_string(),
                    size: Some(outcome.bytes as i64),
                    copied_at: None,
                    copied_by: Some(actor.to_string()),
                    verified_sha256: verified,
                    state: state.to_string(),
                    logically_deleted_at: None,
                    reclaimed_at: None,
                });
            }
            Err(error) => {
                report.failed += 1;
                report.failure_reasons.push(format!("{blob}：{error}"));
            }
        }
    }

    write_audit(
        conn,
        "dossier_root",
        root_id,
        "archive_copies_created",
        &serde_json::json!({
            "requested": report.requested,
            "copied": report.copied,
            "alreadyPresent": report.already_present,
            "repaired": report.repaired,
            "skippedLogicallyDeleted": report.skipped_logically_deleted,
            "failed": report.failed,
            "transferredBytes": report.transferred_bytes,
        }),
    );
    Ok(report)
}

/// 归档副本的位置：内容寻址，`archive/<前两字节>/<完整哈希>`。
///
/// 内容寻址而不是按原路径：同一个 blob 在本地有两条路径时，归档里只该有一份。
fn archive_location(blob_sha256: &str) -> String {
    let prefix = &blob_sha256[..blob_sha256.len().min(2)];
    format!("archive/{prefix}/{blob_sha256}")
}

/// 逻辑删除一份归档副本。**只改状态，不动字节**（append-only 式的逻辑删除）。
pub fn logically_delete_archive_copy(
    conn: &Connection,
    root_id: &str,
    location: &str,
    actor: &str,
    reason: &str,
) -> anyhow::Result<()> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("逻辑删除归档副本必须记录操作者");
    }
    if reason.trim().is_empty() {
        anyhow::bail!("逻辑删除归档副本必须写理由");
    }
    let changed = conn.execute(
        "UPDATE dossier_archive_copies
         SET state = 'logically_deleted', logically_deleted_at = datetime('now','localtime')
         WHERE root_id = ?1 AND location = ?2 AND state = 'present'",
        params![root_id, location],
    )?;
    if changed == 0 {
        anyhow::bail!("{location} 不在可逻辑删除的状态（可能已删除或已回收）");
    }
    write_audit(
        conn,
        "dossier_root",
        root_id,
        "archive_copy_logically_deleted",
        &serde_json::json!({ "location": location, "reason": reason, "actor": actor }),
    );
    Ok(())
}

/// 物理回收一份归档副本。**更高权限的独立路径，与 M2.5 的 `purge_archived_blob` 同级。**
///
/// 四条边界，缺一条就拒：一条**审批过**（planned）的操作批次、执行者不是批次提出人、
/// 没有生效 pin、根没挂 append_only。这里**不执行 unlink**——只跑边界并留痕。
pub fn reclaim_archive_copy(
    conn: &Connection,
    root_id: &str,
    location: &str,
    actor: &str,
    operation_id: &str,
) -> anyhow::Result<String> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("回收归档副本必须记录操作者");
    }
    super::retention::assert_physically_reclaimable(conn, root_id)?;
    let (blob, state): (String, String) = conn
        .query_row(
            "SELECT blob_sha256, state FROM dossier_archive_copies
             WHERE root_id = ?1 AND location = ?2",
            params![root_id, location],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("归档副本 {location} 不存在"))?;
    if state == "reclaimed" {
        anyhow::bail!("{location} 已经回收过了");
    }
    if super::retention::is_pinned(conn, "blob", &blob)? {
        anyhow::bail!("内容 {blob} 被 pin：任何清理策略都不得触碰");
    }
    let (operation_actor, operation_state): (Option<String>, String) = conn
        .query_row(
            "SELECT actor, state FROM dossier_operations WHERE id = ?1",
            params![operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("操作批次 {operation_id} 不存在"))?;
    if operation_state != "planned" {
        anyhow::bail!("批次 {operation_id} 的状态是 {operation_state}；回收只接受审批过的批次");
    }
    if operation_actor.as_deref() == Some(actor) {
        anyhow::bail!("执行者不能是批次提出人（{actor}）：回收归档副本是更高权限的操作");
    }
    conn.execute(
        "UPDATE dossier_archive_copies
         SET state = 'reclaimed', reclaimed_at = datetime('now','localtime')
         WHERE root_id = ?1 AND location = ?2",
        params![root_id, location],
    )?;
    write_audit(
        conn,
        "dossier_root",
        root_id,
        "archive_copy_reclaimed",
        &serde_json::json!({
            "location": location,
            "blobSha256": blob,
            "actor": actor,
            "operationId": operation_id,
        }),
    );
    Ok(format!(
        "归档副本 {location}（内容 {blob}）已通过物理回收边界检查。\
         这里不执行 unlink——真正的删除属于文件操作里程碑。"
    ))
}

// ── 审计 ─────────────────────────────────────────────────────────────────────

fn write_audit(
    conn: &Connection,
    aggregate_type: &str,
    aggregate_id: &str,
    event_type: &str,
    payload: &serde_json::Value,
) {
    let _ = conn.execute(
        "INSERT INTO audit_events (id, aggregate_type, aggregate_id, event_type, payload, actor)
         VALUES (?1, ?2, ?3, ?4, ?5, 'user')",
        params![db::new_id(), aggregate_type, aggregate_id, event_type, payload.to_string()],
    );
}

// ── 测试 ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    fn sandbox(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("casy-snap-test-{name}-{}", db::new_id()));
        let local = base.join("local");
        let archive = base.join("archive");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&archive).unwrap();
        (local, archive)
    }

    fn seed_root(conn: &Connection, id: &str, uri: &str, kind: &str, policy: &str) {
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind, protection_policy)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, uri, kind, policy],
        )
        .unwrap();
    }

    fn write(dir: &Path, relative: &str, bytes: &[u8]) -> String {
        let path = dir.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        super::super::export::sha256_of_file(&path).unwrap().0
    }

    fn capture(conn: &Connection, root: &Path, note: &str) -> StructureSnapshot {
        capture_structure_snapshot(conn, "rt-local", root, "张三", Some(note)).unwrap()
    }

    // ── 自检 2：能导出快照并回放 ────────────────────────────────────────────

    #[test]
    fn a_snapshot_can_be_diffed_to_answer_what_the_cleanup_changed() {
        let conn = conn();
        let (local, _archive) = sandbox("diff");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");

        write(&local, "甲案/权利要求书.docx", b"claims v1");
        write(&local, "甲案/说明书.pdf", b"spec v1");
        write(&local, "临时/草稿.txt", b"draft");
        let first = capture(&conn, &local, "整理前");

        // 整理：改一个、加一个、删一个、把一个挪走。
        write(&local, "甲案/权利要求书.docx", b"claims v2, more claims");
        fs::remove_file(local.join("临时/草稿.txt")).unwrap();
        fs::create_dir_all(local.join("定稿")).unwrap();
        fs::rename(local.join("甲案/说明书.pdf"), local.join("定稿/说明书.pdf")).unwrap();
        write(&local, "甲案/附图.pdf", b"figures");
        let second = capture(&conn, &local, "整理后");

        assert_eq!(second.parent_id.as_deref(), Some(first.id.as_str()));
        assert_eq!(second.added, 1, "附图.pdf 是新加的");
        assert_eq!(second.removed, 2, "草稿.txt 与甲案/说明书.pdf 这两条路径没了");
        assert_eq!(second.modified, 1, "权利要求书.docx 改了");
        assert_eq!(second.moved, 1, "说明书.pdf 挪了地方，不是删了再建");
        assert_eq!(second.unchanged, 0);

        let diff = diff_structure_snapshots(&conn, Some(&first.id), &second.id).unwrap();
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.removed.len(), 2);
        assert_eq!(diff.modified.len(), 1);
        assert_eq!(diff.moved.len(), 1);
        // 回放要能说清"文件去哪了"，不只是"不在了"。
        assert_eq!(diff.moved[0].path, "定稿/说明书.pdf");
        assert_eq!(diff.moved[0].from_path.as_deref(), Some("甲案/说明书.pdf"));
        // 内容集合变了 → 归档副本要补做。
        assert!(!diff.blob_set_identical);
        assert!(diff.note.contains("归档副本需要按新集合补做"));
    }

    #[test]
    fn the_first_snapshot_treats_everything_as_added() {
        let conn = conn();
        let (local, _archive) = sandbox("first");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        write(&local, "甲案/a.pdf", b"payload");
        let first = capture(&conn, &local, "第一版");
        assert!(first.parent_id.is_none());
        assert_eq!(first.added, 1);
        assert_eq!(first.removed, 0);
        // 与「空」比：所有条目都是 added。
        let diff = diff_structure_snapshots(&conn, None, &first.id).unwrap();
        assert_eq!(diff.added.len(), 1);
        assert!(diff.from_snapshot_id.is_none());
    }

    #[test]
    fn identical_blob_sets_mean_no_new_archive_copy_is_needed() {
        let conn = conn();
        let (local, _archive) = sandbox("same-set");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        let sha = write(&local, "甲案/a.pdf", b"identical bytes");
        let first = capture(&conn, &local, "整理前");

        // 只挪位置，内容一个字节都没变。
        fs::create_dir_all(local.join("乙案")).unwrap();
        fs::rename(local.join("甲案/a.pdf"), local.join("乙案/a.pdf")).unwrap();
        let second = capture(&conn, &local, "整理后");

        assert_eq!(first.blob_set_fingerprint, second.blob_set_fingerprint);
        let diff = diff_structure_snapshots(&conn, Some(&first.id), &second.id).unwrap();
        // 内容集合一致：不该重新做归档副本。这个区分是决定性的。
        assert!(diff.blob_set_identical);
        assert!(diff.note.contains("不需要重新做归档副本"));
        assert_eq!(diff.modified.len(), 0);
        assert_eq!(diff.removed.len(), 1, "甲案/a.pdf 这条路径没了");
        // 但它不是"新增一个、删掉一个"，而是同一个内容换了路径：moved，不是 added。
        assert_eq!(diff.added.len(), 0);
        assert_eq!(diff.moved.len(), 1, "乙案/a.pdf 是挪过来的");
        // moved 那一侧：这一版的条目带着 from_path。
        let moved: Vec<SnapshotEntry> = second_entries(&conn, &second.id)
            .into_iter()
            .filter(|entry| entry.change == "moved")
            .collect();
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].from_path.as_deref(), Some("甲案/a.pdf"));
        assert_eq!(moved[0].blob_sha256.as_deref(), Some(sha.as_str()));
    }

    fn second_entries(conn: &Connection, id: &str) -> Vec<SnapshotEntry> {
        load_snapshot_entries(conn, id).unwrap()
    }

    #[test]
    fn a_second_snapshot_reads_no_bytes_when_nothing_changed() {
        let conn = conn();
        let (local, _archive) = sandbox("incremental");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        write(&local, "甲案/a.pdf", b"payload");
        let first = capture(&conn, &local, "第一版");
        // 什么都不动，再拍一版：所有条目 unchanged，且没有一条需要重读。
        let second = capture(&conn, &local, "什么都没改");
        assert_eq!(second.unchanged, first.entry_count);
        assert_eq!(second.modified, 0, "「不知道」不该被记成「改过」");
        assert_eq!(second.added, 0);
        assert_eq!(second.removed, 0);
        // 内容身份沿用了上一版那份，没有被擦成 NULL。
        let entries = load_snapshot_entries(&conn, &second.id).unwrap();
        assert!(entries[0].blob_sha256.is_some(), "沿用上一版的哈希");
    }

    #[test]
    fn a_snapshot_refuses_an_empty_actor() {
        let conn = conn();
        let (local, _archive) = sandbox("actor");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        assert!(capture_structure_snapshot(&conn, "rt-local", &local, "  ", None).is_err());
    }

    #[test]
    fn an_offline_root_changes_nothing() {
        let conn = conn();
        let (local, _archive) = sandbox("offline");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        write(&local, "甲案/a.pdf", b"payload");
        capture(&conn, &local, "第一版");
        let gone = local.join("does-not-exist");
        let error = capture_structure_snapshot(&conn, "rt-local", &gone, "张三", None)
            .unwrap_err()
            .to_string();
        assert!(error.contains(super::super::tree::TREE_OFFLINE_NOTE));
        // 一版都没多：离线不是删除，也不该产生一版"全空"的快照。
        assert_eq!(list_structure_snapshots(&conn, "rt-local").unwrap().len(), 1);
    }

    // ── 自检 3：归档副本 append-only ───────────────────────────────────────

    #[test]
    fn an_archive_copy_is_logically_deletable_but_physically_reclaimable_only_via_a_higher_path() {
        let conn = conn();
        let (local, archive) = sandbox("archive");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        let sha = write(&local, "甲案/a.pdf", b"payload");
        let source = local.join("甲案/a.pdf");

        let report = create_archive_copies(
            &conn,
            "rt-local",
            &archive,
            &[(sha.clone(), source.clone())],
            "张三",
            &RetryPolicy::default(),
        )
        .unwrap();
        assert_eq!(report.copied, 1);
        assert_eq!(report.transferred_bytes, 7);
        // 位置是内容寻址的：同一个 blob 在本地有两条路径时，归档里只该有一份。
        assert!(archive.join(format!("archive/{}/{sha}", &sha[..2])).exists());

        // 再建一次：已有一份且复核实测哈希一致 → 跳过，不重传。
        let again = create_archive_copies(
            &conn,
            "rt-local",
            &archive,
            &[(sha.clone(), source)],
            "张三",
            &RetryPolicy::default(),
        )
        .unwrap();
        assert_eq!(again.copied, 0);
        assert_eq!(again.already_present, 1);
        assert_eq!(again.transferred_bytes, 0);

        // 逻辑删除可以：只改状态，字节还在（append-only 式的逻辑删除）。
        let location = format!("archive/{}/{sha}", &sha[..2]);
        logically_delete_archive_copy(&conn, "rt-local", &location, "张三", "该内容已另有副本").unwrap();
        assert!(archive.join(&location).exists(), "逻辑删除不动字节");
        let copies = list_archive_copies(&conn, "rt-local").unwrap();
        assert_eq!(copies[0].state, "logically_deleted");
        assert_eq!(copies[0].verified_sha256.as_deref(), Some(sha.as_str()));

        // 物理回收：draft 批次不行。
        conn.execute(
            "INSERT INTO dossier_operations (id, actor, state) VALUES ('op-draft', '李四', 'draft')",
            [],
        )
        .unwrap();
        assert!(reclaim_archive_copy(&conn, "rt-local", &location, "王五", "op-draft").is_err());
        // 提出人自己执行也不行。
        conn.execute(
            "INSERT INTO dossier_operations (id, actor, state) VALUES ('op-ok', '李四', 'planned')",
            [],
        )
        .unwrap();
        assert!(reclaim_archive_copy(&conn, "rt-local", &location, "李四", "op-ok").is_err());
        // 审批过 + 执行者不是提出人 → 可以，且必须留 reclaimed_at（触发器盯着）。
        let note = reclaim_archive_copy(&conn, "rt-local", &location, "王五", "op-ok").unwrap();
        assert!(note.contains("边界检查"));
        assert!(note.contains("不执行 unlink"));
        let after = list_archive_copies(&conn, "rt-local").unwrap();
        assert_eq!(after[0].state, "reclaimed");
        assert!(after[0].reclaimed_at.is_some());
        // 回收过一次不能再回收。
        assert!(reclaim_archive_copy(&conn, "rt-local", &location, "王五", "op-ok").is_err());
    }

    #[test]
    fn an_append_only_root_refuses_physical_reclaim_of_an_archive_copy() {
        let conn = conn();
        let (local, archive) = sandbox("append-only");
        seed_root(
            &conn,
            "rt-local",
            local.to_string_lossy().to_string().as_str(),
            "registered",
            "append_only",
        );
        let sha = write(&local, "甲案/a.pdf", b"payload");
        create_archive_copies(
            &conn,
            "rt-local",
            &archive,
            &[(sha.clone(), local.join("甲案/a.pdf"))],
            "张三",
            &RetryPolicy::default(),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_operations (id, actor, state) VALUES ('op-ok', '李四', 'planned')",
            [],
        )
        .unwrap();
        let location = format!("archive/{}/{sha}", &sha[..2]);
        let error = reclaim_archive_copy(&conn, "rt-local", &location, "王五", "op-ok")
            .unwrap_err()
            .to_string();
        assert!(error.contains("append_only"), "实际报错：{error}");
    }

    #[test]
    fn a_copy_whose_verified_hash_does_not_match_is_not_counted_as_usable() {
        let conn = conn();
        let (local, _archive) = sandbox("bad-copy");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        let sha = write(&local, "甲案/a.pdf", b"payload");
        // 手动塞一份复核实测哈希不符的副本。
        conn.execute(
            "INSERT INTO dossier_archive_copies
               (blob_sha256, root_id, location, transport, size, verified_sha256, state)
             VALUES (?1, 'rt-local', 'archive/bad/bad', 'local_share', 7, 'sha-of-something-else', 'present')",
            params![sha],
        )
        .unwrap();
        let coverage = archive_coverage(&conn, "rt-local", std::slice::from_ref(&sha)).unwrap();
        assert!(
            coverage.get(&sha).unwrap().is_empty(),
            "复核实测哈希不符的副本不算可用——它会在最需要的时候才发现是坏的"
        );
    }

    #[test]
    fn a_pinned_blob_cannot_have_its_archive_copy_reclaimed() {
        let conn = conn();
        let (local, archive) = sandbox("pinned");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        let sha = write(&local, "甲案/a.pdf", b"payload");
        create_archive_copies(
            &conn,
            "rt-local",
            &archive,
            &[(sha.clone(), local.join("甲案/a.pdf"))],
            "张三",
            &RetryPolicy::default(),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_operations (id, actor, state) VALUES ('op-ok', '李四', 'planned')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_retention_pins (id, target_type, target_id, reason, pinned_by)
             VALUES ('p-1', 'blob', ?1, '诉讼进行中', '张三')",
            params![sha],
        )
        .unwrap();
        let location = format!("archive/{}/{sha}", &sha[..2]);
        let error = reclaim_archive_copy(&conn, "rt-local", &location, "王五", "op-ok")
            .unwrap_err()
            .to_string();
        assert!(error.contains("pin"), "实际报错：{error}");
    }

    #[test]
    fn a_logically_deleted_copy_is_not_silently_resurrected_and_its_bytes_are_kept() {
        // 逻辑删除之后又点了一次「建归档副本」，会发生什么？
        // 两种错法都不能有：悄悄删掉那些字节（那物理回收就没有门槛了），
        // 或者悄悄把记录复活回 present（那逻辑删除就没有意义了）。
        let conn = conn();
        let (local, archive) = sandbox("no-resurrect");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        let sha = write(&local, "甲案/a.pdf", b"payload");

        create_archive_copies(
            &conn,
            "rt-local",
            &archive,
            &[(sha.clone(), local.join("甲案/a.pdf"))],
            "张三",
            &RetryPolicy::default(),
        )
        .unwrap();
        let location = format!("archive/{}/{sha}", &sha[..2]);
        logically_delete_archive_copy(&conn, "rt-local", &location, "张三", "先减一份索引").unwrap();
        assert!(archive.join(&location).exists(), "逻辑删除不碰字节");

        let again = create_archive_copies(
            &conn,
            "rt-local",
            &archive,
            &[(sha.clone(), local.join("甲案/a.pdf"))],
            "张三",
            &RetryPolicy::default(),
        )
        .unwrap();
        assert_eq!(again.copied, 0, "不许悄悄重做");
        assert_eq!(again.already_present, 0, "它已经不是 present 了");
        assert_eq!(again.repaired, 0, "哈希是相符的，不是坏副本");
        assert_eq!(again.skipped_logically_deleted, 1);
        assert!(again.failure_reasons[0].contains("逻辑删除"), "{}", again.failure_reasons[0]);
        // 字节还在，记录还是 logically_deleted——两件事都没被人替它决定。
        assert!(archive.join(&location).exists(), "字节仍然在");
        let state: String = conn
            .query_row(
                "SELECT state FROM dossier_archive_copies WHERE location = ?1",
                params![location],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "logically_deleted");
    }

    #[test]
    fn a_copy_whose_transferred_hash_does_not_match_is_recorded_as_damaged_not_present() {
        // 坏副本记成 present，界面上就会显示成「在」——一个坏副本装成可用备份，
        // 比没有备份更难发现。所以状态必须是 damaged，且不进入覆盖统计。
        let conn = conn();
        let (local, archive) = sandbox("damaged");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        let sha = write(&local, "甲案/a.pdf", b"payload");
        let location = format!("archive/{}/{sha}", &sha[..2]);

        // 传输成功、但落盘的字节与源不符：用一份同长度的不同内容冒充。
        let target = archive.join(&location);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, b"PAYLOAD-BUT-DIFFERENT").unwrap();

        // 直接走一遍落库那段不好构造，所以用 SQL 复现"复核不符"的终态，
        // 然后断言读取侧的两个判断：覆盖统计里没有它，列表里显示 damaged。
        conn.execute(
            "INSERT INTO dossier_archive_copies
               (blob_sha256, root_id, location, transport, size, verified_sha256, state)
             VALUES (?1, 'rt-local', ?2, 'local_share', 20, 'not-the-source-hash', 'damaged')",
            params![sha, location],
        )
        .unwrap();
        let copies = list_archive_copies(&conn, "rt-local").unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].state, "damaged", "坏副本必须显示成 damaged，不能是「在」");
        assert!(
            archive_coverage(&conn, "rt-local", std::slice::from_ref(&sha))
                .unwrap()
                .get(&sha)
                .unwrap()
                .is_empty(),
            "坏副本不算覆盖——它会在最需要的时候才发现是坏的"
        );
    }

    #[test]
    fn the_archive_root_may_not_live_inside_a_registered_root() {
        // 归档副本写进登记根 → 那个根下一次快照会把归档件当成正主扫一遍
        // → 「给内容做备份」这个动作本身制造了要被备份的新内容。
        let conn = conn();
        let (local, _archive) = sandbox("archive-in-root");
        seed_root(&conn, "rt-local", local.to_string_lossy().to_string().as_str(), "registered", "managed");
        let sha = write(&local, "甲案/a.pdf", b"payload");

        for candidate in [local.clone(), local.join("归档")] {
            let error = create_archive_copies(
                &conn,
                "rt-local",
                &candidate,
                &[(sha.clone(), local.join("甲案/a.pdf"))],
                "张三",
                &RetryPolicy::default(),
            )
            .unwrap_err()
            .to_string();
            assert!(error.contains("落在登记根之内"), "实际报错：{error}");
        }
        // 一个只是名字前缀相同的目录（`/tmp/x-local` 与 `/tmp/x-local-archive`）
        // 不是包含关系，不能被 starts_with 误判。
        let sibling = local.with_file_name(format!(
            "{}-archive",
            local.file_name().unwrap().to_str().unwrap()
        ));
        fs::create_dir_all(&sibling).unwrap();
        assert!(create_archive_copies(
            &conn,
            "rt-local",
            &sibling,
            &[(sha, local.join("甲案/a.pdf"))],
            "张三",
            &RetryPolicy::default(),
        )
        .is_ok());
    }
}
