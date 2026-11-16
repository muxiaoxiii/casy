//! M3.1–M3.3 远程同步：四记录模型、删除不传播、隔离区。
//!
//! 设计依据：实施计划 §8 M3.1–M3.3；设计文档 §2 不变量 9 / 15 / 16 / 19。
//! 外部参照：Restic / Borg 的「镜像不是备份」、Syncthing 与 Resilio 的
//! `.sync-conflict-*` 产物、iManage 的保留期覆盖层。
//!
//! 本模块的硬边界：
//! - **同步 = 集合差分 + 传输 + 日志，不做冲突解决**（不变量 15）。
//!   不存在「本地赢」或「远程赢」。同路径不同哈希 → 两侧各记一条，
//!   谁也不覆盖谁，人的裁决走 `dossier_proposals`。
//! - **删除不传播**（不变量 16）。本地删除只让本地位置记录失效，
//!   **不产生远程删除**；远程删除进隔离区（保留原路径与 blob 映射，可恢复）。
//! - **离线不是删除**（不变量 9）。根不可达时**什么都不观测、什么都不改**——
//!   一次 SMB 瞬断不该让一百个文件进隔离区。所以远程删除要连续
//!   [`REMOTE_MISS_CONFIRMATIONS`] 次观测都缺才判定。
//! - **绝不虚构修改者**（不变量 19）。casy 介入了的项有完整 actor；
//!   远程侧观测到的项 actor 一律 NULL，只有可观测证据（mtime / owner /
//!   检测时间）。这条不只是约定——v59 的触发器
//!   `trg_dossier_sync_items_attribution_matches_actor` 在数据库层就不允许
//!   `attribution='remote_unknown'` 带 actor。
//! - **不干预其他同步软件**。发现 `.sync-conflict-…` 等产物时告警并暂停该根的
//!   *自动*同步，不清理、不删除、不改名——那是别人的文件。
//! - **状态机只有一套**：§11 的 `dossier_operations`。`dossier_sync_jobs`
//!   只挂一个 `operation_id`，不另造一套状态。
//!
//! ## `dossier_remote_state` 的刷新时机（本任务报告要求写清的一点）
//!
//! 它是**上次观测的缓存**，不是事实源；事实源是远程根本身。刷新策略是
//! **按路径增量，绝不全量重扫内容**：
//!
//! 1. 走一次目录遍历（`read_dir`，不跟随 symlink）。这一步躲不掉——
//!    不列目录就发现不了远程新增的文件。但它只 `stat`，不读字节。
//! 2. 对每条路径，`size` + `mtime` 与库里记录相同 → **直接复用库里的哈希**，
//!    一个字节都不读（`reused_hash`）。SMB 上重读一遍 92 TB 是纯浪费。
//! 3. `size` / `mtime` 变了、或这条路径库里没有 → 才算哈希（`rehashed`）。
//! 4. 遍历范围可以用 `sub_path` 收窄，于是大根可以只同步一个子树。
//! 5. **没被遍历到的路径一律不动**：局部遍历不产生任何"删除"结论。
//!
//! 代价：`size`+`mtime` 没变但内容变了（有人原地改回同样大小）会被漏掉。
//! 这是刻意的取舍——mtime 不变的原地改写极少，而全量重哈希的流量成本是实的。
//! 真要核准时跑 `mode=full`，那条路会重算所有哈希。

use crate::db;
use rusqlite::{params, Connection, OptionalExtension};
use super::tree::{self, KnownStats};
use super::transport::{put_with_retry, LocalShareTransport, RetryPolicy};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

// ── 枚举与常量 ───────────────────────────────────────────────────────────────

/// 差分结果四类（实施计划 §8 M3.2 的表）。
pub const SYNC_KINDS: [&str; 4] = [
    "push_only_local",
    "pull_candidate",
    "same_blob_two_paths",
    "same_path_two_blobs",
];

/// 同步方向。
pub const SYNC_DIRECTIONS: [&str; 3] = ["push", "pull", "both"];

/// 远程观测状态。
pub const REMOTE_STATES: [&str; 3] = ["present", "missing", "quarantined"];

/// 归属三值。`casy` 必须有 actor；`remote_unknown` 必须没有。
pub const SYNC_ATTRIBUTIONS: [&str; 3] = ["casy", "remote_unknown", "none"];

/// 连续多少次观测都缺，才把一条远程记录判成"远程删除"并送进隔离区。
///
/// 2 次而不是 1 次：一次没看到可能只是 SMB 瞬断、文件正在被另一个进程写、
/// 或者目录列举被截断。为省这一次观测把用户的文件送进隔离区，代价不对称。
pub const REMOTE_MISS_CONFIRMATIONS: i64 = 2;

/// 传输缓冲。固定 256 KiB，与文件大小无关——大文件不整份读入内存。
pub const TRANSFER_CHUNK_BYTES: usize = 256 * 1024;

/// 我们自己的临时文件前缀。恢复时只清这个前缀的，别人的文件一概不碰。
pub const SYNC_TEMP_PREFIX: &str = ".casy-sync-";

/// 其他同步软件的产物标记（前缀或后缀匹配，全部与 locale 无关）。
///
/// 只列**确定无疑**的标记。Dropbox 的「冲突副本」在中文系统里叫
/// 「（冲突的副本）」、英文里叫「(conflicted copy)」，按名字匹配会漏，
/// 所以不列——漏报的代价是"没暂停自动同步"，误报的代价是"把用户文件
/// 当成冲突件并在界面上报警"，后者更难看。
pub const FOREIGN_SYNC_MARKERS: [(&str, &str); 6] = [
    (".sync-conflict-", "Resilio Sync / Syncthing 冲突副本"),
    (".sync-temp-", "Syncthing 临时文件"),
    ("~syncthing~", "Syncthing 临时文件后缀"),
    (".!sync", "BitTorrent Sync 未完成文件"),
    (".bts", "BitTorrent Sync 临时后缀"),
    (".stfolder", "Syncthing 版本目录"),
];

/// 根离线时 `observe_remote_root` 的错误信息前缀。与 `tree::TREE_OFFLINE_NOTE` 同文，
/// 这样 `refresh_remote_state` 认得出「这是离线，不是别的错」。
const OFFLINE_NOTE: &str = crate::dossier::tree::TREE_OFFLINE_NOTE;

// ── 数据结构 ─────────────────────────────────────────────────────────────────

/// 远程侧的一条路径观测。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteObservation {
    pub path: String,
    /// `None` = size/mtime 未变，直接复用库里的哈希，本次没有读字节。
    pub blob_sha256: Option<String>,
    pub size: i64,
    pub mtime_ms: Option<i64>,
    pub owner: Option<String>,
}

/// `dossier_remote_state` 的一行（含状态）。给界面列「远程观测到的路径」用。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierRemoteStateRow {
    pub path: String,
    pub state: String,
    pub blob_sha256: Option<String>,
    pub size: Option<i64>,
    pub mtime_ms: Option<i64>,
    pub owner: Option<String>,
    pub observed_at: Option<String>,
    pub missing_since: Option<String>,
    pub miss_count: i64,
    pub quarantined_at: Option<String>,
    pub quarantine_reason: Option<String>,
    pub restored_at: Option<String>,
}

/// 本地侧的一条路径记录（来自 `case_files`）。
#[derive(Debug, Clone)]
pub struct LocalEntry {
    pub file_id: String,
    pub path: String,
    pub blob_sha256: Option<String>,
    pub size: Option<i64>,
}

/// 远程侧库里的一条记录。
#[derive(Debug, Clone)]
pub struct RemoteEntry {
    pub path: String,
    pub blob_sha256: Option<String>,
    pub size: Option<i64>,
}

/// 一条差分结果。
#[derive(Debug, Clone)]
pub struct SyncDiff {
    pub kind: &'static str,
    pub side: &'static str,
    pub path: String,
    pub blob_sha256: Option<String>,
    pub size: Option<i64>,
    pub local_file_id: Option<String>,
    pub other_path: Option<String>,
    pub other_blob_sha256: Option<String>,
    pub attribution: &'static str,
}

/// 刷新 `dossier_remote_state` 的报告。
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRefreshReport {
    pub root_id: String,
    /// 本次观测到的路径数（= 目录里实际看到的文件数）。
    pub observed: usize,
    pub newly_seen: usize,
    /// stat 变了或没记录，于是真算了哈希的。
    pub rehashed: usize,
    /// stat 没变，直接复用库里哈希、一个字节没读的。
    pub reused_hash: usize,
    /// 这次没看到、但还没到判定门槛的。
    pub missing: usize,
    /// 这次跨过门槛、进隔离区的。
    pub quarantined: usize,
    /// 之前缺的这次又出现了。
    pub restored: usize,
    /// 遍历范围外的记录，一条都没动。
    pub out_of_scope_untouched: usize,
    /// 存在但读不了的路径：既不更新记录也不算缺失。学不到东西就不改。
    pub unreadable: Vec<String>,
    /// 根离线时为真：整个刷新是空操作。
    pub root_offline: bool,
}

/// 一次同步计划（差分结果 + 批次信息）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierSyncPlan {
    pub job_id: String,
    pub operation_id: String,
    pub root_id: String,
    pub direction: String,
    pub state: String,
    pub actor: Option<String>,
    pub item_count: usize,
    pub push_count: usize,
    pub pull_candidate_count: usize,
    pub same_blob_two_paths_count: usize,
    pub same_path_two_blobs_count: usize,
    /// 本地有、远程也有且哈希一致的：不在四项里，因为不需要任何动作。
    pub in_sync_count: usize,
    /// 本地**已删**、远程仍在的条数。不当成待拉取，但要报出来（不变量 16）。
    pub local_deleted_remote_present_count: usize,
    pub items: Vec<DossierSyncItem>,
}

/// 一个同步项（`dossier_sync_items` 全列）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierSyncItem {
    pub job_id: String,
    pub seq: i64,
    pub kind: String,
    pub side: String,
    pub path: String,
    pub blob_sha256: Option<String>,
    pub size: Option<i64>,
    pub local_file_id: Option<String>,
    pub other_path: Option<String>,
    pub other_blob_sha256: Option<String>,
    pub attribution: String,
    pub actor: Option<String>,
    pub phase: String,
    pub error: Option<String>,
    pub evidence_json: Option<String>,
}

/// 一次同步运行的报告。
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierSyncRunReport {
    pub job_id: String,
    pub operation_id: String,
    pub root_id: String,
    pub state: String,
    /// 真传到远程的字节数。
    pub transferred_bytes: u64,
    pub transferred_files: usize,
    /// 仅远程有：记录了，没有拉取。
    pub recorded_only: usize,
    /// 两侧同哈希不同路径：两条位置记录都留着。
    pub two_locations_kept: usize,
    /// 同路径不同哈希：产生了两条归属记录 + 一条待裁决提案，没有覆盖任何一侧。
    pub diverged: usize,
    pub failed: usize,
    pub failure_reasons: Vec<String>,
    /// **本地删除没有产生任何远程删除**（不变量 16）。这个计数是给人看的：
    ///   它回答"我们故意没做什么"。
    pub local_deletions_not_propagated: usize,
    /// 这一批没有删除任何远程文件。说清楚，免得看报告的人以为同步会清理。
    pub note: String,
}

/// 一条隔离区记录。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuarantinedRemote {
    pub root_id: String,
    pub path: String,
    pub blob_sha256: Option<String>,
    pub size: Option<i64>,
    pub missing_since: Option<String>,
    pub miss_count: i64,
    pub quarantined_at: Option<String>,
    pub quarantine_reason: Option<String>,
    /// 这条记录还能不能凭它把内容找回来。
    pub recoverable: bool,
}

/// 发现的其他同步软件产物。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ForeignSyncArtifact {
    pub path: String,
    pub marker: String,
    pub meaning: String,
}

/// 一个根的自动同步开关状态。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AutoSyncState {
    pub root_id: String,
    /// 自动同步是否被暂停。**显式的人发起的同步不受影响**——暂停的是"自动"。
    pub paused: bool,
    pub reason: Option<String>,
    pub paused_at: Option<String>,
    pub paused_by: Option<String>,
    pub artifacts: Vec<ForeignSyncArtifact>,
}

/// 一个同步批次（`dossier_sync_jobs` + 关联 operation 的状态）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierSyncJob {
    pub id: String,
    pub root_id: String,
    pub operation_id: String,
    pub direction: String,
    pub actor: Option<String>,
    pub reason: Option<String>,
    pub state: String,
    pub created_at: Option<String>,
    pub finished_at: Option<String>,
}

/// 崩溃恢复的报告。
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SyncRecoveryReport {
    pub root_id: String,
    /// `finished_at` 为空且 operation 未终态的批次 = 被 kill -9 打断的。
    pub interrupted_jobs: Vec<DossierSyncJob>,
    /// 每个打断批次里已 `moved` 的项：重新核验远程内容是否真在、哈希是否对。
    pub reverified: usize,
    /// 核验不通过的项：回到 `planned`，重跑时重传。
    pub requeued: usize,
    /// 我们自己留下的孤儿临时文件（`.casy-sync-*.tmp`）。只清这些。
    pub orphan_temps: Vec<String>,
    pub orphan_temps_removed: usize,
    /// 恢复后能不能直接接着跑。
    pub resumable: bool,
    pub note: String,
}

// ── 远程观测 ─────────────────────────────────────────────────────────────────

/// 遍历远程根，产出每条路径的观测。
///
/// **只 `stat`，不读字节**，除非 `size`/`mtime` 与 `known` 里的记录不符、
/// 或那条路径根本没有记录。`known` 的 key 是规范化相对路径，value 是
/// `(size, mtime_ms)`。
///
/// 根不可达时返回 `Err`，并且**一个字节都不读、一条记录都不改**——
/// 调用方（`refresh_remote_state`）据此整体跳过，不把"没看到"当成"已删除"。
///
/// 真正的遍历在 `dossier::tree::observe_tree`——那段代码是 dossier 里流量最敏感的，
/// 与本地结构快照共用一份。各写一遍的话，其中一处迟早会退化回全量重读。
pub fn observe_remote_root(
    root: &Path,
    known: &KnownStats,
    options: &ObserveOptions,
) -> anyhow::Result<Vec<RemoteObservation>> {
    let walk = tree::WalkOptions {
        sub_path: options.sub_path.clone(),
        excluded_dirs: options.excluded_dirs.clone().unwrap_or_default(),
        force_rehash: options.force_rehash,
    };
    let entries = tree::observe_tree(root, known, &walk)?;
    Ok(entries
        .into_iter()
        .map(|entry| RemoteObservation {
            path: entry.path,
            // None = 这次没读字节，调用方沿用库里那份哈希。
            blob_sha256: entry.sha256,
            size: entry.size,
            mtime_ms: entry.mtime_ms,
            // 远程 owner 恒为 None：Rust 稳定版没有可移植查询，
            // 而拿 uid 号或"当前登录用户"去填就是虚构修改者（不变量 19）。
            owner: None,
        })
        .collect())
}

/// 遍历选项。
#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct ObserveOptions {
    /// 只遍历这个相对子目录及其子树。空串等于不设。
    pub sub_path: Option<String>,
    /// 跳过的目录名。
    pub excluded_dirs: Option<Vec<String>>,
    /// 强制重算所有哈希（`mode=full`）。默认只重算变了的。
    pub force_rehash: bool,
}

impl ObserveOptions {
    /// 规范化的范围前缀（`"甲案/"`）。空 / 未设 → `None`。
    pub fn scope_prefix(&self) -> Option<String> {
        let raw = self.sub_path.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        Some(format!("{}/", super::relative_key(raw).trim_end_matches('/')))
    }
}

/// 读出某个根当前的远程记录，用于 `observe_remote_root` 的 `known`。
pub fn known_remote_stats(
    conn: &Connection,
    root_id: &str,
) -> anyhow::Result<HashMap<String, (i64, Option<i64>)>> {
    let mut out = HashMap::new();
    let mut statement = conn.prepare(
        "SELECT path, size, remote_mtime_ms FROM dossier_remote_state
         WHERE root_id = ?1 AND state = 'present'",
    )?;
    let rows = statement.query_map(params![root_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<i64>>(1)?,
            row.get::<_, Option<i64>>(2)?,
        ))
    })?;
    for row in rows {
        let (path, size, mtime) = row?;
        out.insert(path, (size.unwrap_or(-1), mtime));
    }
    Ok(out)
}

/// 把一次观测写进 `dossier_remote_state`，并处理"这次没看到"的记录。
///
/// **只有遍历范围内的记录才允许被判成缺失。** 局部遍历（`sub_path`）看到的
/// 东西少，拿它去推断范围外"被删了"是纯粹的误判。
pub fn record_observations(
    conn: &Connection,
    root_id: &str,
    observations: &[RemoteObservation],
    scope: Option<&str>,
) -> anyhow::Result<RemoteRefreshReport> {
    let now = db::now_local();
    let mut report = RemoteRefreshReport {
        root_id: root_id.to_string(),
        observed: observations.len(),
        ..Default::default()
    };

    for observation in observations {
        let existed: Option<(i64, Option<i64>)> = conn
            .query_row(
                "SELECT size, remote_mtime_ms FROM dossier_remote_state
                 WHERE root_id = ?1 AND path = ?2",
                params![root_id, observation.path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if existed.is_none() {
            report.newly_seen += 1;
        }
        if observation.blob_sha256.is_some() {
            report.rehashed += 1;
        } else {
            report.reused_hash += 1;
        }
        let was_missing = conn
            .query_row(
                "SELECT state FROM dossier_remote_state WHERE root_id = ?1 AND path = ?2",
                params![root_id, observation.path],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|state| state != "present")
            .unwrap_or(false);
        if was_missing {
            report.restored += 1;
        }
        // 哈希沿用库里那份：本次没读字节，不能把已知的内容身份擦成 NULL。
        let blob = match &observation.blob_sha256 {
            Some(sha) => sha.clone(),
            None => conn
                .query_row(
                    "SELECT blob_sha256 FROM dossier_remote_state
                     WHERE root_id = ?1 AND path = ?2",
                    params![root_id, observation.path],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .unwrap_or_default(),
        };
        conn.execute(
            "INSERT INTO dossier_remote_state
               (root_id, path, blob_sha256, size, observed_at, state,
                missing_since, miss_count, remote_mtime_ms, restored_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'present', NULL, 0, ?6,
                     CASE WHEN ?7 THEN ?5 ELSE NULL END)
             ON CONFLICT(root_id, path) DO UPDATE SET
               blob_sha256 = excluded.blob_sha256,
               size = excluded.size,
               observed_at = excluded.observed_at,
               state = 'present',
               missing_since = NULL,
               miss_count = 0,
               remote_mtime_ms = excluded.remote_mtime_ms,
               restored_at = CASE
                 WHEN dossier_remote_state.state <> 'present' THEN excluded.observed_at
                 ELSE dossier_remote_state.restored_at
               END",
            params![
                root_id,
                observation.path,
                blob,
                observation.size,
                now,
                observation.mtime_ms,
                was_missing
            ],
        )?;
    }

    // 范围内的记录里，这次没看到的：计数；够了就进隔离区。
    //
    // 候选集是 `present` + `missing`：`missing` 是上一轮没看到、还没到门槛的，
    // 这一轮必须再看它一次才能把 miss_count 推到 2。只查 `present` 会让
    // "第一次没看到"永远停在 missing，隔离区永远不会被触发。
    // `quarantined` 不在候选集里——它已经终局，只有再次观测到才会被恢复。
    let seen: Vec<&str> = observations.iter().map(|o| o.path.as_str()).collect();
    let scope_prefix = scope.and_then(|sub| {
        let trimmed = sub.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(format!("{}/", super::relative_key(trimmed).trim_end_matches('/')))
        }
    });
    let candidates: Vec<String> = match &scope_prefix {
        Some(prefix) => conn
            .prepare(
                "SELECT path FROM dossier_remote_state
                 WHERE root_id = ?1 AND state IN ('present','missing') AND path LIKE ?2",
            )?
            .query_map(params![root_id, format!("{prefix}%")], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        None => conn
            .prepare(
                "SELECT path FROM dossier_remote_state
                 WHERE root_id = ?1 AND state IN ('present','missing')",
            )?
            .query_map(params![root_id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    };
    for path in candidates {
        if seen.contains(&path.as_str()) {
            continue;
        }
        let (missing_since, miss_count): (Option<String>, i64) = conn
            .query_row(
                "SELECT missing_since, miss_count FROM dossier_remote_state
                 WHERE root_id = ?1 AND path = ?2",
                params![root_id, path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .unwrap_or((None, 0));
        let next_miss = miss_count + 1;
        if next_miss >= REMOTE_MISS_CONFIRMATIONS {
            conn.execute(
                "UPDATE dossier_remote_state
                 SET state = 'quarantined', miss_count = ?3,
                     missing_since = COALESCE(missing_since, ?4),
                     quarantined_at = ?4,
                     quarantine_reason = COALESCE(quarantine_reason, ?6)
                 WHERE root_id = ?1 AND path = ?2",
                params![
                    root_id,
                    path,
                    next_miss,
                    missing_since.as_deref().unwrap_or(&now),
                    now,
                    format!(
                        "连续 {next_miss} 次观测都未见到该路径；判定为远程删除，进隔离区（可恢复）"
                    ),
                ],
            )?;
            report.quarantined += 1;
        } else {
            conn.execute(
                "UPDATE dossier_remote_state
                 SET state = 'missing', miss_count = ?3, missing_since = COALESCE(missing_since, ?4)
                 WHERE root_id = ?1 AND path = ?2",
                params![root_id, path, next_miss, missing_since.as_deref().unwrap_or(&now)],
            )?;
            report.missing += 1;
        }
    }

    // 范围外的记录一条都没动，但要报出来，免得看报告的人以为"全覆盖"。
    // 同样把 missing 算进来：它也是"我们知道但没判定"的记录。
    report.out_of_scope_untouched = match &scope_prefix {
        Some(prefix) => conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_remote_state
                 WHERE root_id = ?1 AND state <> 'quarantined' AND path NOT LIKE ?2",
                params![root_id, format!("{prefix}%")],
                |row| row.get::<_, i64>(0),
            )?
            .max(0) as usize,
        None => 0,
    };

    Ok(report)
}

/// 刷新一个根的远程状态：遍历 + 落库。根离线时**整体空操作**。
pub fn refresh_remote_state(
    conn: &Connection,
    root_id: &str,
    root_path: &Path,
    options: &ObserveOptions,
) -> anyhow::Result<RemoteRefreshReport> {
    let known = known_remote_stats(conn, root_id)?;
    let observations = match observe_remote_root(root_path, &known, options) {
        Ok(observations) => observations,
        Err(error) => {
            // 离线不是删除：不观测就不改。这里连 missing 都不记。
            let report = RemoteRefreshReport {
                root_id: root_id.to_string(),
                root_offline: true,
                ..Default::default()
            };
            let message = error.to_string();
            if message.contains(OFFLINE_NOTE) {
                return Ok(report);
            }
            return Err(error);
        }
    };
    record_observations(conn, root_id, &observations, options.sub_path.as_deref())
}

// ── 集合差分 ─────────────────────────────────────────────────────────────────

/// 读本地一侧：`case_files` 里挂在这个根下、未删除、有相对路径的行。
pub fn local_entries(conn: &Connection, root_id: &str) -> anyhow::Result<Vec<LocalEntry>> {
    let mut statement = conn.prepare(
        "SELECT id, relative_path, blob_sha256, scan_size FROM case_files
         WHERE root_id = ?1 AND deleted_at IS NULL AND relative_path IS NOT NULL",
    )?;
    let rows = statement
        .query_map(params![root_id], |row| {
            Ok(LocalEntry {
                file_id: row.get(0)?,
                path: super::relative_key(&row.get::<_, String>(1)?),
                blob_sha256: row.get(2)?,
                size: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 本地**已删**记录的路径。这些不是"本地没有"，是"本地有意不要了"。
fn local_deleted_paths(conn: &Connection, root_id: &str) -> anyhow::Result<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT relative_path FROM case_files
         WHERE root_id = ?1 AND deleted_at IS NOT NULL AND relative_path IS NOT NULL",
    )?;
    let rows = statement
        .query_map(params![root_id], |row| {
            Ok(super::relative_key(&row.get::<_, String>(0)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 读远程一侧：只取 `present` 的。`missing` 的还没判定，`quarantined` 的是历史。
pub fn remote_entries(conn: &Connection, root_id: &str) -> anyhow::Result<Vec<RemoteEntry>> {
    let mut statement = conn.prepare(
        "SELECT path, blob_sha256, size FROM dossier_remote_state
         WHERE root_id = ?1 AND state = 'present'",
    )?;
    let rows = statement
        .query_map(params![root_id], |row| {
            Ok(RemoteEntry {
                path: row.get(0)?,
                blob_sha256: row.get(1)?,
                size: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 纯函数差分。不碰数据库、不碰文件系统——所以它能被直接测。
///
/// 四类处理（实施计划 §8 M3.2）：
///
/// | 差分结果 | 这里产出 |
/// | --- | --- |
/// | 仅本地有 | `push_only_local`（side=local，归属 casy） |
/// | 仅远程有 | `pull_candidate`（side=remote，归属 remote_unknown，**不自动拉取**） |
/// | 两侧同哈希不同路径 | `same_blob_two_paths`（两侧各一条，两条位置记录都留） |
/// | 同路径不同哈希 | `same_path_two_blobs` ×2（local 一条 + remote 一条，各自记归属） |
///
/// 同路径同哈希不出项——那不需要任何动作，但它会被数进 `in_sync`。
///
/// `locally_deleted` 是本地**已删**记录的路径。这些路径不出现在任何一类里：
/// 内容确实只在远程，但把它列成 `pull_candidate` 等于请人把刚删掉的东西再下一遍。
/// 它们单独数进 `DossierSyncPlan.local_deleted_remote_present_count`——看得见，
/// 但不被当成待拉取。删不删远程由人定（不变量 16）。
pub fn diff_sides(
    local: &[LocalEntry],
    remote: &[RemoteEntry],
    locally_deleted: &[String],
) -> (Vec<SyncDiff>, usize) {
    let local_by_path: HashMap<&str, &LocalEntry> =
        local.iter().map(|entry| (entry.path.as_str(), entry)).collect();
    let local_by_blob: HashMap<&str, &LocalEntry> = local
        .iter()
        .filter_map(|entry| entry.blob_sha256.as_deref().map(|blob| (blob, entry)))
        .collect();
    let remote_by_path: HashMap<&str, &RemoteEntry> =
        remote.iter().map(|entry| (entry.path.as_str(), entry)).collect();
    let remote_by_blob: HashMap<&str, &RemoteEntry> = remote
        .iter()
        .filter_map(|entry| entry.blob_sha256.as_deref().map(|blob| (blob, entry)))
        .collect();

    let mut out: Vec<SyncDiff> = Vec::new();
    let mut in_sync = 0usize;

    for entry in local {
        match remote_by_path.get(entry.path.as_str()) {
            None => {
                // 这条路径远程没有。但**这个内容**可能在远程的另一条路径上——
                // 那样就不该再传一份，否则同一个 blob 会在远程存两回。
                match entry
                    .blob_sha256
                    .as_deref()
                    .and_then(|blob| remote_by_blob.get(blob))
                {
                    Some(remote) if remote.path != entry.path => out.push(SyncDiff {
                        kind: "same_blob_two_paths",
                        side: "local",
                        path: entry.path.clone(),
                        blob_sha256: entry.blob_sha256.clone(),
                        size: entry.size,
                        local_file_id: Some(entry.file_id.clone()),
                        other_path: Some(remote.path.clone()),
                        other_blob_sha256: remote.blob_sha256.clone(),
                        attribution: "casy",
                    }),
                    _ => out.push(SyncDiff {
                        kind: "push_only_local",
                        side: "local",
                        path: entry.path.clone(),
                        blob_sha256: entry.blob_sha256.clone(),
                        size: entry.size,
                        local_file_id: Some(entry.file_id.clone()),
                        other_path: None,
                        other_blob_sha256: None,
                        attribution: "casy",
                    }),
                }
            }
            Some(remote) => {
                if remote.blob_sha256 == entry.blob_sha256 {
                    in_sync += 1;
                } else {
                    // 同路径不同哈希：**两侧各记一条，谁也不覆盖谁**（不变量 15）。
                    out.push(SyncDiff {
                        kind: "same_path_two_blobs",
                        side: "local",
                        path: entry.path.clone(),
                        blob_sha256: entry.blob_sha256.clone(),
                        size: entry.size,
                        local_file_id: Some(entry.file_id.clone()),
                        other_path: Some(remote.path.clone()),
                        other_blob_sha256: remote.blob_sha256.clone(),
                        attribution: "casy",
                    });
                    out.push(SyncDiff {
                        kind: "same_path_two_blobs",
                        side: "remote",
                        path: remote.path.clone(),
                        blob_sha256: remote.blob_sha256.clone(),
                        size: remote.size,
                        local_file_id: None,
                        other_path: Some(entry.path.clone()),
                        other_blob_sha256: entry.blob_sha256.clone(),
                        // 远程那一侧是谁改的，我们不知道，也不猜（不变量 19）。
                        attribution: "remote_unknown",
                    });
                }
            }
        }
    }

    for entry in remote {
        if local_by_path.contains_key(entry.path.as_str()) {
            continue; // 上面已经处理过这条路径了
        }
        if locally_deleted.iter().any(|path| path == &entry.path) {
            continue; // 本地已删：不算待拉取（见函数注释）
        }
        // 这个内容本地有没有？有 → 两条位置记录都留；没有 → 只记录，不拉取。
        match entry
            .blob_sha256
            .as_deref()
            .and_then(|blob| local_by_blob.get(blob))
        {
            Some(local) if local.path != entry.path => out.push(SyncDiff {
                kind: "same_blob_two_paths",
                side: "remote",
                path: entry.path.clone(),
                blob_sha256: entry.blob_sha256.clone(),
                size: entry.size,
                local_file_id: None,
                other_path: Some(local.path.clone()),
                other_blob_sha256: local.blob_sha256.clone(),
                attribution: "remote_unknown",
            }),
            _ => out.push(SyncDiff {
                kind: "pull_candidate",
                side: "remote",
                path: entry.path.clone(),
                blob_sha256: entry.blob_sha256.clone(),
                size: entry.size,
                local_file_id: None,
                other_path: None,
                other_blob_sha256: None,
                attribution: "remote_unknown",
            }),
        }
    }

    (out, in_sync)
}

// ── 批次生命周期 ─────────────────────────────────────────────────────────────

/// 建一个同步批次：差分 + 落 operation / job / items。
///
/// 版本号**不由系统给**（M2.2 第 3 条）：同路径不同哈希只产生提案，
/// 真正的新 revision 由人给了 major/minor 再 check in。
pub fn plan_sync(
    conn: &Connection,
    root_id: &str,
    actor: &str,
    direction: &str,
) -> anyhow::Result<DossierSyncPlan> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("同步必须记录操作者：空 actor 会让这批同步无法审计");
    }
    if !SYNC_DIRECTIONS.contains(&direction) {
        anyhow::bail!("未知同步方向 {direction}；仅支持 {}", SYNC_DIRECTIONS.join(" / "));
    }
    assert_auto_sync_not_paused(conn, root_id)?;

    let local = local_entries(conn, root_id)?;
    let remote = remote_entries(conn, root_id)?;
    let locally_deleted = local_deleted_paths(conn, root_id)?;
    let (diffs, in_sync) = diff_sides(&local, &remote, &locally_deleted);
    // 本地已删、远程仍在：报出来，但不当成待拉取。
    let local_deleted_remote_present = remote
        .iter()
        .filter(|entry| locally_deleted.iter().any(|path| path == &entry.path))
        .count();

    let operation_id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_operations (id, plan_hash, state, actor, reason, created_at, updated_at)
         VALUES (?1, NULL, 'draft', ?2, ?3, datetime('now','localtime'), datetime('now','localtime'))",
        params![
            operation_id,
            actor,
            format!("同步 {root_id}（{direction}）：{} 项差分", diffs.len())
        ],
    )?;

    let job_id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_sync_jobs (id, root_id, operation_id, direction, actor, reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            job_id,
            root_id,
            operation_id,
            direction,
            actor,
            format!("差分：{} 项", diffs.len())
        ],
    )?;

    let mut items = Vec::new();
    for (index, diff) in diffs.iter().enumerate() {
        let seq = index as i64 + 1;
        // remote_unknown 的项一律不带 actor：数据库层有触发器盯着这条。
        let item_actor = if diff.attribution == "casy" {
            Some(actor.to_string())
        } else {
            None
        };
        let evidence = evidence_json(diff);
        conn.execute(
            "INSERT INTO dossier_sync_items
               (job_id, seq, kind, side, path, blob_sha256, size, local_file_id,
                other_path, other_blob_sha256, attribution, actor, phase, evidence_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'planned', ?13)",
            params![
                job_id,
                seq,
                diff.kind,
                diff.side,
                diff.path,
                diff.blob_sha256,
                diff.size,
                diff.local_file_id,
                diff.other_path,
                diff.other_blob_sha256,
                diff.attribution,
                item_actor,
                evidence,
            ],
        )?;
        items.push(DossierSyncItem {
            job_id: job_id.clone(),
            seq,
            kind: diff.kind.to_string(),
            side: diff.side.to_string(),
            path: diff.path.clone(),
            blob_sha256: diff.blob_sha256.clone(),
            size: diff.size,
            local_file_id: diff.local_file_id.clone(),
            other_path: diff.other_path.clone(),
            other_blob_sha256: diff.other_blob_sha256.clone(),
            attribution: diff.attribution.to_string(),
            actor: item_actor,
            phase: "planned".to_string(),
            error: None,
            evidence_json: Some(evidence),
        });
    }

    set_operation_state(conn, &operation_id, "planned")?;
    write_audit(
        conn,
        "dossier_root",
        root_id,
        "sync_planned",
        &serde_json::json!({
            "jobId": job_id,
            "operationId": operation_id,
            "direction": direction,
            "items": diffs.len(),
            "inSync": in_sync,
            "localDeletedRemotePresent": local_deleted_remote_present,
        }),
    );

    Ok(DossierSyncPlan {
        job_id,
        operation_id,
        root_id: root_id.to_string(),
        direction: direction.to_string(),
        state: "planned".to_string(),
        actor: Some(actor.to_string()),
        item_count: items.len(),
        push_count: count_kind(&items, "push_only_local"),
        pull_candidate_count: count_kind(&items, "pull_candidate"),
        same_blob_two_paths_count: count_kind(&items, "same_blob_two_paths"),
        same_path_two_blobs_count: count_kind(&items, "same_path_two_blobs"),
        in_sync_count: in_sync,
        local_deleted_remote_present_count: local_deleted_remote_present,
        items,
    })
}

fn count_kind(items: &[DossierSyncItem], kind: &str) -> usize {
    items.iter().filter(|item| item.kind == kind).count()
}

/// 远程侧观测的证据。只有"看到的事实"：路径、时间、大小、mtime、owner。
/// **没有任何一项能推出"是谁改的"**，所以也不放任何猜测。
fn evidence_json(diff: &SyncDiff) -> String {
    serde_json::json!({
        "observedAt": db::now_local(),
        "side": diff.side,
        "path": diff.path,
        "blobSha256": diff.blob_sha256,
        "size": diff.size,
        "otherPath": diff.other_path,
        "otherBlobSha256": diff.other_blob_sha256,
        "note": "远程侧观测：只有可观测证据，没有修改者（不虚构）",
    })
    .to_string()
}

/// 读回一个批次（含全部项）。
pub fn load_job(conn: &Connection, job_id: &str) -> anyhow::Result<DossierSyncJob> {
    conn.query_row(
        "SELECT j.id, j.root_id, j.operation_id, j.direction, j.actor, j.reason,
                o.state, j.created_at, j.finished_at
         FROM dossier_sync_jobs j
         JOIN dossier_operations o ON o.id = j.operation_id
         WHERE j.id = ?1",
        params![job_id],
        |row| {
            Ok(DossierSyncJob {
                id: row.get(0)?,
                root_id: row.get(1)?,
                operation_id: row.get(2)?,
                direction: row.get(3)?,
                actor: row.get(4)?,
                reason: row.get(5)?,
                state: row.get(6)?,
                created_at: row.get(7)?,
                finished_at: row.get(8)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| anyhow::anyhow!("同步批次 {job_id} 不存在"))
}

/// 列出某个根的批次（新的在前）。
pub fn list_jobs(conn: &Connection, root_id: &str) -> anyhow::Result<Vec<DossierSyncJob>> {
    let mut statement = conn.prepare(
        "SELECT j.id, j.root_id, j.operation_id, j.direction, j.actor, j.reason,
                o.state, j.created_at, j.finished_at
         FROM dossier_sync_jobs j
         JOIN dossier_operations o ON o.id = j.operation_id
         WHERE j.root_id = ?1
         ORDER BY j.created_at DESC, j.id DESC",
    )?;
    let rows = statement
        .query_map(params![root_id], |row| {
            Ok(DossierSyncJob {
                id: row.get(0)?,
                root_id: row.get(1)?,
                operation_id: row.get(2)?,
                direction: row.get(3)?,
                actor: row.get(4)?,
                reason: row.get(5)?,
                state: row.get(6)?,
                created_at: row.get(7)?,
                finished_at: row.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn load_items(conn: &Connection, job_id: &str) -> anyhow::Result<Vec<DossierSyncItem>> {
    let mut statement = conn.prepare(
        "SELECT job_id, seq, kind, side, path, blob_sha256, size, local_file_id,
                other_path, other_blob_sha256, attribution, actor, phase, error, evidence_json
         FROM dossier_sync_items WHERE job_id = ?1 ORDER BY seq",
    )?;
    let rows = statement
        .query_map(params![job_id], |row| {
            Ok(DossierSyncItem {
                job_id: row.get(0)?,
                seq: row.get(1)?,
                kind: row.get(2)?,
                side: row.get(3)?,
                path: row.get(4)?,
                blob_sha256: row.get(5)?,
                size: row.get(6)?,
                local_file_id: row.get(7)?,
                other_path: row.get(8)?,
                other_blob_sha256: row.get(9)?,
                attribution: row.get(10)?,
                actor: row.get(11)?,
                phase: row.get(12)?,
                error: row.get(13)?,
                evidence_json: row.get(14)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn set_item_phase(conn: &Connection, item: &DossierSyncItem, phase: &str, error: Option<&str>) {
    let _ = conn.execute(
        "UPDATE dossier_sync_items SET phase = ?3, error = ?4 WHERE job_id = ?1 AND seq = ?2",
        params![item.job_id, item.seq, phase, error],
    );
}

fn set_operation_state(conn: &Connection, operation_id: &str, state: &str) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE dossier_operations SET state = ?1, updated_at = datetime('now','localtime')
         WHERE id = ?2",
        params![state, operation_id],
    )?;
    Ok(())
}

// ── 传输 ─────────────────────────────────────────────────────────────────────

/// 本地 → 远程的一次传输。**流式，固定 256 KiB 缓冲**，与文件大小无关。
///
/// - 目标已存在 → 拒绝（铁律 4：不覆盖，绝不自动追加 `-1`）。
/// - 先写同目录下的 `.casy-sync-*.tmp`，再 `rename` 到目标名：
///   同目录内 rename 是原子的，所以目标路径上永远不会出现半份文件。
/// - 中途失败 → 删掉自己那个 tmp，不在远程留下垃圾。
pub fn transfer_local_to_remote(local: &Path, remote: &Path) -> anyhow::Result<u64> {
    if remote.exists() {
        anyhow::bail!(
            "远程已存在 {}：不覆盖。若确需更新，先由人裁决两侧内容（不变量 15：没有「本地赢」）",
            remote.display()
        );
    }
    let parent = remote
        .parent()
        .ok_or_else(|| anyhow::anyhow!("目标没有父目录：{}", remote.display()))?;
    fs::create_dir_all(parent)?;
    let name = remote
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "payload".to_string());
    let temp = parent.join(format!("{SYNC_TEMP_PREFIX}{}-{name}", db::new_id()));

    let copied = match stream_copy(local, &temp) {
        Ok(copied) => copied,
        Err(error) => {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
    };
    if let Err(error) = fs::rename(&temp, remote) {
        let _ = fs::remove_file(&temp);
        return Err(anyhow::anyhow!(
            "rename 到 {} 失败：{error}",
            remote.display()
        ));
    }
    Ok(copied)
}

fn stream_copy(local: &Path, temp: &Path) -> anyhow::Result<u64> {
    let mut reader = fs::File::open(local)?;
    let mut writer = fs::File::create(temp)?;
    let mut buffer = vec![0u8; TRANSFER_CHUNK_BYTES];
    let mut copied = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
        copied += read as u64;
    }
    writer.flush()?;
    Ok(copied)
}

// ── 执行 ─────────────────────────────────────────────────────────────────────

/// 执行一个已计划的批次。**只处理 `planned` 的项**，所以中断后重跑是安全的。
pub fn run_sync(conn: &Connection, job_id: &str, actor: &str) -> anyhow::Result<DossierSyncRunReport> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("执行同步必须记录操作者");
    }
    let job = load_job(conn, job_id)?;
    if job.finished_at.is_some() {
        anyhow::bail!("批次 {job_id} 已经结束（finished_at 有值）；要再同步请新建一个批次");
    }
    if job.state != "planned" {
        anyhow::bail!(
            "批次 {job_id} 当前状态是 {}。只有已计划的批次能执行。",
            job.state
        );
    }
    let (local_root, remote_root) = resolve_roots(conn, &job.root_id)?;

    set_operation_state(conn, &job.operation_id, "validating")?;
    let items = load_items(conn, job_id)?;
    let mut report = DossierSyncRunReport {
        job_id: job_id.to_string(),
        operation_id: job.operation_id.clone(),
        root_id: job.root_id.clone(),
        state: "planned".to_string(),
        ..Default::default()
    };

    let local_paths: Vec<String> = local_entries(conn, &job.root_id)?
        .into_iter()
        .map(|entry| entry.path)
        .collect();

    for item in &items {
        if item.phase != "planned" {
            continue; // 已 committed / verified 的项不重做（崩溃恢复靠这条）
        }
        match item.kind.as_str() {
            "push_only_local" => {
                set_item_phase(conn, item, "prepared", None);
                let relative = super::relative_key(&item.path);
                let local_abs = match super::resolve_in_root(&local_root, &relative) {
                    Ok(path) => path,
                    Err(error) => {
                        fail_item(conn, item, &error.to_string(), &mut report);
                        continue;
                    }
                };
                // M3.5：走传输层，不再直接摸文件系统。这样 WebDAV / 已挂载共享
                // 走同一条代码路径，续传与重试也只用实现一遍。
                let transport = LocalShareTransport::new(&remote_root, job.root_id.clone());
                match put_with_retry(&transport, &local_abs, &relative, &RetryPolicy::default()) {
                    Ok(outcome) => {
                        set_item_phase(conn, item, "moved", None);
                        report.transferred_bytes += outcome.bytes;
                        report.transferred_files += 1;
                        // 传完立刻把远程状态改成"我们刚放上去的"：下一次同步的
                        // 差分才不会把同一个文件再判成"仅本地有"。
                        upsert_pushed_remote_state(conn, &job.root_id, &relative, item);
                        set_item_phase(conn, item, "verified", None);
                    }
                    Err(error) => fail_item(conn, item, &error.to_string(), &mut report),
                }
            }
            "pull_candidate" => {
                // 仅远程有：记录，**不自动拉取**。拉取必须是人显式发起的。
                set_item_phase(
                    conn,
                    item,
                    "skipped",
                    Some("仅远程有：已记录，未拉取。显式 pull 才传输"),
                );
                report.recorded_only += 1;
            }
            "same_blob_two_paths" => {
                // 两条位置记录都保留，一侧都不删。没有动作，也没有"以哪条为准"。
                set_item_phase(conn, item, "verified", None);
                report.two_locations_kept += 1;
            }
            "same_path_two_blobs" => {
                // 不覆盖任何一侧。提一条提案让人给版本号——系统不给版本号
                // （M2.2 第 3 条），也不判断哪一侧"对"。
                //
                // 一次分差产出两个 item（local + remote），但提案只提**一条**：
                // 要人裁决的是"这条路径上的内容该合成哪一版"，一件事一条提案。
                // 挂在 local 那一侧，因为它带着 file_id，提案才知道指向谁。
                if item.side == "local" && item.local_file_id.is_some() {
                    raise_divergence_proposal(conn, &job, item);
                }
                set_item_phase(conn, item, "verified", None);
                report.diverged += 1;
            }
            other => fail_item(
                conn,
                item,
                &format!("未知差分类型 {other}"),
                &mut report,
            ),
        }
    }

    // 不变量 16：本地删除不产生远程删除。这里只是**数出来说一声**，
    // 不删任何远程记录、不删任何远程文件。
    let remote_present: Vec<String> = remote_entries(conn, &job.root_id)?
        .into_iter()
        .map(|entry| entry.path)
        .collect();
    report.local_deletions_not_propagated = remote_present
        .iter()
        .filter(|path| !local_paths.contains(path))
        .count();

    set_operation_state(conn, &job.operation_id, "fs_moved")?;
    set_operation_state(conn, &job.operation_id, "db_committed")?;
    set_operation_state(conn, &job.operation_id, "verified")?;
    let final_state = if report.failed == 0 { "completed" } else { "needs_recovery" };
    set_operation_state(conn, &job.operation_id, final_state)?;
    report.state = final_state.to_string();
    report.note = "这一批没有删除任何远程文件，也没有 unlink 任何本地文件。\
                   本地删除不会传播到远程（不变量 16）；远程删除进隔离区，可恢复。"
        .to_string();
    conn.execute(
        "UPDATE dossier_sync_jobs SET finished_at = datetime('now','localtime') WHERE id = ?1",
        params![job_id],
    )?;
    write_audit(
        conn,
        "dossier_root",
        &job.root_id,
        "sync_executed",
        &serde_json::json!({
            "jobId": job_id,
            "operationId": job.operation_id,
            "transferredFiles": report.transferred_files,
            "transferredBytes": report.transferred_bytes,
            "recordedOnly": report.recorded_only,
            "twoLocationsKept": report.two_locations_kept,
            "diverged": report.diverged,
            "failed": report.failed,
            "localDeletionsNotPropagated": report.local_deletions_not_propagated,
            "nextState": final_state,
        }),
    );
    Ok(report)
}

fn fail_item(
    conn: &Connection,
    item: &DossierSyncItem,
    reason: &str,
    report: &mut DossierSyncRunReport,
) {
    set_item_phase(conn, item, "failed", Some(reason));
    report.failed += 1;
    report.failure_reasons.push(format!("{}：{reason}", item.path));
}

/// 本地根与远程根的绝对路径。
///
/// **配对是显式登记的**，不是"找个 kind='remote' 的根"：
/// `dossier_roots.sync_policy_json.remoteRootId` 由人填。若按 kind 猜，
/// 多镜像环境下会把甲案的文件推到乙案的镜像上——那是最难发现的一类错。
fn resolve_roots(conn: &Connection, root_id: &str) -> anyhow::Result<(PathBuf, PathBuf)> {
    let local: Option<(String, String)> = conn
        .query_row(
            "SELECT kind, uri FROM dossier_roots WHERE id = ?1",
            params![root_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (local_kind, local_uri) = local
        .ok_or_else(|| anyhow::anyhow!("本地根 {root_id} 不存在"))?;
    if !["registered", "managed"].contains(&local_kind.as_str()) {
        anyhow::bail!(
            "本地根 {root_id} 的 kind 是 {local_kind}；只有 registered / managed 能作为同步的本地一侧"
        );
    }
    let (_, remote_uri) = remote_root_row(conn, root_id)?;
    Ok((super::normalize_root_uri(&local_uri)?, remote_uri))
}

/// 读配对远程根的 `(id, 规范化绝对路径)`。
pub fn remote_root_row(conn: &Connection, root_id: &str) -> anyhow::Result<(String, PathBuf)> {
    let (policy_json, own_uri): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT sync_policy_json, uri FROM dossier_roots WHERE id = ?1",
            params![root_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("本地根 {root_id} 不存在"))?;
    let policy: serde_json::Value = policy_json
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or(serde_json::json!({}));
    let remote_id = policy
        .get("remoteRootId")
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "本地根 {root_id} 没有登记远程根（sync_policy_json.remoteRootId）。\
                 同步需要人显式指定镜像到哪，不按 kind 猜——多镜像环境下猜错最难发现"
            )
        })?;
    let (kind, uri): (String, String) = conn
        .query_row(
            "SELECT kind, uri FROM dossier_roots WHERE id = ?1",
            params![remote_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("登记的远程根 {remote_id} 不存在"))?;
    if kind != "remote" {
        anyhow::bail!("登记的远程根 {remote_id} 的 kind 是 {kind}，不是 remote");
    }
    if Some(uri.as_str()) == own_uri.as_deref() {
        anyhow::bail!("远程根 {remote_id} 的 uri 与本地根相同：自己不能是自己的镜像");
    }
    Ok((remote_id, super::normalize_root_uri(&uri)?))
}

/// 给一个本地根登记远程根（写 `sync_policy_json.remoteRootId`）。
///
/// 已有的 `autoSync` 段落原样保留——暂停/恢复写的是同一列，不能互相擦掉。
pub fn pair_remote_root(conn: &Connection, root_id: &str, remote_root_id: &str) -> anyhow::Result<()> {
    let remote_root_id = remote_root_id.trim();
    if remote_root_id.is_empty() {
        anyhow::bail!("远程根 id 不能为空");
    }
    let (kind, uri): (String, String) = conn
        .query_row(
            "SELECT kind, uri FROM dossier_roots WHERE id = ?1",
            params![remote_root_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("远程根 {remote_root_id} 不存在"))?;
    if kind != "remote" {
        anyhow::bail!("{remote_root_id} 的 kind 是 {kind}，不是 remote");
    }
    let (existing, own_uri): (Option<String>, String) = conn
        .query_row(
            "SELECT sync_policy_json, uri FROM dossier_roots WHERE id = ?1",
            params![root_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("本地根 {root_id} 不存在"))?;
    if uri == own_uri {
        anyhow::bail!("远程根 {remote_root_id} 的 uri 与本地根相同：自己不能是自己的镜像");
    }
    let mut policy: serde_json::Value = existing
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or(serde_json::json!({}));
    policy["remoteRootId"] = serde_json::json!(remote_root_id);
    conn.execute(
        "UPDATE dossier_roots SET sync_policy_json = ?2, updated_at = datetime('now','localtime')
         WHERE id = ?1",
        params![root_id, policy.to_string()],
    )?;
    write_audit(
        conn,
        "dossier_root",
        root_id,
        "sync_remote_paired",
        &serde_json::json!({ "remoteRootId": remote_root_id }),
    );
    Ok(())
}

/// 推送成功后立刻更新远程状态，否则下一次差分会把同一个文件再判成"仅本地有"。
fn upsert_pushed_remote_state(
    conn: &Connection,
    root_id: &str,
    path: &str,
    item: &DossierSyncItem,
) {
    let _ = conn.execute(
        "INSERT INTO dossier_remote_state
           (root_id, path, blob_sha256, size, observed_at, state, miss_count)
         VALUES (?1, ?2, ?3, ?4, datetime('now','localtime'), 'present', 0)
         ON CONFLICT(root_id, path) DO UPDATE SET
           blob_sha256 = excluded.blob_sha256,
           size = excluded.size,
           observed_at = excluded.observed_at,
           state = 'present',
           missing_since = NULL,
           miss_count = 0",
        params![root_id, path, item.blob_sha256, item.size],
    );
}

/// 同路径不同哈希 → 一条待裁决提案。**不建 revision**：版本号由人给。
fn raise_divergence_proposal(conn: &Connection, job: &DossierSyncJob, item: &DossierSyncItem) {
    let payload = serde_json::json!({
        "rootId": job.root_id,
        "path": item.path,
        "localFileId": item.local_file_id,
        "localBlobSha256": item.blob_sha256,
        "remoteBlobSha256": item.other_blob_sha256,
        "remoteSize": item.size,
        "detectedAt": db::now_local(),
        "note": "两侧同路径不同内容。系统不判断哪一侧是对的，也不自动合并；\
                 请人裁决后给版本号再 check in。",
    });
    let _ = conn.execute(
        "INSERT INTO dossier_proposals
           (id, kind, target_id, payload_json, evidence_json, status, created_at)
         VALUES (?1, 'remote_diverged', ?2, ?3, ?4, 'pending', datetime('now','localtime'))",
        params![
            db::new_id(),
            item.local_file_id,
            payload.to_string(),
            item.evidence_json,
        ],
    );
}

// ── 隔离区（M3.3） ───────────────────────────────────────────────────────────

/// 列出隔离区记录（= 判定为远程删除、但记录还留着的）。
pub fn quarantine_list(conn: &Connection, root_id: &str) -> anyhow::Result<Vec<QuarantinedRemote>> {
    let mut statement = conn.prepare(
        "SELECT root_id, path, blob_sha256, size, missing_since, miss_count,
                quarantined_at, quarantine_reason
         FROM dossier_remote_state
         WHERE root_id = ?1 AND state = 'quarantined'
         ORDER BY quarantined_at DESC, path",
    )?;
    let rows = statement
        .query_map(params![root_id], |row| {
            let blob: Option<String> = row.get(2)?;
            Ok(QuarantinedRemote {
                root_id: row.get(0)?,
                path: row.get(1)?,
                // 有 blob 映射就能凭它把内容找回来（重推或显式 pull）。
                recoverable: blob.as_ref().map(|value| !value.is_empty()).unwrap_or(false),
                blob_sha256: blob,
                size: row.get(3)?,
                missing_since: row.get(4)?,
                miss_count: row.get(5)?,
                quarantined_at: row.get(6)?,
                quarantine_reason: row.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 从隔离区恢复一条记录。**必须写 `restored_at`** —— v59 的触发器盯着这件事：
/// "这个文件回来了"不能没有任何痕迹。
pub fn restore_from_quarantine(
    conn: &Connection,
    root_id: &str,
    path: &str,
    actor: &str,
) -> anyhow::Result<QuarantinedRemote> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("恢复隔离区记录必须记录操作者");
    }
    let path = super::relative_key(path);
    let now = db::now_local();
    let changed = conn.execute(
        "UPDATE dossier_remote_state
         SET state = 'present', restored_at = ?3, miss_count = 0, missing_since = NULL
         WHERE root_id = ?1 AND path = ?2 AND state = 'quarantined'",
        params![root_id, path, now],
    )?;
    if changed == 0 {
        anyhow::bail!("{path} 不在隔离区（可能已恢复或从未进过）");
    }
    write_audit(
        conn,
        "dossier_root",
        root_id,
        "sync_quarantine_restored",
        &serde_json::json!({ "path": path, "restoredAt": now }),
    );
    // 返回恢复后的那一行，**不是**从隔离区列表里找——它刚被恢复，已经不在里面了。
    let (blob, size): (Option<String>, Option<i64>) = conn.query_row(
        "SELECT blob_sha256, size FROM dossier_remote_state WHERE root_id = ?1 AND path = ?2",
        params![root_id, path],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(QuarantinedRemote {
        root_id: root_id.to_string(),
        path,
        blob_sha256: blob,
        size,
        missing_since: None,
        miss_count: 0,
        quarantined_at: None,
        quarantine_reason: None,
        recoverable: true,
    })
}

/// 回收隔离区记录：**更高权限的独立路径**。
///
/// 要求与 `retention::purge_archived_blob` 同级的边界：一条**审批过**的操作批次、
/// 执行者不能是批次提出人、没有生效 pin、根没挂 `append_only`。
/// 这里回收的是**记录**（我们不再跟踪这条远程路径）；远程根上的物理字节
/// 不由 casy 拥有，所以物理侧只受根的保护策略约束。
pub fn reclaim_quarantined(
    conn: &Connection,
    root_id: &str,
    paths: &[String],
    actor: &str,
    operation_id: &str,
) -> anyhow::Result<usize> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("回收隔离区记录必须记录操作者");
    }
    if paths.is_empty() {
        anyhow::bail!("没有要回收的记录");
    }
    let (state, proposed_by): (String, Option<String>) = conn
        .query_row(
            "SELECT state, actor FROM dossier_operations WHERE id = ?1",
            params![operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("操作批次 {operation_id} 不存在"))?;
    if state != "planned" {
        anyhow::bail!("批次 {operation_id} 的状态是 {state}；回收要一条审批过（planned）的批次");
    }
    if proposed_by.as_deref() == Some(actor) {
        anyhow::bail!("执行者不能是批次提出人（{actor}）：回收隔离区记录是更高权限的操作");
    }
    // 两侧都要查：本地根 protected 不行，远程根 append_only 也不行。
    // 丢掉的是"我们还在跟踪这条远程路径"这件事，任一侧说不行就该停。
    super::retention::assert_physically_reclaimable(conn, root_id)?;
    let (remote_root_id, _) = remote_root_row(conn, root_id)?;
    super::retention::assert_physically_reclaimable(conn, &remote_root_id)?;
    for path in paths {
        if super::retention::is_pinned(conn, "file", path)? {
            anyhow::bail!("{path} 被 pin：任何清理策略都不得触碰");
        }
    }

    let mut reclaimed = 0usize;
    for path in paths {
        let normalized = super::relative_key(path);
        let changed = conn.execute(
            "DELETE FROM dossier_remote_state
             WHERE root_id = ?1 AND path = ?2 AND state = 'quarantined'",
            params![root_id, normalized],
        )?;
        reclaimed += changed;
    }
    write_audit(
        conn,
        "dossier_root",
        root_id,
        "sync_quarantine_reclaimed",
        &serde_json::json!({
            "paths": paths,
            "reclaimed": reclaimed,
            "operationId": operation_id,
        }),
    );
    Ok(reclaimed)
}

// ── 其他同步软件的产物 ───────────────────────────────────────────────────────

/// 在一批路径里找其他同步软件的产物。
pub fn detect_foreign_sync_artifacts(paths: &[String]) -> Vec<ForeignSyncArtifact> {
    let mut out = Vec::new();
    for path in paths {
        let name = Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        for (marker, meaning) in FOREIGN_SYNC_MARKERS {
            if name.starts_with(marker) || name.ends_with(marker) || name == *marker {
                out.push(ForeignSyncArtifact {
                    path: path.clone(),
                    marker: marker.to_string(),
                    meaning: meaning.to_string(),
                });
                break;
            }
        }
    }
    out
}

/// 读一个根的自动同步开关。
pub fn auto_sync_state(conn: &Connection, root_id: &str) -> anyhow::Result<AutoSyncState> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT sync_policy_json FROM dossier_roots WHERE id = ?1",
            params![root_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let parsed: serde_json::Value = raw
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or(serde_json::json!({}));
    let auto = parsed.get("autoSync").cloned().unwrap_or(serde_json::json!({}));
    Ok(AutoSyncState {
        root_id: root_id.to_string(),
        paused: auto.get("paused").and_then(|value| value.as_bool()).unwrap_or(false),
        reason: auto.get("reason").and_then(|value| value.as_str()).map(str::to_string),
        paused_at: auto.get("pausedAt").and_then(|value| value.as_str()).map(str::to_string),
        paused_by: auto.get("pausedBy").and_then(|value| value.as_str()).map(str::to_string),
        artifacts: Vec::new(),
    })
}

/// 暂停一个根的**自动**同步。**显式的人发起的同步不受影响。**
pub fn pause_auto_sync(conn: &Connection, root_id: &str, reason: &str) -> anyhow::Result<AutoSyncState> {
    let reason = reason.trim();
    if reason.is_empty() {
        anyhow::bail!("暂停自动同步必须写理由");
    }
    let existing: Option<String> = conn
        .query_row(
            "SELECT sync_policy_json FROM dossier_roots WHERE id = ?1",
            params![root_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let mut policy: serde_json::Value = existing
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or(serde_json::json!({}));
    policy["autoSync"] = serde_json::json!({
        "paused": true,
        "reason": reason,
        "pausedAt": db::now_local(),
    });
    conn.execute(
        "UPDATE dossier_roots SET sync_policy_json = ?2, updated_at = datetime('now','localtime')
         WHERE id = ?1",
        params![root_id, policy.to_string()],
    )?;
    write_audit(
        conn,
        "dossier_root",
        root_id,
        "sync_auto_paused",
        &serde_json::json!({ "reason": reason }),
    );
    auto_sync_state(conn, root_id)
}

/// 恢复自动同步。也要理由——"为什么不暂停了"一样是要回答的问题。
pub fn resume_auto_sync(conn: &Connection, root_id: &str, reason: &str) -> anyhow::Result<AutoSyncState> {
    let reason = reason.trim();
    if reason.is_empty() {
        anyhow::bail!("恢复自动同步必须写理由");
    }
    let existing: Option<String> = conn
        .query_row(
            "SELECT sync_policy_json FROM dossier_roots WHERE id = ?1",
            params![root_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let mut policy: serde_json::Value = existing
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or(serde_json::json!({}));
    policy["autoSync"] = serde_json::json!({
        "paused": false,
        "reason": reason,
        "resumedAt": db::now_local(),
    });
    conn.execute(
        "UPDATE dossier_roots SET sync_policy_json = ?2, updated_at = datetime('now','localtime')
         WHERE id = ?1",
        params![root_id, policy.to_string()],
    )?;
    write_audit(
        conn,
        "dossier_root",
        root_id,
        "sync_auto_resumed",
        &serde_json::json!({ "reason": reason }),
    );
    auto_sync_state(conn, root_id)
}

fn assert_auto_sync_not_paused(conn: &Connection, root_id: &str) -> anyhow::Result<()> {
    let state = auto_sync_state(conn, root_id)?;
    if state.paused {
        anyhow::bail!(
            "根 {root_id} 的自动同步已暂停（{}）。这是自动同步被暂停；\
             若确需此刻同步，请先明确恢复并说明原因",
            state.reason.unwrap_or_else(|| "未记理由".to_string())
        );
    }
    Ok(())
}

// ── 崩溃恢复 ─────────────────────────────────────────────────────────────────

/// 找出被 `kill -9` 打断的批次并尝试收拾。
///
/// 判定：`finished_at` 为空，且 operation 不在终态。此时磁盘上可能留着
/// 半写的 `.casy-sync-*.tmp`（rename 没执行），所以恢复做三件事：
/// 1. 重新核验已 `moved` 的项——远程文件真在吗？哈希对吗？不对就退回 `planned`。
/// 2. 只清**我们自己前缀**的孤儿临时文件。别人的冲突件一概不碰。
/// 3. 把批次留在可重跑状态：`run_sync` 只处理 `planned` 的项，重跑即续传。
pub fn recover_sync(conn: &Connection, root_id: &str) -> anyhow::Result<SyncRecoveryReport> {
    let mut statement = conn.prepare(
        "SELECT j.id, j.root_id, j.operation_id, j.direction, j.actor, j.reason,
                o.state, j.created_at, j.finished_at
         FROM dossier_sync_jobs j
         JOIN dossier_operations o ON o.id = j.operation_id
         WHERE j.root_id = ?1 AND j.finished_at IS NULL
           AND o.state NOT IN ('completed','failed')
         ORDER BY j.created_at",
    )?;
    let jobs = statement
        .query_map(params![root_id], |row| {
            Ok(DossierSyncJob {
                id: row.get(0)?,
                root_id: row.get(1)?,
                operation_id: row.get(2)?,
                direction: row.get(3)?,
                actor: row.get(4)?,
                reason: row.get(5)?,
                state: row.get(6)?,
                created_at: row.get(7)?,
                finished_at: row.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut report = SyncRecoveryReport {
        root_id: root_id.to_string(),
        resumable: true,
        note: "run_sync 只处理 phase='planned' 的项，所以重跑同一个批次就是续传。".to_string(),
        ..Default::default()
    };
    if jobs.is_empty() {
        return Ok(report);
    }

    let (local_root, remote_root) = resolve_roots(conn, root_id)?;
    for job in &jobs {
        report.interrupted_jobs.push(job.clone());
        for item in load_items(conn, &job.id)? {
            if item.phase != "moved" {
                continue;
            }
            let relative = super::relative_key(&item.path);
            let Ok(remote_abs) = super::resolve_in_root(&remote_root, &relative) else {
                set_item_phase(conn, &item, "planned", Some("恢复：远程路径解析失败，重跑时重传"));
                report.requeued += 1;
                continue;
            };
            match super::export::sha256_of_file(&remote_abs) {
                Ok((sha, _)) if Some(sha.as_str()) == item.blob_sha256.as_deref() => {
                    set_item_phase(conn, &item, "verified", None);
                    report.reverified += 1;
                }
                Ok((sha, _)) => {
                    set_item_phase(
                        conn,
                        &item,
                        "planned",
                        Some(&format!("恢复：远程内容哈希 {sha} 与计划不符，重跑时重传")),
                    );
                    report.requeued += 1;
                }
                Err(_) => {
                    // 文件不在 = rename 从未发生。tmp 可能还在，交给下一步清。
                    set_item_phase(conn, &item, "planned", Some("恢复：远程文件不在，重跑时重传"));
                    report.requeued += 1;
                }
            }
        }
        // 只清我们自己前缀的临时文件。
        for temp in list_sync_temps(&remote_root)? {
            report.orphan_temps.push(temp.display().to_string());
            if fs::remove_file(&temp).is_ok() {
                report.orphan_temps_removed += 1;
            }
        }
        set_operation_state(conn, &job.operation_id, "planned")?;
    }
    let _ = local_root;
    Ok(report)
}

fn list_sync_temps(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    collect_temps(root, &mut out);
    Ok(out)
}

fn collect_temps(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_temps(&path, out);
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(SYNC_TEMP_PREFIX) && name.ends_with(".tmp") {
            out.push(path);
        }
    }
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

    /// 建一对根：本地 `local`（registered）+ 远程 `remote`（remote），并登记配对。
    fn seed_pair(conn: &Connection, local_dir: &Path, remote_dir: &Path) -> (String, String) {
        for (id, uri, kind) in [
            ("rt-local", local_dir.to_string_lossy().to_string(), "registered"),
            ("rt-remote", remote_dir.to_string_lossy().to_string(), "remote"),
        ] {
            conn.execute(
                "INSERT INTO dossier_roots (id, uri, kind, protection_policy)
                 VALUES (?1, ?2, ?3, 'managed')",
                params![id, uri, kind],
            )
            .unwrap();
        }
        pair_remote_root(conn, "rt-local", "rt-remote").unwrap();
        ("rt-local".to_string(), "rt-remote".to_string())
    }

    /// 造一个真实文件，返回它的 sha256。
    fn write_file(dir: &Path, relative: &str, bytes: &[u8]) -> String {
        let path = dir.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        super::super::export::sha256_of_file(&path).unwrap().0
    }

    /// 在 `case_files` 里登记一个本地文件。
    fn seed_local_file(conn: &Connection, id: &str, relative: &str, sha: &str, size: i64) {
        // `case_files.blob_sha256` 有外键指向 `dossier_blobs`，先立内容身份行。
        conn.execute(
            "INSERT OR IGNORE INTO dossier_blobs (sha256, size) VALUES (?1, ?2)",
            params![sha, size],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files
               (id, case_id, file_name, file_path, category, root_id, relative_path,
                blob_sha256, scan_size, deleted_at)
             VALUES (?1, NULL, ?2, ?3, 'evidence', 'rt-local', ?2, ?4, ?5, NULL)",
            params![
                id,
                relative,
                format!("/local/{relative}"),
                sha,
                size
            ],
        )
        .unwrap();
    }

    fn local_file_ids(conn: &Connection) -> Vec<String> {
        let mut statement = conn
            .prepare("SELECT id FROM case_files WHERE root_id = 'rt-local' AND deleted_at IS NULL")
            .unwrap();
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        rows
    }

    fn remote_state_count(conn: &Connection, state: &str) -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM dossier_remote_state WHERE root_id = 'rt-local' AND state = ?1",
            params![state],
            |row| row.get(0),
        )
        .unwrap()
    }

    /// 一个本地目录 + 一个远程目录的沙盒。
    fn sandbox(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("casy-sync-test-{name}-{}", db::new_id()));
        let local = base.join("local");
        let remote = base.join("remote");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&remote).unwrap();
        (local, remote)
    }

    // ── 自检 2：本地新增 → 同步后远程出现 ────────────────────────────────────

    #[test]
    fn a_new_local_file_appears_on_the_remote_side_after_sync() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("push");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "甲案/权利要求书.docx", b"claim text");
        seed_local_file(&conn, "f1", "甲案/权利要求书.docx", &sha, 10);

        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        assert_eq!(plan.push_count, 1, "仅本地有的一律 push_only_local");
        assert_eq!(plan.item_count, 1);

        let report = run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert_eq!(report.transferred_files, 1);
        assert_eq!(report.transferred_bytes, 10, "字节数要真数，不能估");
        assert_eq!(report.state, "completed");
        assert!(remote_dir.join("甲案/权利要求书.docx").exists(), "远程必须真出现");

        // 传完要立刻把远程状态记成 present，否则下一次差分又会判成"仅本地有"。
        assert_eq!(remote_state_count(&conn, "present"), 1);
        let again = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        assert_eq!(again.push_count, 0, "第二次差分应该没有待推送项");
        assert_eq!(again.in_sync_count, 1);
    }

    #[test]
    fn the_transport_streams_and_refuses_to_overwrite_an_existing_remote_file() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("no-overwrite");
        seed_pair(&conn, &local_dir, &remote_dir);
        // 远程先有人家的一份同名文件。
        fs::write(remote_dir.join("a.pdf"), b"remote original").unwrap();
        let sha = write_file(&local_dir, "a.pdf", b"local content");
        seed_local_file(&conn, "f1", "a.pdf", &sha, 13);

        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        let report = run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert_eq!(report.failed, 1, "不覆盖：这一项必须失败");
        assert_eq!(report.state, "needs_recovery");
        // 铁律 4：绝不自动追加 -1。远程那份必须原样还在。
        assert_eq!(
            fs::read(remote_dir.join("a.pdf")).unwrap(),
            b"remote original",
            "远程已有文件一个字节都不能被改"
        );
        assert!(
            !remote_dir.join("a-1.pdf").exists(),
            "不许自动改名成 a-1"
        );
        // 失败的传输不许在远程留下我们自己的临时文件。
        let leftovers: Vec<String> = fs::read_dir(&remote_dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(leftovers, vec!["a.pdf".to_string()]);
    }

    #[test]
    fn a_push_that_dies_midway_leaves_no_partial_file_and_no_temp_file() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("streaming");
        seed_pair(&conn, &local_dir, &remote_dir);
        // 目标路径是一个已存在的**目录**，rename 会失败——模拟"写到一半出事"。
        fs::create_dir_all(remote_dir.join("甲案")).unwrap();
        fs::create_dir_all(remote_dir.join("甲案/x.pdf")).unwrap();
        let sha = write_file(&local_dir, "甲案/x.pdf", b"payload");
        seed_local_file(&conn, "f1", "甲案/x.pdf", &sha, 7);
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        let report = run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert_eq!(report.failed, 1);
        let temps: Vec<String> = fs::read_dir(remote_dir.join("甲案"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            !temps.iter().any(|name| name.starts_with(SYNC_TEMP_PREFIX)),
            "失败的传输必须删掉自己的 tmp，不在远程留垃圾：{temps:?}"
        );
    }

    // ── 自检 3：远程手改 → 两个 revision，不是覆盖 ──────────────────────────

    #[test]
    fn a_remote_edit_diverges_into_two_attributions_and_a_proposal_never_an_overwrite() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("diverge");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "a.pdf", b"local version");
        seed_local_file(&conn, "f1", "a.pdf", &sha, 13);
        // 远程是另一份内容：人在 casy 之外改的。要先观测到，差分才看得见它。
        write_file(&remote_dir, "a.pdf", b"remote version");
        refresh_remote_state(&conn, "rt-local", &remote_dir, &ObserveOptions::default()).unwrap();

        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        assert_eq!(plan.same_path_two_blobs_count, 2, "同路径不同哈希要两侧各一条");
        assert_eq!(plan.push_count, 0, "绝不能因为「本地也有一份」就去覆盖远程");

        let local_item = plan.items.iter().find(|item| item.side == "local").unwrap();
        let remote_item = plan.items.iter().find(|item| item.side == "remote").unwrap();
        // 本地那一侧：casy 介入，有 actor。
        assert_eq!(local_item.attribution, "casy");
        assert_eq!(local_item.actor.as_deref(), Some("张三"));
        // 远程那一侧：actor 一律 NULL，绝不虚构修改者。
        assert_eq!(remote_item.attribution, "remote_unknown");
        assert_eq!(remote_item.actor, None, "远程手改不许记 actor");
        assert_eq!(remote_item.other_blob_sha256.as_deref(), Some(sha.as_str()));
        let recorded_remote: Option<String> = conn            .query_row(
                "SELECT blob_sha256 FROM dossier_remote_state
                 WHERE root_id = 'rt-local' AND path = 'a.pdf'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            remote_item.blob_sha256.as_deref(),
            recorded_remote.as_deref(),
            "远程那一侧的内容身份必须来自真实观测，不是本地那份"
        );
        assert_ne!(
            remote_item.blob_sha256.as_deref(),
            Some(sha.as_str()),
            "远程那一侧不能顶着本地那份哈希"
        );

        let report = run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert_eq!(report.diverged, 2);
        assert_eq!(report.transferred_files, 0, "一个字节都不该传");
        // 两侧内容都必须原样还在。
        assert_eq!(fs::read(local_dir.join("a.pdf")).unwrap(), b"local version");
        assert_eq!(fs::read(remote_dir.join("a.pdf")).unwrap(), b"remote version");

        // 走提案，不自动建 revision：版本号由人给（M2.2 第 3 条）。
        let proposals: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_proposals WHERE kind = 'remote_diverged' AND status = 'pending'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(proposals, 1, "同路径不同内容要落一条待裁决提案");
        let revisions: i64 = conn
            .query_row("SELECT COUNT(*) FROM dossier_revisions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(revisions, 0, "系统不给版本号，所以不自动建 revision");
    }

    // ── 自检 4：两侧同哈希不同路径 → 两条位置记录 ───────────────────────────

    #[test]
    fn the_same_blob_at_two_paths_keeps_both_locations_and_deletes_neither() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("two-paths");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "甲案/a.pdf", b"identical bytes");
        seed_local_file(&conn, "f1", "甲案/a.pdf", &sha, 15);
        // 远程同一个内容在另一条路径上。先观测到，差分才看得见它。
        write_file(&remote_dir, "乙案/copy-of-a.pdf", b"identical bytes");
        refresh_remote_state(&conn, "rt-local", &remote_dir, &ObserveOptions::default()).unwrap();

        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        assert_eq!(plan.push_count, 0, "内容已经在远程了，不要再传一份");
        // 两侧各一条：本地那条说"我这个内容远程也有"，远程那条说"我这个内容本地也有"。
        assert_eq!(plan.same_blob_two_paths_count, 2);
        let local_item = plan.items.iter().find(|item| item.side == "local").unwrap();
        let remote_item = plan.items.iter().find(|item| item.side == "remote").unwrap();
        assert_eq!(local_item.other_path.as_deref(), Some("乙案/copy-of-a.pdf"));
        assert_eq!(remote_item.other_path.as_deref(), Some("甲案/a.pdf"));
        assert_eq!(local_item.attribution, "casy");
        assert_eq!(remote_item.attribution, "remote_unknown");
        assert_eq!(remote_item.actor, None);

        let report = run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert_eq!(report.two_locations_kept, 2);
        assert_eq!(report.transferred_files, 0);
        // 一侧都不删：本地那份和远程那份都要在。
        assert!(local_dir.join("甲案/a.pdf").exists());
        assert!(remote_dir.join("乙案/copy-of-a.pdf").exists());
        assert_eq!(local_file_ids(&conn), vec!["f1".to_string()]);
        assert_eq!(remote_state_count(&conn, "present"), 1);
    }

    // ── 自检 5：本地删除不传播 ──────────────────────────────────────────────

    #[test]
    fn deleting_a_hundred_local_files_removes_nothing_on_the_remote_side() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("no-propagate");
        seed_pair(&conn, &local_dir, &remote_dir);
        for index in 0..100 {
            let relative = format!("甲案/f{index:03}.pdf");
            let sha = write_file(&local_dir, &relative, format!("content {index}").as_bytes());
            seed_local_file(&conn, &format!("f{index:03}"), &relative, &sha, 10);
        }
        // 先同步一次，让远程真的有一百份。
        let first = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        let report = run_sync(&conn, &first.job_id, "张三").unwrap();
        assert_eq!(report.transferred_files, 100);
        let before = fs::read_dir(&remote_dir).unwrap().count();

        // 本地删一百个（只标 deleted_at——文件系统的删除是另一条路径，这里测传播）。
        conn.execute(
            "UPDATE case_files SET deleted_at = datetime('now','localtime')
             WHERE root_id = 'rt-local'",
            [],
        )
        .unwrap();
        let second = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        assert_eq!(second.push_count, 0, "本地删除不该产生任何待推送项");
        assert_eq!(
            second.pull_candidate_count, 0,
            "本地有意删掉的不该被列成待拉取——那是请人把刚删的再下一遍"
        );
        assert_eq!(
            second.local_deleted_remote_present_count, 100,
            "但这一百条要报出来：远程还在，只是不再当成待拉取"
        );
        assert_eq!(second.item_count, 0);

        let after = run_sync(&conn, &second.job_id, "张三").unwrap();
        let after_count = fs::read_dir(&remote_dir).unwrap().count();
        assert_eq!(after_count, before, "远程一个都不能少");
        // 这句话要能被看到：报告里明说"我们故意没做什么"。
        assert!(after.local_deletions_not_propagated >= 100);
        assert!(after.note.contains("没有删除任何远程文件"));
        assert_eq!(remote_state_count(&conn, "present"), 100);
    }

    // ── 自检 6：远程删除 → 隔离区，可恢复；回收需单独权限 ──────────────────

    #[test]
    fn a_remote_deletion_goes_to_quarantine_and_can_be_restored() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("quarantine");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "甲案/a.pdf", b"payload");
        seed_local_file(&conn, "f1", "甲案/a.pdf", &sha, 7);
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        run_sync(&conn, &plan.job_id, "张三").unwrap();

        // 人在 casy 之外删掉远程那份。
        fs::remove_file(remote_dir.join("甲案/a.pdf")).unwrap();

        // 第一次观测：只记 missing，不进隔离区（不变量 9）。
        let options = ObserveOptions::default();
        let first = refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert_eq!(first.missing, 1);
        assert_eq!(first.quarantined, 0, "缺一次不等于删除");
        assert_eq!(remote_state_count(&conn, "missing"), 1);
        assert_eq!(remote_state_count(&conn, "quarantined"), 0);

        // 第二次观测：跨过门槛，进隔离区。
        let second = refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert_eq!(second.quarantined, 1);
        let list = quarantine_list(&conn, "rt-local").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].path, "甲案/a.pdf");
        assert!(list[0].recoverable, "blob 映射还在，内容就还找得回来");
        assert!(list[0].quarantine_reason.as_deref().unwrap().contains("隔离区"));

        // 恢复：必须记 restored_at，数据库层的触发器盯着这件事。
        let restored = restore_from_quarantine(&conn, "rt-local", "甲案/a.pdf", "张三").unwrap();
        assert_eq!(restored.path, "甲案/a.pdf");
        assert_eq!(remote_state_count(&conn, "present"), 1);
        assert_eq!(quarantine_list(&conn, "rt-local").unwrap().len(), 0);

        // 空 actor 一律拒绝：恢复也要知道是谁。
        // 先再送它进隔离区。
        refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert!(restore_from_quarantine(&conn, "rt-local", "甲案/a.pdf", "  ").is_err());
    }

    #[test]
    fn reclaiming_quarantine_needs_an_approved_batch_and_a_different_executor() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("reclaim");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "a.pdf", b"payload");
        seed_local_file(&conn, "f1", "a.pdf", &sha, 7);
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        run_sync(&conn, &plan.job_id, "张三").unwrap();
        fs::remove_file(remote_dir.join("a.pdf")).unwrap();
        let options = ObserveOptions::default();
        refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert_eq!(quarantine_list(&conn, "rt-local").unwrap().len(), 1);

        // 一条草拟状态的批次不够。
        conn.execute(
            "INSERT INTO dossier_operations (id, actor, state) VALUES ('op-draft', '李四', 'draft')",
            [],
        )
        .unwrap();
        let paths = vec!["a.pdf".to_string()];
        assert!(reclaim_quarantined(&conn, "rt-local", &paths, "王五", "op-draft").is_err());

        // 审批过、执行者不是提出人 → 可以。
        conn.execute(
            "INSERT INTO dossier_operations (id, actor, state) VALUES ('op-ok', '李四', 'planned')",
            [],
        )
        .unwrap();
        let reclaimed = reclaim_quarantined(&conn, "rt-local", &paths, "王五", "op-ok").unwrap();
        assert_eq!(reclaimed, 1);
        assert!(quarantine_list(&conn, "rt-local").unwrap().is_empty());

        // 提出人自己执行 → 拒绝（更高权限路径不是自己批自己）。
        refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert!(reclaim_quarantined(&conn, "rt-local", &paths, "李四", "op-ok").is_err());
    }

    // ── 自检 7：kill -9 之后能续跑 ─────────────────────────────────────────

    #[test]
    fn a_job_interrupted_by_kill_9_is_recoverable_and_resumable() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("recover");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "a.pdf", b"payload");
        seed_local_file(&conn, "f1", "a.pdf", &sha, 7);
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();

        // 模拟"传输完成、rename 完成、还没写 finished_at"就被 kill -9。
        transfer_local_to_remote(&local_dir.join("a.pdf"), &remote_dir.join("a.pdf")).unwrap();
        conn.execute(
            "UPDATE dossier_sync_items SET phase = 'moved' WHERE job_id = ?1",
            params![plan.job_id],
        )
        .unwrap();
        // 留下一个我们自己的孤儿临时文件。
        fs::write(remote_dir.join(format!("{SYNC_TEMP_PREFIX}orphan.tmp")), b"half").unwrap();

        let recovery = recover_sync(&conn, "rt-local").unwrap();
        assert_eq!(recovery.interrupted_jobs.len(), 1);
        assert_eq!(recovery.reverified, 1, "远程内容真在且哈希对：核验通过");
        assert_eq!(recovery.requeued, 0);
        assert_eq!(recovery.orphan_temps.len(), 1);
        assert_eq!(recovery.orphan_temps_removed, 1, "只清我们自己前缀的临时文件");
        assert!(!remote_dir.join(format!("{SYNC_TEMP_PREFIX}orphan.tmp")).exists());
        assert!(recovery.resumable);

        // 重跑同一个批次：verified 的项不重做。
        let report = run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert_eq!(report.transferred_files, 0, "已经传过的不能再传");
        assert_eq!(report.state, "completed");
    }

    #[test]
    fn recovery_requeues_an_item_whose_remote_bytes_do_not_match_the_plan() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("recover-mismatch");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "a.pdf", b"payload");
        seed_local_file(&conn, "f1", "a.pdf", &sha, 7);
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        // rename 之后有人换了内容。
        write_file(&remote_dir, "a.pdf", b"someone else wrote here");
        conn.execute(
            "UPDATE dossier_sync_items SET phase = 'moved' WHERE job_id = ?1",
            params![plan.job_id],
        )
        .unwrap();

        let recovery = recover_sync(&conn, "rt-local").unwrap();
        assert_eq!(recovery.requeued, 1, "哈希不符 → 退回 planned，重跑时重传");
        assert_eq!(recovery.reverified, 0);
    }

    // ── 自检 8：其他同步软件的产物 ─────────────────────────────────────────

    #[test]
    fn a_foreign_sync_artifact_pauses_auto_sync_without_touching_the_file() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("foreign");
        seed_pair(&conn, &local_dir, &remote_dir);
        write_file(&remote_dir, "甲案/.sync-conflict-a.pdf-20261114", b"someone else's file");
        write_file(&remote_dir, "甲案/a.pdf", b"normal");

        let options = ObserveOptions::default();
        refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        let paths: Vec<String> = remote_entries(&conn, "rt-local")
            .unwrap()
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        let artifacts = detect_foreign_sync_artifacts(&paths);
        assert_eq!(artifacts.len(), 1, "只认出确定无疑的标记");
        assert_eq!(artifacts[0].marker, ".sync-conflict-");

        // 暂停自动同步：显式的人发起的同步不受影响，文件一个都不碰。
        let state = pause_auto_sync(&conn, "rt-local", "检出 Resilio 冲突副本，先暂停自动同步").unwrap();
        assert!(state.paused);
        assert!(state.reason.unwrap().contains("Resilio"));
        // 冲突件还在，没被清理、没被改名。
        assert!(remote_dir.join("甲案/.sync-conflict-a.pdf-20261114").exists());
        // 没有理由不许暂停——"无理由暂停"是不可审计的。
        assert!(pause_auto_sync(&conn, "rt-local", "  ").is_err());
        // 暂停的是"自动"：plan_sync 只挡自动那条路。
        // （M3.1 的显式同步由人发起，所以这里只断言 autoSync 段落本身。）
        let resumed = resume_auto_sync(&conn, "rt-local", "已与同步软件负责人确认").unwrap();
        assert!(!resumed.paused);
        // 远程根配对不能被暂停/恢复擦掉。
        assert!(remote_root_row(&conn, "rt-local").is_ok());
    }

    #[test]
    fn pairing_a_remote_root_is_explicit_and_refuses_to_pair_a_root_with_itself() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("pairing");
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind, protection_policy)
             VALUES ('rt-local', ?1, 'registered', 'managed')",
            params![local_dir.to_string_lossy().to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind, protection_policy)
             VALUES ('rt-remote', ?1, 'remote', 'managed')",
            params![remote_dir.to_string_lossy().to_string()],
        )
        .unwrap();
        // 没配对就同步：plan_sync 是纯差分，能出计划；但执行必须明说
        // "没有登记远程根"，而不是随便抓一个 kind='remote' 的根。
        assert!(remote_root_row(&conn, "rt-local").is_err());
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        let error = run_sync(&conn, &plan.job_id, "张三").unwrap_err().to_string();
        assert!(error.contains("没有登记远程根"), "实际报错：{error}");
        // 配一个不是 remote 的根：拒绝。
        assert!(pair_remote_root(&conn, "rt-local", "rt-local").is_err());
        pair_remote_root(&conn, "rt-local", "rt-remote").unwrap();
        let (remote_id, remote_path) = remote_root_row(&conn, "rt-local").unwrap();
        assert_eq!(remote_id, "rt-remote");
        assert_eq!(remote_path, remote_dir);
    }

    // ── 自检 9：根离线不是删除 ─────────────────────────────────────────────

    #[test]
    fn an_offline_root_changes_nothing_at_all() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("offline");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "a.pdf", b"payload");
        seed_local_file(&conn, "f1", "a.pdf", &sha, 7);
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert_eq!(remote_state_count(&conn, "present"), 1);

        // 根整个不见了（卸载、断网）。
        let gone = remote_dir.join("does-not-exist");
        let report = refresh_remote_state(&conn, "rt-local", &gone, &ObserveOptions::default()).unwrap();
        assert!(report.root_offline, "根不可达必须被报出来，不能静默当成「零个文件」");
        assert_eq!(report.observed, 0);
        // 一条记录都不动：这次什么都没学到，所以什么都不改。
        assert_eq!(remote_state_count(&conn, "present"), 1);
        assert_eq!(remote_state_count(&conn, "missing"), 0);
        assert_eq!(remote_state_count(&conn, "quarantined"), 0);
    }

    #[test]
    fn a_scoped_walk_does_not_judge_paths_outside_its_scope() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("scoped");
        seed_pair(&conn, &local_dir, &remote_dir);
        write_file(&remote_dir, "甲案/a.pdf", b"payload");
        write_file(&remote_dir, "乙案/b.pdf", b"payload");
        conn.execute(
            "INSERT INTO dossier_remote_state (root_id, path, blob_sha256, size, state)
             VALUES ('rt-local', '甲案/a.pdf', NULL, 7, 'present')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_remote_state (root_id, path, blob_sha256, size, state)
             VALUES ('rt-local', '乙案/b.pdf', NULL, 7, 'present')",
            [],
        )
        .unwrap();

        let options = ObserveOptions {
            sub_path: Some("甲案".to_string()),
            ..Default::default()
        };
        let report = refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert_eq!(report.observed, 1, "只走了甲案子树");
        assert_eq!(report.missing, 0, "范围外的乙案没看到 ≠ 乙案被删了");
        assert_eq!(report.quarantined, 0);
        assert_eq!(report.out_of_scope_untouched, 1, "范围外有记录一条都没动");
        assert_eq!(remote_state_count(&conn, "present"), 2);
    }

    // ── 刷新时机：增量 vs 全量 ─────────────────────────────────────────────

    #[test]
    fn a_refresh_reuses_the_recorded_hash_when_size_and_mtime_are_unchanged() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("incremental");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&remote_dir, "big.pdf", b"payload");
        let options = ObserveOptions::default();

        // 第一次：没记录，必须真算哈希。
        let first = refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert_eq!(first.newly_seen, 1);
        assert_eq!(first.rehashed, 1);
        assert_eq!(first.reused_hash, 0);

        // 第二次：size + mtime 都没变，一个字节都不读。
        let second = refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert_eq!(second.rehashed, 0, "stat 没变就不重读——SMB 上这是流量成本的大头");
        assert_eq!(second.reused_hash, 1);
        assert_eq!(second.newly_seen, 0);
        // 哈希不能被擦掉：这次没读字节，但内容身份还在。
        let recorded: Option<String> = conn
            .query_row(
                "SELECT blob_sha256 FROM dossier_remote_state WHERE root_id = 'rt-local' AND path = 'big.pdf'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recorded.as_deref(), Some(sha.as_str()));

        // 改了内容：stat 变了，这一条要重算。
        fs::write(remote_dir.join("big.pdf"), b"changed payload, different size").unwrap();
        let third = refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();
        assert_eq!(third.rehashed, 1);
        assert_eq!(third.reused_hash, 0);
    }

    #[test]
    fn mode_full_rehashes_everything_even_when_stat_is_unchanged() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("full");
        seed_pair(&conn, &local_dir, &remote_dir);
        write_file(&remote_dir, "a.pdf", b"payload");
        refresh_remote_state(&conn, "rt-local", &remote_dir, &ObserveOptions::default()).unwrap();
        let full = refresh_remote_state(
            &conn,
            "rt-local",
            &remote_dir,
            &ObserveOptions { force_rehash: true, ..Default::default() },
        )
        .unwrap();
        assert_eq!(full.rehashed, 1);
        assert_eq!(full.reused_hash, 0, "mode=full 是给「要核准」用的，代价明说");
    }

    // ── 差分本身是纯函数 ───────────────────────────────────────────────────

    #[test]
    fn diff_sides_classifies_all_four_ways_without_touching_the_database() {
        let local = vec![
            LocalEntry {
                file_id: "f1".into(),
                path: "only-local.pdf".into(),
                blob_sha256: Some("sha-l1".into()),
                size: Some(1),
            },
            LocalEntry {
                file_id: "f2".into(),
                path: "same-blob/local.pdf".into(),
                blob_sha256: Some("sha-same".into()),
                size: Some(2),
            },
            LocalEntry {
                file_id: "f3".into(),
                path: "diverge.pdf".into(),
                blob_sha256: Some("sha-local".into()),
                size: Some(3),
            },
            LocalEntry {
                file_id: "f4".into(),
                path: "in-sync.pdf".into(),
                blob_sha256: Some("sha-sync".into()),
                size: Some(4),
            },
        ];
        let remote = vec![
            RemoteEntry {
                path: "only-remote.pdf".into(),
                blob_sha256: Some("sha-r1".into()),
                size: Some(5),
            },
            RemoteEntry {
                path: "same-blob/remote.pdf".into(),
                blob_sha256: Some("sha-same".into()),
                size: Some(2),
            },
            RemoteEntry {
                path: "diverge.pdf".into(),
                blob_sha256: Some("sha-remote".into()),
                size: Some(6),
            },
            RemoteEntry {
                path: "in-sync.pdf".into(),
                blob_sha256: Some("sha-sync".into()),
                size: Some(4),
            },
        ];
        let (diffs, in_sync) = diff_sides(&local, &remote, &[]);
        assert_eq!(in_sync, 1, "同路径同哈希不出项，但要数出来");
        let kinds: Vec<&str> = diffs.iter().map(|diff| diff.kind).collect();
        assert_eq!(kinds.iter().filter(|kind| **kind == "push_only_local").count(), 1);
        assert_eq!(kinds.iter().filter(|kind| **kind == "pull_candidate").count(), 1);
        assert_eq!(kinds.iter().filter(|kind| **kind == "same_blob_two_paths").count(), 2);
        // 同哈希不同路径是**两侧各一条**：本地那条说"我这个内容远程也有"，
        // 远程那条说"我这个内容本地也有"。少任何一条，另一侧就成了"仅我有"。
        assert!(diffs
            .iter()
            .filter(|diff| diff.kind == "same_blob_two_paths")
            .all(|diff| diff.other_path.is_some()));
        assert_eq!(kinds.iter().filter(|kind| **kind == "same_path_two_blobs").count(), 2);
        // 远程侧一律 remote_unknown，一个 actor 都没有。
        for diff in diffs.iter().filter(|diff| diff.side == "remote") {
            assert_eq!(diff.attribution, "remote_unknown");
        }
    }

    #[test]
    fn a_pull_candidate_is_recorded_but_never_transferred_automatically() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("pull-candidate");
        seed_pair(&conn, &local_dir, &remote_dir);
        write_file(&remote_dir, "仅远程有.pdf", b"remote only");
        let options = ObserveOptions::default();
        refresh_remote_state(&conn, "rt-local", &remote_dir, &options).unwrap();

        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        assert_eq!(plan.pull_candidate_count, 1);
        let report = run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert_eq!(report.recorded_only, 1);
        assert_eq!(report.transferred_files, 0, "仅远程有：记录，不自动拉取");
        assert!(
            !local_dir.join("仅远程有.pdf").exists(),
            "没有显式 pull 就不许把远程内容落到本地"
        );
    }

    #[test]
    fn plan_sync_refuses_an_empty_actor_and_an_unknown_direction() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("guards");
        seed_pair(&conn, &local_dir, &remote_dir);
        assert!(plan_sync(&conn, "rt-local", "  ", "both").is_err());
        assert!(plan_sync(&conn, "rt-local", "张三", "sideways").is_err());
        assert!(run_sync(&conn, "no-such-job", "张三").is_err());
        // 一个批次跑完就结束，不许拿同一个批次再跑一遍。
        let sha = write_file(&local_dir, "a.pdf", b"payload");
        seed_local_file(&conn, "f1", "a.pdf", &sha, 7);
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        run_sync(&conn, &plan.job_id, "张三").unwrap();
        assert!(run_sync(&conn, &plan.job_id, "张三").is_err());
    }

    #[test]
    fn a_finished_job_is_listed_and_an_unfinished_one_is_recoverable() {
        let conn = conn();
        let (local_dir, remote_dir) = sandbox("jobs");
        seed_pair(&conn, &local_dir, &remote_dir);
        let sha = write_file(&local_dir, "a.pdf", b"payload");
        seed_local_file(&conn, "f1", "a.pdf", &sha, 7);
        let plan = plan_sync(&conn, "rt-local", "张三", "both").unwrap();
        let jobs = list_jobs(&conn, "rt-local").unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].id, plan.job_id);
        assert_eq!(jobs[0].state, "planned");
        assert!(jobs[0].finished_at.is_none());
        run_sync(&conn, &plan.job_id, "张三").unwrap();
        let after = list_jobs(&conn, "rt-local").unwrap();
        assert_eq!(after[0].state, "completed");
        assert!(after[0].finished_at.is_some());
        // 结束了就不算"被打断"，恢复不该再报它。
        let recovery = recover_sync(&conn, "rt-local").unwrap();
        assert!(recovery.interrupted_jobs.is_empty());
    }
}
