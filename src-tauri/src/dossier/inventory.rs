//! M0.3 + M0.4：清单导入与扫描。
//!
//! 设计依据：设计文档 §5.2 根身份、§5.3 扫描策略、§5.4 目录语义与集合指纹、
//! §14.2 导入映射；实施计划 §5 M0.3 / M0.4。
//!
//! 两条硬约束贯穿本模块：
//! 1. **M0 全程只读 NAS**。除抽检哈希（明确允许、且只读少量字节）外，
//!    不复制、不移动、不写任何字节到根内。所有"写入"都落在本地数据库。
//! 2. **不静默采用外部哈希**。manifest 带来的 `sha256` 一律记为未核验
//!    （`dossier_blobs.last_verified_at` 保持 NULL），只有本模块亲自算过
//!    或比对通过的才写 `last_verified_at`。

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::{relative_key, resolve_in_root};
use crate::db;

/// 抽检比例：默认 5%（实施计划 M0.3）。
pub const DEFAULT_SPOT_CHECK_RATE: f64 = 0.05;
/// 超过该大小的条目全部抽检（M0.3：全部 >100MB）。
pub const SPOT_CHECK_ALWAYS_ABOVE_BYTES: i64 = 100 * 1024 * 1024;
/// 每批事务的条目数（M0.3：按 relative_path 排序分批，每批一个事务）。
pub const IMPORT_BATCH_SIZE: usize = 500;
/// 单次扫描遍历的目录深度上限，防止 symlink 环或异常深层级把扫描拖死。
const MAX_WALK_DEPTH: usize = 64;
/// 未稳定不哈希的暂存文件名后缀（§5.3.3）。
const STAGING_SUFFIXES: [&str; 3] = [".tmp", ".part", ".crdownload"];

// ── DTO ──────────────────────────────────────────────────────────────────────

/// manifest 单条记录。字段名与 `.卷宗控制/manifest.jsonl` 对齐（§14.2 导入映射）。
///
/// 除 `path` / `size` / `sha256` 外全部可空：`document_family` / `version` /
/// `role` 在当前 manifest 里就是空的，空值不补猜（§14.2）。
/// 字段名与 `.卷宗控制/manifest.jsonl` 一致，因此**不做 camelCase 重命名**：
/// 这是磁盘上的外部文件格式，不是 IPC DTO。同时接受驼峰别名以兼容既有脚本。
// 不派生 specta::Type：这是磁盘上的外部文件格式，不是 IPC 契约，
// 导出它只会把 snake_case 字段泄进 bindings.ts。
#[derive(Debug, Clone, Deserialize)]
pub struct DossierManifestRecord {
    pub path: String,
    pub size: Option<i64>,
    pub sha256: Option<String>,
    #[serde(default, alias = "originalPath")]
    pub original_path: Option<String>,
    #[serde(default, alias = "documentFamily")]
    pub document_family: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default, alias = "filingStatus")]
    pub filing_status: Option<String>,
}

/// 抽检不一致的明细（报告用）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierSpotCheckMismatch {
    pub relative_path: String,
    pub expected_sha256: Option<String>,
    pub actual_sha256: Option<String>,
    pub expected_size: Option<i64>,
    pub actual_size: Option<i64>,
    pub reason: String,
}

/// 对账报告（M0.3 完成判据：缺失/多余均为 0 或均有明确解释）。
#[derive(Debug, Clone, Serialize, Default, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierImportReport {
    pub root_id: String,
    pub manifest_path: String,
    /// manifest 应有的条目数
    pub expected: usize,
    /// 本次实际处理（新建或更新）的条目数
    pub imported: usize,
    /// 已存在且无需改动的条目数
    pub skipped_existing: usize,
    /// manifest 内无法解析的条目数（含字段缺失）
    pub rejected: usize,
    /// 本次新建的 blob 数
    pub blobs_created: usize,
    /// 抽检条目数
    pub spot_checked: usize,
    /// 抽检不一致而未采用外部哈希的条目数（这些条目不建 blob）
    pub mismatched: usize,
    /// 抽检不一致明细
    pub mismatches: Vec<DossierSpotCheckMismatch>,
    /// 库内该根已有、manifest 中没有的相对路径（多余）
    pub extra_in_db: Vec<String>,
    /// manifest 有、库内没有的相对路径（缺失）
    pub missing_in_db: Vec<String>,
    /// 续跑游标：下次传入 `after_relative_path` 可从这里继续
    pub next_cursor: Option<String>,
    /// manifest 文件的 SHA-256（迁移快照固定用，§14.1）
    pub manifest_sha256: Option<String>,
    pub duration_ms: u128,
    /// 明示本次导入没有产生任何 NAS 写入
    pub nas_writes: u32,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DossierScanMode {
    /// size + mtime + inode；只判断"是否需要重哈希"，不证明内容未变（§5.3.4）
    Quick,
    /// 重算 SHA-256
    Full,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierScanOptions {
    pub mode: DossierScanMode,
    /// 跳过的目录名（默认 `.卷宗控制`：控制文件不是案卷材料，见 DOSSIER_ISSUES.md）
    #[serde(default)]
    pub excluded_dirs: Option<Vec<String>>,
    /// 只扫描该相对目录及其子树（增量扫描用）
    #[serde(default)]
    pub sub_path: Option<String>,
}

impl Default for DossierScanOptions {
    fn default() -> Self {
        Self { mode: DossierScanMode::Quick, excluded_dirs: None, sub_path: None }
    }
}

#[derive(Debug, Clone, Serialize, Default, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierScanReport {
    pub root_id: String,
    pub mode: String,
    pub scanned_files: usize,
    pub scanned_dirs: usize,
    pub excluded_dirs: usize,
    pub symlinks_skipped: usize,
    pub unreadable: usize,
    /// 新登记的文件（含尚未稳定的）
    pub newly_registered: usize,
    /// 由 unstable 提升为 stable 的（连续两次 size/mtime/inode 不变）
    pub stabilized: usize,
    /// 暂存名（.tmp/.part/.crdownload）被刻意留在 unstable 的
    pub staging_deferred: usize,
    /// 库内有、磁盘上没有的 → path_state='missing'（不删行、不删文件）
    pub marked_missing: usize,
    /// quick 模式下 size/mtime/inode 变化 → 仍标 unstable，等待 full 扫描
    pub needs_rehash: usize,
    /// full 模式下内容确实变化（换了 blob 指针）的
    pub content_changed: usize,
    /// 自动完成路径更新的移动（旧路径缺失 + 新路径同哈希 + 全库唯一）
    pub moves_resolved: usize,
    /// 多份同哈希、只生成候选提案的移动
    pub move_candidates: usize,
    /// 因内容变化产生的待处理提案
    pub proposals_created: usize,
    /// inode 可信度：reliable / degraded / not_available + 原因
    pub inode_reliability: String,
    pub inode_note: Option<String>,
    /// 新建/更新的目录集合数
    pub collections_touched: usize,
    pub duration_ms: u128,
    /// 明示本次扫描没有产生任何 NAS 写入
    pub nas_writes: u32,
    pub errors: Vec<String>,
}

// ── 内部工具 ──────────────────────────────────────────────────────────────────

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 流式计算文件 SHA-256。只读文件字节，不写任何东西。
fn sha256_of_file(path: &Path) -> anyhow::Result<(String, i64)> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|error| anyhow::anyhow!("无法读取文件（抽检只读打开）{}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut total = 0i64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| anyhow::anyhow!("读取失败 {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as i64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

/// 抽检失败的内部记录：既有 manifest 声称值，也有我们亲自测到的值。
///
/// 两侧都保留是「不静默采用外部哈希」的落点 —— 冲突时不删任何一侧的证据。
#[derive(Debug, Clone)]
struct SpotCheckFailure {
    measured_sha256: Option<String>,
}

fn is_staging_name(relative_path: &str) -> bool {
    let name = relative_path.rsplit('/').next().unwrap_or(relative_path).to_lowercase();
    STAGING_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}

fn now_ms(metadata: &std::fs::Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    metadata.mtime() * 1000 + metadata.mtime_nsec() / 1_000_000
}

fn inode_of(metadata: &std::fs::Metadata) -> Option<i64> {
    use std::os::unix::fs::MetadataExt;
    Some(i64::try_from(metadata.ino()).unwrap_or(0))
}

/// 5% 确定性抽样：按 relative_path 哈希取模，保证同一 manifest 每次导入抽同一批，
/// 续跑时不会换成另一批（可复现，避免"抽检永远差几个"）。
fn deterministic_spot_check(relative_path: &str, rate: f64) -> bool {
    let digest = sha256_hex(relative_path.as_bytes());
    let bucket = u64::from_str_radix(&digest[..12], 16).unwrap_or(0) % 10_000;
    (f64::from(bucket as u32) / 10_000.0) < rate
}

fn manifest_relative_path(root: &Path, raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let candidate = Path::new(raw);
    if candidate.is_absolute() {
        let relative = candidate.strip_prefix(root).ok()?;
        if relative.as_os_str().is_empty() {
            return None;
        }
        Some(relative_key(&relative.to_string_lossy()))
    } else {
        Some(relative_key(raw))
    }
}

/// 把 manifest 记录里非空且有意义的字符串取出来；空串按 NULL 处理（不补猜）。
fn non_empty(value: &Option<String>) -> Option<String> {
    value
        .as_ref()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn emit_changed(payload: serde_json::Value) {
    if let Some(app) = crate::get_app_handle() {
        let _ = tauri::Emitter::emit(app, "dossier:changed", payload);
    }
}

// ── M0.3 manifest 导入 ───────────────────────────────────────────────────────

/// 读取 manifest 并返回去重排序后的记录。
///
/// 排序键是 `relative_path`（M0.3：按 relative_path 排序分批），同一路径重复出现时
/// 只保留第一条并记入 rejected —— manifest 自身重复不算数据问题，但必须报告。
fn load_manifest(
    root: &Path,
    jsonl_path: &Path,
    report: &mut DossierImportReport,
) -> anyhow::Result<Vec<DossierManifestRecord>> {
    use std::io::BufRead;
    let file = std::fs::File::open(jsonl_path)
        .map_err(|error| anyhow::anyhow!("无法读取 manifest: {}: {error}", jsonl_path.display()))?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut records: Vec<DossierManifestRecord> = Vec::new();
    for (index, line) in std::io::BufReader::new(file).lines().enumerate() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                report.rejected += 1;
                report
                    .mismatches
                    .push(DossierSpotCheckMismatch {
                        relative_path: format!("<line {}>", index + 1),
                        expected_sha256: None,
                        actual_sha256: None,
                        expected_size: None,
                        actual_size: None,
                        reason: format!("读取失败: {error}"),
                    });
                continue;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let record: DossierManifestRecord = match serde_json::from_str(trimmed) {
            Ok(record) => record,
            Err(error) => {
                report.rejected += 1;
                report
                    .mismatches
                    .push(DossierSpotCheckMismatch {
                        relative_path: format!("<line {}>", index + 1),
                        expected_sha256: None,
                        actual_sha256: None,
                        expected_size: None,
                        actual_size: None,
                        reason: format!("JSON 解析失败: {error}"),
                    });
                continue;
            }
        };
        let Some(relative) = manifest_relative_path(root, &record.path) else {
            report.rejected += 1;
            report.mismatches.push(DossierSpotCheckMismatch {
                relative_path: record.path.clone(),
                expected_sha256: record.sha256.clone(),
                actual_sha256: None,
                expected_size: record.size,
                actual_size: None,
                reason: "路径不在根内或为空".to_string(),
            });
            continue;
        };
        if !seen.insert(relative.clone()) {
            report.rejected += 1;
            continue;
        }
        let mut normalized = record;
        normalized.path = relative;
        records.push(normalized);
    }
    records.sort_by(|a, b| a.path.cmp(&b.path));
    report.expected = records.len();
    Ok(records)
}

/// 抽检：对 manifest 声称的哈希做真实校验。
///
/// 只读文件字节，不写 NAS。不一致记 `path_state='hash_mismatch'` 并保留 manifest
/// 声称值作为证据，绝不把实测值静默写进 `blob_sha256` 覆盖证据。
fn spot_check(
    root: &Path,
    records: &[DossierManifestRecord],
    report: &mut DossierImportReport,
) -> anyhow::Result<()> {
    for record in records {
        let Some(expected) = record.sha256.as_ref().map(|value| value.trim().to_lowercase()) else {
            continue;
        };
        let always = record.size.unwrap_or(0) > SPOT_CHECK_ALWAYS_ABOVE_BYTES;
        if !always && !deterministic_spot_check(&record.path, DEFAULT_SPOT_CHECK_RATE) {
            continue;
        }
        report.spot_checked += 1;
        let absolute = match resolve_in_root(root, &record.path) {
            Ok(path) => path,
            Err(error) => {
                report.mismatches.push(DossierSpotCheckMismatch {
                    relative_path: record.path.clone(),
                    expected_sha256: Some(expected.clone()),
                    actual_sha256: None,
                    expected_size: record.size,
                    actual_size: None,
                    reason: format!("路径解析失败: {error}"),
                });
                continue;
            }
        };
        let metadata = match std::fs::symlink_metadata(&absolute) {
            Ok(metadata) => metadata,
            Err(_) => {
                report.mismatches.push(DossierSpotCheckMismatch {
                    relative_path: record.path.clone(),
                    expected_sha256: Some(expected.clone()),
                    actual_sha256: None,
                    expected_size: record.size,
                    actual_size: None,
                    reason: "文件不存在或不可 stat".to_string(),
                });
                continue;
            }
        };
        let actual_size = i64::try_from(metadata.len()).unwrap_or(0);
        if let Some(expected_size) = record.size {
            if expected_size != actual_size {
                report.mismatches.push(DossierSpotCheckMismatch {
                    relative_path: record.path.clone(),
                    expected_sha256: Some(expected),
                    actual_sha256: None,
                    expected_size: Some(expected_size),
                    actual_size: Some(actual_size),
                    reason: "size 不一致".to_string(),
                });
                continue;
            }
        }
        match sha256_of_file(&absolute) {
            Ok((actual, _)) => {
                if actual != expected {
                    report.mismatches.push(DossierSpotCheckMismatch {
                        relative_path: record.path.clone(),
                        expected_sha256: Some(expected),
                        actual_sha256: Some(actual),
                        expected_size: record.size,
                        actual_size: Some(actual_size),
                        reason: "sha256 不一致".to_string(),
                    });
                }
            }
            Err(error) => {
                report.mismatches.push(DossierSpotCheckMismatch {
                    relative_path: record.path.clone(),
                    expected_sha256: Some(expected),
                    actual_sha256: None,
                    expected_size: record.size,
                    actual_size: Some(actual_size),
                    reason: format!("哈希计算失败: {error}"),
                });
            }
        }
    }
    Ok(())
}

/// 单条 manifest 记录落入数据库。
///
/// 返回 `true` 表示本事务内新建了 `case_files` 行。
///
/// 三个"不静默"：
/// - 已有 `case_files` 行且 `blob_sha256` 非空 → 不动指针（不覆盖我们自己算过的哈希）；
/// - `dossier_blobs` 已有核验过的行（`last_verified_at` 非空）→ 不降级为未核验；
/// - 同 sha256 但 size 冲突 → 记 `path_state='hash_mismatch'`，不猜谁对。
fn import_one(
    tx: &rusqlite::Transaction<'_>,
    root_id: &str,
    root_uri: &str,
    record: &DossierManifestRecord,
    failures: &HashMap<String, SpotCheckFailure>,
    verified_paths: &HashSet<String>,
    stats: &mut ImportStats,
) -> anyhow::Result<String> {
    let relative = record.path.clone();
    let failure = failures.get(&relative);
    let file_name = relative
        .rsplit('/')
        .next()
        .unwrap_or(&relative)
        .to_string();
    let absolute = format!("{}/{}", root_uri.trim_end_matches('/'), relative);
    let sha = record
        .sha256
        .as_ref()
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty());
    let size = record.size;
    let now = db::now_local();

    // 抽检不一致：不建 blob、不采用 manifest 的哈希，两侧证据都落成字段观察。
    if let Some(failure) = failure {
        let file_id = ensure_case_file_row(
            tx,
            root_id,
            root_uri,
            record,
            &file_name,
            &absolute,
            None,
            "hash_mismatch",
            &now,
        )?;
        record_manifest_fields(tx, &file_id, record, &now)?;
        if let Some(claimed) = sha.as_ref() {
            tx.execute(
                "INSERT INTO dossier_field_observations
                   (id, file_id, field, raw_value, normalized_value, source_type, source_locator,
                    extractor, status, created_at)
                 VALUES (?1, ?2, 'manifest_sha256', ?3, NULL, 'manifest', ?4, 'manifest.jsonl',
                   'conflicted', ?5)",
                params![db::new_id(), file_id, claimed, record.path, now],
            )?;
        }
        if let Some(measured) = failure.measured_sha256.as_deref() {
            tx.execute(
                "INSERT INTO dossier_field_observations
                   (id, file_id, field, raw_value, normalized_value, source_type, source_locator,
                    extractor, status, created_at)
                 VALUES (?1, ?2, 'measured_sha256', ?3, ?3, 'scan', ?4, 'casy.scan', 'current', ?5)",
                params![db::new_id(), file_id, measured, record.path, now],
            )?;
        }
        stats.mismatched += 1;
        return Ok(file_id);
    }

    if let Some(sha) = sha.as_ref() {
        let existing = tx
            .query_row(
                "SELECT size, last_verified_at FROM dossier_blobs WHERE sha256 = ?1",
                params![sha],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        match existing {
            Some((existing_size, last_verified)) => {
                if let Some(size) = size {
                    if existing_size != size {
                        // 同一 SHA-256 不可能有两种大小；manifest 与库内记录至少一个错。
                        stats.size_conflicts += 1;
                    }
                }
                if last_verified.is_none() && verified_paths.contains(&relative) {
                    tx.execute(
                        "UPDATE dossier_blobs SET last_verified_at = ?2 WHERE sha256 = ?1",
                        params![sha, now],
                    )?;
                }
            }
            None => {
                tx.execute(
                    "INSERT INTO dossier_blobs (sha256, size, first_seen_at, last_verified_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![sha, size.unwrap_or(0), now, verified_paths.contains(&relative).then(|| now.clone())],
                )?;
                stats.blobs_created += 1;
            }
        }
    }

    // 抽检不一致：不建 blob、不采用 manifest 的哈希，两侧证据都落成字段观察。
    if let Some(failure) = failure {
        let file_id = ensure_case_file_row(
            tx,
            root_id,
            root_uri,
            record,
            &file_name,
            &absolute,
            None,
            "hash_mismatch",
            &now,
        )?;
        record_manifest_fields(tx, &file_id, record, &now)?;
        if let Some(claimed) = sha.as_ref() {
            tx.execute(
                "INSERT INTO dossier_field_observations
                   (id, file_id, field, raw_value, normalized_value, source_type, source_locator,
                    extractor, status, created_at)
                 VALUES (?1, ?2, 'manifest_sha256', ?3, NULL, 'manifest', ?4, 'manifest.jsonl',
                   'conflicted', ?5)",
                params![db::new_id(), file_id, claimed, record.path, now],
            )?;
        }
        if let Some(measured) = failure.measured_sha256.as_deref() {
            tx.execute(
                "INSERT INTO dossier_field_observations
                   (id, file_id, field, raw_value, normalized_value, source_type, source_locator,
                    extractor, status, created_at)
                 VALUES (?1, ?2, 'measured_sha256', ?3, ?3, 'scan', ?4, 'casy.scan', 'current', ?5)",
                params![db::new_id(), file_id, measured, record.path, now],
            )?;
        }
        stats.mismatched += 1;
        return Ok(file_id);
    }

    let existing_file = tx
        .query_row(
            "SELECT id, blob_sha256, path_state FROM case_files
             WHERE root_id = ?1 AND relative_path = ?2 AND deleted_at IS NULL",
            params![root_id, relative],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, String>(2)?)),
        )
        .optional()?;

    let path_state = if verified_paths.contains(&relative) {
        "stable"
    } else {
        // 未抽检：hash 只是 manifest 的说法，不得宣称已验证。
        "unknown"
    };

    let file_id = match existing_file {
        Some((id, existing_blob, existing_state)) => {
            // 不覆盖我们自己算过的哈希：仅当库里还没有指针时才采用 manifest 的值。
            if existing_blob.is_none() {
                if let Some(sha) = sha.as_ref() {
                    tx.execute(
                        "UPDATE case_files SET blob_sha256 = ?2, file_size = COALESCE(?3, file_size)
                         WHERE id = ?1",
                        params![id, sha, size],
                    )?;
                }
            }
            if existing_state != path_state {
                tx.execute(
                    "UPDATE case_files SET path_state = ?2, scan_checked_at = ?3 WHERE id = ?1",
                    params![id, path_state, now],
                )?;
            }
            stats.skipped_existing += 1;
            id
        }
        None => {
            let id = ensure_case_file_row(
                tx,
                root_id,
                root_uri,
                record,
                &file_name,
                &absolute,
                sha.as_deref(),
                path_state,
                &now,
            )?;
            // original_name 只在 manifest 的 original_path 指向另一个文件名时才记录：
            // 原名是历史事实，不能拿当前名冒充（§5.2「不能擅自覆盖用户名称」）。
            let original_path = non_empty(&record.original_path);
            let original_name = original_path
                .as_deref()
                .and_then(|path| path.rsplit('/').next())
                .filter(|name| !name.is_empty() && *name != file_name)
                .map(|name| name.to_string());
            tx.execute(
                "UPDATE case_files SET original_name = ?2, original_path = ?3 WHERE id = ?1",
                params![id, original_name, original_path],
            )?;
            stats.imported += 1;
            // manifest 的 document_family / version / role / filing_status 是候选字段，
            // 按 §14.2 落成带来源的观察记录，空值不补猜。
            record_manifest_fields(tx, &id, record, &now)?;
            link_directory_collection(tx, root_id, &relative, sha.as_deref(), size, &now)?;
            id
        }
    };
    Ok(file_id)
}

/// 小写扩展名（不含点）；无扩展名或整体就是文件名时返回 None。
fn extension_of(relative: &str) -> Option<String> {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    name.rfind('.').and_then(|index| {
        if index == 0 {
            return None;
        }
        Some(name[index + 1..].to_lowercase()).filter(|ext| !ext.is_empty())
    })
}

/// §14.2 导入映射：manifest 的四个候选字段按原文导入为 manifest 来源的字段观察。
///
/// `filing_status=未核实` 保持未知，不自动转成流程事实 —— 所以 status 记 `current`
/// 但 normalized_value 留空，由后续规则或用户裁决填。
fn record_manifest_fields(
    tx: &rusqlite::Transaction<'_>,
    file_id: &str,
    record: &DossierManifestRecord,
    now: &str,
) -> anyhow::Result<()> {
    let fields: [(&str, &Option<String>); 4] = [
        ("document_family", &record.document_family),
        ("version", &record.version),
        ("role", &record.role),
        ("filing_status", &record.filing_status),
    ];
    for (field, value) in fields {
        let Some(value) = non_empty(value) else { continue };
        tx.execute(
            "INSERT INTO dossier_field_observations
               (id, file_id, field, raw_value, normalized_value, source_type, source_locator,
                extractor, status, created_at)
             VALUES (?1, ?2, ?3, ?4, NULL, 'manifest', ?5, 'manifest.jsonl', 'current', ?6)",
            params![db::new_id(), file_id, field, value, record.path, now],
        )?;
    }
    Ok(())
}

#[derive(Default)]
struct ImportStats {
    imported: usize,
    skipped_existing: usize,
    blobs_created: usize,
    size_conflicts: usize,
    mismatched: usize,
}

/// 建（或复用）`case_files` 行并返回其 id。抽检不一致与正常导入共用同一条路径，
/// 只是 `blob_sha256` 与 `path_state` 不同。
#[allow(clippy::too_many_arguments)]
fn ensure_case_file_row(
    tx: &rusqlite::Transaction<'_>,
    root_id: &str,
    _root_uri: &str,
    record: &DossierManifestRecord,
    file_name: &str,
    absolute: &str,
    blob_sha256: Option<&str>,
    path_state: &str,
    now: &str,
) -> anyhow::Result<String> {
    let existing = tx
        .query_row(
            "SELECT id FROM case_files WHERE root_id = ?1 AND relative_path = ?2 AND deleted_at IS NULL",
            params![root_id, record.path],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    if let Some(id) = existing {
        // 抽检不一致时不得采用外部哈希：只在确有核验结论时才动指针。
        if blob_sha256.is_some() {
            tx.execute(
                "UPDATE case_files SET blob_sha256 = COALESCE(blob_sha256, ?2),
                   file_size = COALESCE(?3, file_size), path_state = ?4, scan_checked_at = ?5
                 WHERE id = ?1",
                params![id, blob_sha256, record.size, path_state, now],
            )?;
        } else {
            tx.execute(
                "UPDATE case_files SET path_state = ?2, scan_checked_at = ?3 WHERE id = ?1",
                params![id, path_state, now],
            )?;
        }
        return Ok(id);
    }
    let id = db::new_id();
    tx.execute(
        "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, file_type,
           category, source_type, management_mode, root_id, relative_path, blob_sha256,
           path_state, scan_checked_at, created_at, updated_at)
         VALUES (?1, NULL, ?2, ?3, ?4, ?5, 'other', 'imported', 'registered', ?6, ?7, ?8,
           ?9, ?10, ?11, ?11)",
        params![
            id,
            file_name,
            absolute,
            record.size,
            extension_of(&record.path),
            root_id,
            record.path,
            blob_sha256,
            path_state,
            now,
            now,
        ],
    )?;
    Ok(id)
}

/// §5.4：为文件所属目录建立（或复用）`kind='directory'` 集合，并登记成员关系。
fn link_directory_collection(
    tx: &rusqlite::Transaction<'_>,
    root_id: &str,
    relative: &str,
    blob_sha256: Option<&str>,
    size: Option<i64>,
    now: &str,
) -> anyhow::Result<()> {
    let dir_relative = match relative.rfind('/') {
        Some(index) => &relative[..index],
        None => return Ok(()),
    };
    if dir_relative.is_empty() {
        return Ok(());
    }
    let file_id: String = tx.query_row(
        "SELECT id FROM case_files WHERE root_id = ?1 AND relative_path = ?2",
        params![root_id, relative],
        |row| row.get(0),
    )?;
    let collection_id = ensure_directory_collection(tx, root_id, dir_relative, now)?;
    tx.execute(
        "INSERT OR IGNORE INTO dossier_collection_items
           (collection_id, file_id, entry_path, blob_sha256, role, created_at)
         VALUES (?1, ?2, ?3, ?4, NULL, ?5)",
        params![collection_id, file_id, relative, blob_sha256, now],
    )?;
    let _ = size;
    Ok(())
}

/// 目录集合按 `source_path`（根内相对路径）幂等复用。
///
/// 先递归保证父目录集合存在：`parent_id` 是外键，而 manifest 按路径排序后
/// 「乙案/子目录」可能早于「乙案」被处理到，直接插会撞外键。
pub fn ensure_directory_collection(
    tx: &rusqlite::Transaction<'_>,
    root_id: &str,
    dir_relative: &str,
    now: &str,
) -> anyhow::Result<String> {
    if let Some(index) = dir_relative.rfind('/') {
        let parent = &dir_relative[..index];
        if !parent.is_empty() {
            ensure_directory_collection(tx, root_id, parent, now)?;
        }
    }
    let existing = tx
        .query_row(
            "SELECT id FROM dossier_collections WHERE kind = 'directory' AND source_path = ?1",
            params![dir_relative],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = db::new_id();
    // parent_id 是外键，必须存父集合的 id（不是 source_path）。递归调用顺带保证父集合存在。
    let parent_id = match dir_relative.rfind('/') {
        Some(index) if index > 0 => {
            Some(ensure_directory_collection(tx, root_id, &dir_relative[..index], now)?)
        }
        _ => None,
    };
    tx.execute(
        "INSERT INTO dossier_collections (id, workspace_id, kind, source_path, parent_id,
           captured_at, protection_policy, view_spec_json, created_at)
         VALUES (?1, NULL, 'directory', ?2, ?3, ?4, 'inherit', NULL, ?5)",
        params![id, dir_relative, parent_id, now, now],
    )?;
    log::debug!("dossier directory collection created: root={root_id} path={dir_relative}");
    Ok(id)
}

/// M0.3 入口：导入 manifest（Perforce `p4 flush` 模式 —— 只更新元数据）。
pub fn import_manifest(
    conn: &Connection,
    root_id: &str,
    jsonl_path: &str,
    after_relative_path: Option<String>,
) -> anyhow::Result<DossierImportReport> {
    let started = Instant::now();
    let root = super::roots::load_root_row(conn, root_id)?;
    let root_path = super::normalize_root_uri(&root.uri)?;
    let manifest_path = PathBuf::from(jsonl_path);
    if !manifest_path.is_file() {
        anyhow::bail!("manifest 不存在或不是文件: {jsonl_path}");
    }

    let mut report = DossierImportReport {
        root_id: root_id.to_string(),
        manifest_path: jsonl_path.to_string(),
        ..Default::default()
    };
    report.manifest_sha256 = sha256_of_file(&manifest_path).ok().map(|(sha, _)| sha);

    let mut records = load_manifest(&root_path, &manifest_path, &mut report)?;
    // 对账用的 key 集合必须是**整份 manifest**，不是本次游标窗口。
    // 否则续跑（after_relative_path）会把上一批已导入的路径全部算成「库内多余」，
    // 报告反过来骗人。游标只决定「这次处理哪些」，不决定「拿什么当基准」。
    let manifest_keys: HashSet<String> = records.iter().map(|record| record.path.clone()).collect();
    if let Some(cursor) = after_relative_path.as_ref() {
        records.retain(|record| record.path.as_str() > cursor.as_str());
    }
    let total_after_cursor = records.len();
    let last_relative = records.last().map(|record| record.path.clone());

    // 先抽检再落库：抽检结论决定 path_state，避免"先写 stable 再改 hash_mismatch"的中间态。
    spot_check(&root_path, &records, &mut report)?;
    // 抽检通过 = 被抽中且没有产生任何一条 mismatch 记录。
    // （mismatch 同时收录「sha256/size 不符」与「文件读不到」两类，后者同样不算核验通过。）
    let failed_paths: HashSet<String> = report
        .mismatches
        .iter()
        .map(|item| item.relative_path.clone())
        .collect();
    let verified_paths: HashSet<String> = records
        .iter()
        .filter(|record| {
            let always = record.size.unwrap_or(0) > SPOT_CHECK_ALWAYS_ABOVE_BYTES;
            let sampled = deterministic_spot_check(&record.path, DEFAULT_SPOT_CHECK_RATE);
            (always || sampled) && record.sha256.is_some() && !failed_paths.contains(&record.path)
        })
        .map(|record| record.path.clone())
        .collect();
    // 抽检失败的内部记录：保留 manifest 声称值与我们实测值两侧证据。
    let failures: HashMap<String, SpotCheckFailure> = report
        .mismatches
        .iter()
        .map(|item| {
            (
                item.relative_path.clone(),
                SpotCheckFailure { measured_sha256: item.actual_sha256.clone() },
            )
        })
        .collect();

    let mut stats = ImportStats::default();
    for batch in records.chunks(IMPORT_BATCH_SIZE) {
        // 每批一个事务：中断后已提交批次保持有效，续跑从 next_cursor 继续。
        let tx = conn.unchecked_transaction()?;
        for record in batch {
            let file_id = import_one(
                &tx,
                root_id,
                &root.uri,
                record,
                &failures,
                &verified_paths,
                &mut stats,
            )?;
            // M0.3「不自动归类（全部进待归类）」：导入的每条记录都要有一条
            // resolution 为空的 triage 行，否则它在资料库里哪个视图都进不去（C-6）。
            // 放在这一处而不是 import_one 内部：四条返回路径（抽检不一致 ×2、
            // 已存在、新建）共用同一个入口，将来加返回路径不会漏。
            ensure_intake_row(
                &tx,
                &file_id,
                source_kind_for_root(&root.kind),
                &format!("{}/{}", root.uri.trim_end_matches('/'), record.path),
                &db::now_local(),
            )?;
        }
        tx.commit()?;
        log::info!(
            "dossier manifest batch committed: root={root_id} entries={} cursor={:?}",
            batch.len(),
            batch.last().map(|record| record.path.as_str())
        );
    }

    report.imported = stats.imported;
    report.skipped_existing = stats.skipped_existing;
    report.blobs_created = stats.blobs_created;
    report.mismatched = stats.mismatched;
    report.next_cursor = last_relative;
    report.nas_writes = 0;

    // 对账：manifest 有而库内无（缺失）、库内有而 manifest 无（多余）。
    //
    // 两个方向用的基准不同，这是故意的：
    // - 「多余」必须拿**整份 manifest** 比。否则续跑（带游标）时，上一批已导入的
    //   路径全不在本次窗口里，会被误报成「库内多余」，报告反过来骗人。
    // - 「缺失」只能拿**本次窗口**比。游标之前的路径是「还没轮到处理」，
    //   不是数据缺失；每轮局部导入都报一堆缺失会让操作者以为丢了文件。
    //   完整对账留给最后那次不带游标的全量导入。
    let window_keys: HashSet<String> = records.iter().map(|record| record.path.clone()).collect();
    let db_keys: HashSet<String> = conn
        .prepare(
            "SELECT relative_path FROM case_files
             WHERE root_id = ?1 AND deleted_at IS NULL AND relative_path IS NOT NULL",
        )?
        .query_map(params![root_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut missing: Vec<String> = window_keys.difference(&db_keys).cloned().collect();
    missing.sort();
    let mut extra: Vec<String> = db_keys.difference(&manifest_keys).cloned().collect();
    extra.sort();
    report.missing_in_db = missing;
    report.extra_in_db = extra;
    report.expected = total_after_cursor.max(report.expected);
    report.duration_ms = started.elapsed().as_millis();

    if stats.size_conflicts > 0 {
        log::warn!(
            "dossier manifest: {conflicts} 条同 sha256 不同 size，按证据保留未覆盖",
            conflicts = stats.size_conflicts
        );
    }
    log::info!(
        "dossier manifest imported: root={root_id} expected={} imported={} skipped={} spot_checked={} mismatches={}",
        report.expected,
        report.imported,
        report.skipped_existing,
        report.spot_checked,
        report.mismatches.len()
    );
    emit_changed(serde_json::json!({ "kind": "manifest_imported", "rootId": root_id }));
    Ok(report)
}

// ── M0.4 扫描 ────────────────────────────────────────────────────────────────

#[derive(Debug)]
struct WalkFile {
    relative: String,
    absolute: PathBuf,
    size: i64,
    mtime_ms: i64,
    inode: Option<i64>,
}

#[derive(Debug, Default)]
struct WalkOutcome {
    files: Vec<WalkFile>,
    dirs: Vec<String>,
    symlinks_skipped: usize,
    excluded_dirs: usize,
    unreadable: usize,
    errors: Vec<String>,
}

/// 只读遍历根：不跟随 symlink（沿用 `commands/files.rs` 的既有策略），
/// 跳过显式排除的目录（默认 `.卷宗控制` —— 控制文件不是案卷材料）。
fn walk_root(root: &Path, options: &DossierScanOptions) -> WalkOutcome {
    let mut outcome = WalkOutcome::default();
    let excluded: HashSet<String> = options
        .excluded_dirs
        .clone()
        .unwrap_or_else(|| vec![".卷宗控制".to_string()])
        .into_iter()
        .collect();
    let start = options
        .sub_path
        .as_deref()
        .map(relative_key)
        .filter(|sub| !sub.is_empty());
    let base = match start.as_deref() {
        Some(sub) => match resolve_in_root(root, sub) {
            Ok(path) => path,
            Err(error) => {
                outcome.errors.push(format!("sub_path 解析失败: {error}"));
                root.to_path_buf()
            }
        },
        None => root.to_path_buf(),
    };
    let prefix = start.clone().unwrap_or_default();
    walk_dir(&base, &prefix, 0, &excluded, &mut outcome);
    outcome.dirs.sort();
    outcome.files.sort_by(|a, b| a.relative.cmp(&b.relative));
    outcome
}

fn walk_dir(
    dir: &Path,
    prefix: &str,
    depth: usize,
    excluded: &HashSet<String>,
    outcome: &mut WalkOutcome,
) {
    if depth > MAX_WALK_DEPTH {
        outcome.errors.push(format!("超过最大深度 {}, 停止下钻: {}", MAX_WALK_DEPTH, dir.display()));
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            outcome.unreadable += 1;
            outcome.errors.push(format!("目录不可读 {}: {error}", dir.display()));
            return;
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        // symlink_metadata：不解析链接目标，从而"不跟随 symlink"。
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                outcome.unreadable += 1;
                outcome.errors.push(format!("stat 失败 {}: {error}", entry.path().display()));
                continue;
            }
        };
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            outcome.symlinks_skipped += 1;
            continue;
        }
        if file_type.is_dir() {
            if excluded.contains(&name) {
                outcome.excluded_dirs += 1;
                continue;
            }
            outcome.dirs.push(relative.clone());
            walk_dir(&entry.path(), &relative, depth + 1, excluded, outcome);
            continue;
        }
        if !file_type.is_file() {
            // socket / fifo / device：不是材料，跳过并计数。
            outcome.symlinks_skipped += 1;
            continue;
        }
        outcome.files.push(WalkFile {
            relative,
            absolute: entry.path(),
            size: i64::try_from(metadata.len()).unwrap_or(0),
            mtime_ms: now_ms(&metadata),
            inode: inode_of(&metadata),
        });
    }
}

/// inode 可信度：同一 inode 出现在多个路径上，说明该文件系统回的是假 inode
/// （部分 SMB/NFS 实现会给所有文件同一个值）。此时降级为 size+mtime 并记录。
fn assess_inode_reliability(files: &[WalkFile]) -> (String, Option<String>) {
    let usable: Vec<&WalkFile> = files.iter().filter(|file| file.inode.is_some()).collect();
    if usable.is_empty() {
        return ("not_available".to_string(), Some("该文件系统未提供 inode".to_string()));
    }
    let mut by_inode: HashMap<i64, HashSet<&str>> = HashMap::new();
    for file in &usable {
        by_inode
            .entry(file.inode.unwrap_or_default())
            .or_default()
            .insert(file.relative.as_str());
    }
    let collisions: Vec<String> = by_inode
        .iter()
        .filter(|(_, paths)| paths.len() > 1)
        .map(|(inode, paths)| format!("inode {inode} 覆盖 {} 个路径", paths.len()))
        .collect();
    if collisions.is_empty() {
        ("reliable".to_string(), None)
    } else {
        (
            "degraded".to_string(),
            Some(format!(
                "inode 不可靠（{}），变更检测降级为 size+mtime：{}",
                collisions.len(),
                collisions.join("; ")
            )),
        )
    }
}

/// 一个批次内要处理的文件行快照。
#[derive(Debug)]
struct ExistingRow {
    id: String,
    blob_sha256: Option<String>,
    path_state: String,
    scan_size: Option<i64>,
    scan_mtime_ms: Option<i64>,
    scan_inode: Option<i64>,
}

fn load_existing_rows(
    conn: &Connection,
    root_id: &str,
) -> anyhow::Result<HashMap<String, ExistingRow>> {
    let mut statement = conn.prepare(
        "SELECT id, blob_sha256, path_state, scan_size, scan_mtime_ms, scan_inode, relative_path
         FROM case_files WHERE root_id = ?1 AND deleted_at IS NULL AND relative_path IS NOT NULL",
    )?;
    let rows = statement.query_map(params![root_id], |row| {
        Ok((
            row.get::<_, String>(6)?,
            ExistingRow {
                id: row.get::<_, String>(0)?,
                blob_sha256: row.get::<_, Option<String>>(1)?,
                path_state: row.get::<_, String>(2)?,
                scan_size: row.get::<_, Option<i64>>(3)?,
                scan_mtime_ms: row.get::<_, Option<i64>>(4)?,
                scan_inode: row.get::<_, Option<i64>>(5)?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
}

/// 登记一个尚未稳定的新文件（M0.4：「不稳定也登记」，文件不会"不存在"）。
fn register_unstable_file(
    tx: &rusqlite::Transaction<'_>,
    root_id: &str,
    root_uri: &str,
    root_kind: &str,
    file: &WalkFile,
    now: &str,
) -> anyhow::Result<String> {
    let file_name = file
        .relative
        .rsplit('/')
        .next()
        .unwrap_or(&file.relative)
        .to_string();
    let absolute = format!("{}/{}", root_uri.trim_end_matches('/'), file.relative);
    let id = db::new_id();
    // source_type 复用 'imported'：既有 CHECK 只有 inbox/manual/generated/imported，
    // 没有 'scan'。dossier 特有的区分落在 management_mode 上（见 DOSSIER_ISSUES.md）。
    tx.execute(
        "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, file_type, category,
           source_type, management_mode, root_id, relative_path, path_state,
           scan_size, scan_mtime_ms, scan_inode, scan_checked_at, created_at, updated_at)
         VALUES (?1, NULL, ?2, ?3, ?4, ?5, 'other', 'imported', ?6, ?7, ?8, 'unstable',
           ?9, ?10, ?11, ?12, ?13, ?13)",
        params![
            id,
            file_name,
            absolute,
            file.size,
            extension_of(&file.relative),
            match root_kind {
                "intake" => "intake",
                "managed" => "managed",
                _ => "registered",
            },
            root_id,
            file.relative,
            file.size,
            file.mtime_ms,
            file.inode,
            now,
            now,
        ],
    )?;
    // triage 行在登记时就建：M0.5 的"待归类"默认视图就是 resolution IS NULL 的集合，
    // 晚建会让刚丢进来的文件在 quick 扫描后不可见（见 DOSSIER_ISSUES.md）。
    let source_kind = source_kind_for_root(root_kind);
    tx.execute(
        "INSERT INTO dossier_intake (id, file_id, source_kind, source_uri, observed_at,
           candidates_json, confidence, resolution, resolved_by, resolved_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL, NULL, ?6, ?6)",
        params![db::new_id(), id, source_kind, absolute, now, now],
    )?;
    Ok(id)
}

/// `dossier_intake.source_kind` 的取值由**根的种类**决定，不由"文件是怎么进来的"决定。
///
/// 扫描登记与 manifest 导入必须用同一个映射：同一个文件先扫描后导入（或反过来）
/// 时，`source_kind` 不能因为走了不同代码路径而变成两个值。取值集合受
/// `dossier_intake` 的 CHECK 约束（见 schema.rs v52）。
fn source_kind_for_root(root_kind: &str) -> &'static str {
    match root_kind {
        "intake" => "intake_root",
        "managed" => "managed_dir",
        _ => "registered_dir",
    }
}

/// 为一条 `case_files` 行建 triage 行（若尚无）。
///
/// **为什么 manifest 导入也要建**：M0.3 的不做清单明写「不自动归类（全部进"待归类"）」。
/// 漏掉这一步的后果是导入的条目在资料库五个内置视图里命中数全为 0——待归类读
/// `dossier_intake`、未登记读 `blob_sha256 IS NULL`，而导入既不留 resolution 为空的
/// triage 行、又都带着 manifest 给的哈希指针。用户接真实数据后第一个动作"在资料库里
/// 翻这 11,385 项"直接做不到。详见 DOSSIER_ISSUES.md C-6。
///
/// `resolution` 留 NULL：归属是未知，不是"未归类待清理"。未知留空（不变量 3）。
///
/// 幂等：已有 triage 行就不重复建——先扫描后导入（或反过来）不得产生第二行，
/// 否则同一条材料会在待归类列表里出现两次。
fn ensure_intake_row(
    tx: &rusqlite::Transaction<'_>,
    file_id: &str,
    source_kind: &str,
    source_uri: &str,
    now: &str,
) -> anyhow::Result<()> {
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM dossier_intake WHERE file_id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .optional()?;
    if existing.is_some() {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO dossier_intake (id, file_id, source_kind, source_uri, observed_at,
           candidates_json, confidence, resolution, resolved_by, resolved_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL, NULL, ?6, ?6)",
        params![db::new_id(), file_id, source_kind, source_uri, now, now],
    )?;
    Ok(())
}

/// 内容变化：保留旧 blob，建新 blob，更新指针，并留下一条待处理提案。
///
/// 旧 blob 不删（§5.3.5：内容改变时保留旧 blob 与旧索引，不能用旧 OCR 冒充新内容）。
/// 建或刷新一个 blob。`last_verified_at` 只在**我们亲自算过**时才写，
/// manifest 带来的哈希不得凭此冒充已验证（M0.3「不静默采用外部哈希」）。
fn upsert_blob(
    tx: &rusqlite::Transaction<'_>,
    sha: &str,
    size: i64,
    now: &str,
) -> anyhow::Result<()> {
    let existing = tx
        .query_row(
            "SELECT size FROM dossier_blobs WHERE sha256 = ?1",
            params![sha],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    if existing.is_none() {
        tx.execute(
            "INSERT INTO dossier_blobs (sha256, size, first_seen_at, last_verified_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![sha, size, now, now],
        )?;
    } else {
        tx.execute(
            "UPDATE dossier_blobs SET last_verified_at = ?2 WHERE sha256 = ?1",
            params![sha, now],
        )?;
    }
    Ok(())
}

fn repoint_blob(
    tx: &rusqlite::Transaction<'_>,
    file_id: &str,
    old_sha: Option<&str>,
    new_sha: &str,
    new_size: i64,
    now: &str,
) -> anyhow::Result<()> {
    upsert_blob(tx, new_sha, new_size, now)?;
    tx.execute(
        "UPDATE case_files SET blob_sha256 = ?2, file_size = ?3, path_state = 'stable',
           scan_checked_at = ?4 WHERE id = ?1",
        params![file_id, new_sha, new_size, now],
    )?;
    let _ = old_sha;
    tx.execute(
        "INSERT INTO dossier_proposals (id, kind, target_id, payload_json, evidence_json,
           field_confidence_json, input_fingerprint, status, created_at, resolved_at)
         VALUES (?1, 'content_changed', ?2, ?3, ?4, NULL, ?5, 'pending', ?6, NULL)",
        params![
            db::new_id(),
            file_id,
            serde_json::json!({
                "fileId": file_id,
                "previousSha256": old_sha,
                "currentSha256": new_sha,
                "currentSize": new_size,
            })
            .to_string(),
            serde_json::json!({ "basis": "full_scan_rehash" }).to_string(),
            new_sha,
            now,
        ],
    )?;
    Ok(())
}

/// 移动协调：旧路径缺失 + 新路径同哈希 + 全库唯一 → 自动更新路径。
/// 多份同哈希只生成候选提案，不猜哪条记录被移动（§5.3.6）。
fn coordinate_moves(
    tx: &rusqlite::Transaction<'_>,
    root_id: &str,
    new_hashes: &BTreeMap<String, (String, i64)>, // relative_path -> (sha256, size)
    consumed: &mut HashSet<String>,
    report: &mut DossierScanReport,
) -> anyhow::Result<()> {
    let now = db::now_local();
    let missing: Vec<(String, Option<String>)> = tx
        .prepare(
            "SELECT id, blob_sha256 FROM case_files
             WHERE root_id = ?1 AND deleted_at IS NULL AND path_state = 'missing'",
        )?
        .query_map(params![root_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (missing_id, missing_blob) in missing {
        let Some(blob) = missing_blob else { continue };
        // 全库唯一性：同一 blob 只能有一条 case_files 行。
        let blob_rows: i64 = tx.query_row(
            "SELECT COUNT(*) FROM case_files WHERE blob_sha256 = ?1 AND deleted_at IS NULL",
            params![blob],
            |row| row.get(0),
        )?;
        let on_disk: Vec<&String> = new_hashes
            .iter()
            .filter(|(_, (sha, _))| *sha == blob)
            .map(|(relative, _)| relative)
            .collect();
        if blob_rows == 1 && on_disk.len() == 1 {
            let relative = on_disk[0].clone();
            tx.execute(
                "UPDATE case_files SET relative_path = ?2, path_state = 'stable', scan_checked_at = ?3
                 WHERE id = ?1",
                params![missing_id, relative, now],
            )?;
            report.moves_resolved += 1;
            // 这条新路径已被既有行接管，不能再登记成第二个文件实例。
            consumed.insert(relative.clone());
            log::info!("dossier move auto-resolved: file={missing_id} -> {relative}");
        } else if !on_disk.is_empty() {
            let candidates: Vec<serde_json::Value> = on_disk
                .iter()
                .map(|relative| serde_json::json!({ "relativePath": relative, "sha256": blob }))
                .collect();
            tx.execute(
                "INSERT INTO dossier_proposals (id, kind, target_id, payload_json, evidence_json,
                   field_confidence_json, input_fingerprint, status, created_at, resolved_at)
                 VALUES (?1, 'move_candidate', ?2, ?3, ?4, ?5, ?6, 'pending', ?7, NULL)",
                params![
                    db::new_id(),
                    missing_id,
                    serde_json::json!({
                        "fileId": missing_id,
                        "sha256": blob,
                        "candidates": candidates,
                        "reason": "同哈希多份，不自动判定哪条记录被移动",
                    })
                    .to_string(),
                    serde_json::json!({ "basis": "full_scan_rehash" }).to_string(),
                    serde_json::json!({ "confidence": "multiple_candidates" }).to_string(),
                    blob,
                    now,
                ],
            )?;
            report.move_candidates += 1;
        }
    }
    Ok(())
}

/// §5.4：目录集合的 blob 集合指纹（自底向上汇总，Merkle 式）。
///
/// 只对直接成员的 `sha256:size` 与子目录指纹做集合哈希，因此同内容不同路径的
/// 两个目录会得到相同指纹，而"同哈希实例变化"与"集合增减"会分别改变指纹。
fn refresh_collection_fingerprints(
    tx: &rusqlite::Transaction<'_>,
    root_id: &str,
    dirs: &[String],
) -> anyhow::Result<usize> {
    if dirs.is_empty() {
        return Ok(0);
    }
    let now = db::now_local();
    // 自底向上：按路径深度倒序处理，保证子目录先算完。
    let mut ordered: Vec<&String> = dirs.iter().collect();
    ordered.sort_by(|a, b| b.matches('/').count().cmp(&a.matches('/').count()).then(b.cmp(a)));
    let mut touched = 0usize;
    for dir in ordered {
        let _collection_id = ensure_directory_collection(tx, root_id, dir, &now)?;
        let mut members: Vec<String> = tx
            .prepare(
                "SELECT COALESCE(blob_sha256, '') || ':' || COALESCE(file_size, -1)
                 FROM case_files WHERE root_id = ?1 AND deleted_at IS NULL
                   AND relative_path LIKE ?2 ESCAPE '\\'",
            )?
            .query_map(params![root_id, format!("{dir}/%")], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let child_dirs: Vec<String> = dirs
            .iter()
            .filter(|candidate| {
                candidate.len() > dir.len()
                    && candidate.starts_with(dir.as_str())
                    && candidate[dir.len()..].starts_with('/')
                    && !candidate[dir.len() + 1..].contains('/')
            })
            .cloned()
            .collect();
        for child in &child_dirs {
            let fingerprint: Option<String> = tx
                .query_row(
                    "SELECT json_extract(view_spec_json, '$.blobSetFingerprint')
                     FROM dossier_collections WHERE kind = 'directory' AND source_path = ?1",
                    params![child],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            if let Some(fingerprint) = fingerprint {
                members.push(format!("dir:{child}:{fingerprint}"));
            }
        }
        members.sort();
        members.dedup();
        let fingerprint = sha256_hex(members.join("\n").as_bytes());
        let total_bytes: i64 = tx.query_row(
            "SELECT COALESCE(SUM(file_size), 0) FROM case_files
             WHERE root_id = ?1 AND deleted_at IS NULL AND relative_path LIKE ?2 ESCAPE '\\'",
            params![root_id, format!("{dir}/%")],
            |row| row.get(0),
        )?;
        let member_count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM case_files
             WHERE root_id = ?1 AND deleted_at IS NULL AND relative_path LIKE ?2 ESCAPE '\\'",
            params![root_id, format!("{dir}/%")],
            |row| row.get(0),
        )?;
        tx.execute(
            "UPDATE dossier_collections SET view_spec_json = ?2, captured_at = ?3
             WHERE kind = 'directory' AND source_path = ?1",
            params![
                dir,
                serde_json::json!({
                    "blobSetFingerprint": fingerprint,
                    "memberCount": member_count,
                    "recursiveBytes": total_bytes,
                    "childDirectoryCount": child_dirs.len(),
                })
                .to_string(),
                now,
            ],
        )?;
        touched += 1;
    }
    Ok(touched)
}

/// M0.4 入口：扫描一个根。
///
/// `quick` 只用 size+mtime+inode 判断"是否需要重哈希"（§5.3.4：不能证明内容未变）；
/// `full` 才重算 SHA-256。两者都不写 NAS。
pub fn scan_root(
    conn: &Connection,
    root_id: &str,
    options: &DossierScanOptions,
) -> anyhow::Result<DossierScanReport> {
    let started = Instant::now();
    let root = super::roots::load_root_row(conn, root_id)?;
    let root_path = super::normalize_root_uri(&root.uri)?;
    let mode = match options.mode {
        DossierScanMode::Quick => "quick",
        DossierScanMode::Full => "full",
    };

    let mut report = DossierScanReport {
        root_id: root_id.to_string(),
        mode: mode.to_string(),
        ..Default::default()
    };
    if !root_path.is_dir() {
        // 根未挂载：离线不是删除（不变量 9）。把该根在库文件标 offline，不标 missing。
        let changed = conn.execute(
            "UPDATE case_files SET path_state = 'offline' WHERE root_id = ?1
               AND deleted_at IS NULL AND path_state NOT IN ('missing','hash_mismatch')",
            params![root_id],
        )?;
        report.inode_reliability = "not_available".to_string();
        report.inode_note = Some("根未挂载，未执行遍历".to_string());
        report.errors.push(format!("根未挂载或不可读: {}", root_path.display()));
        report.duration_ms = started.elapsed().as_millis();
        report.nas_writes = 0;
        log::warn!(
            "dossier scan skipped (root offline): root={root_id} rows_marked_offline={changed}"
        );
        return Ok(report);
    }

    let walk = walk_root(&root_path, options);
    report.scanned_files = walk.files.len();
    report.scanned_dirs = walk.dirs.len();
    report.excluded_dirs = walk.excluded_dirs;
    report.symlinks_skipped = walk.symlinks_skipped;
    report.unreadable = walk.unreadable;
    report.errors.extend(walk.errors.iter().take(50).cloned());
    let (inode_reliability, inode_note) = assess_inode_reliability(&walk.files);
    report.inode_reliability = inode_reliability.clone();
    report.inode_note = inode_note.clone();

    let existing = load_existing_rows(conn, root_id)?;
    let seen: HashSet<&str> = walk.files.iter().map(|file| file.relative.as_str()).collect();

    // 库内有、磁盘上没有 → missing（或 offline）。绝不删行、绝不删文件。
    let now = db::now_local();
    let mut marked_missing = 0usize;
    {
        let tx = conn.unchecked_transaction()?;
        for (relative, row) in &existing {
            if seen.contains(relative.as_str()) {
                continue;
            }
            if row.path_state == "missing" || row.path_state == "offline" {
                continue;
            }
            tx.execute(
                "UPDATE case_files SET path_state = 'missing', scan_checked_at = ?2 WHERE id = ?1",
                params![row.id, now],
            )?;
            marked_missing += 1;
        }
        tx.commit()?;
    }
    report.marked_missing = marked_missing;

    let full = matches!(options.mode, DossierScanMode::Full);
    let mut new_hashes: BTreeMap<String, (String, i64)> = BTreeMap::new();
    let mut consumed_by_move: HashSet<String> = HashSet::new();

    if full {
        // 预扫（只读）：先把新文件的哈希算出来，移动协调才能判断「同哈希」。
        // 必须赶在登记新行之前 —— 否则同一个字节会同时留下旧行（missing）和新行（unstable）。
        for file in &walk.files {
            if existing.contains_key(&file.relative) || is_staging_name(&file.relative) {
                continue;
            }
            if let Ok((sha, size)) = sha256_of_file(&file.absolute) {
                new_hashes.insert(file.relative.clone(), (sha, size));
            }
        }
        let tx = conn.unchecked_transaction()?;
        coordinate_moves(&tx, root_id, &new_hashes, &mut consumed_by_move, &mut report)?;
        tx.commit()?;
    }

    for batch in walk.files.chunks(IMPORT_BATCH_SIZE) {
        let tx = conn.unchecked_transaction()?;
        for file in batch {
            if consumed_by_move.contains(&file.relative) {
                continue;
            }
            let previous = existing.get(&file.relative);
            let unchanged = previous.is_some_and(|row| {
                row.scan_size == Some(file.size)
                    && row.scan_mtime_ms == Some(file.mtime_ms)
                    && (inode_reliability != "reliable" || row.scan_inode == file.inode)
            });

            let Some(row) = previous else {
                // 新文件：登记为 unstable。full 模式的哈希已在预扫阶段算过并用于移动协调，
                // 这里不重复读 92 GB 的字节，也不在稳定期前建 blob。
                register_unstable_file(&tx, root_id, &root.uri, &root.kind, file, &now)?;
                report.newly_registered += 1;
                continue;
            };

            // 暂存名（.tmp/.part/.crdownload）永不进入稳定期，也永不哈希（§5.3.3）。
            if is_staging_name(&file.relative) {
                tx.execute(
                    "UPDATE case_files SET scan_checked_at = ?2, scan_size = ?3,
                       scan_mtime_ms = ?4, scan_inode = ?5 WHERE id = ?1",
                    params![row.id, now, file.size, file.mtime_ms, file.inode],
                )?;
                if row.path_state == "unstable" {
                    report.staging_deferred += 1;
                }
                continue;
            }

            if !full {
                if unchanged {
                    if row.path_state == "unstable" {
                        // 连续两次观察一致 → 稳定期已过。quick 模式不算哈希，
                        // 内容身份仍未建立，故记 unknown 而不是假装已验证。
                        tx.execute(
                            "UPDATE case_files SET path_state = 'unknown', scan_checked_at = ?2,
                             scan_size = ?3, scan_mtime_ms = ?4, scan_inode = ?5 WHERE id = ?1",
                            params![row.id, now, file.size, file.mtime_ms, file.inode],
                        )?;
                        report.stabilized += 1;
                    } else {
                        tx.execute(
                            "UPDATE case_files SET scan_checked_at = ?2, scan_size = ?3,
                               scan_mtime_ms = ?4, scan_inode = ?5 WHERE id = ?1",
                            params![row.id, now, file.size, file.mtime_ms, file.inode],
                        )?;
                    }
                } else {
                    // size/mtime/inode 变了：quick 模式无法证明内容是否变化，
                    // 只能标 unstable 等一次 full 扫描（§5.3.4）。
                    tx.execute(
                        "UPDATE case_files SET path_state = 'unstable', scan_size = ?2,
                         scan_mtime_ms = ?3, scan_inode = ?4, scan_checked_at = ?5 WHERE id = ?1",
                        params![row.id, file.size, file.mtime_ms, file.inode, now],
                    )?;
                    report.needs_rehash += 1;
                }
                continue;
            }

            // full 模式：内容身份未建立、或 stat 变过，就必须重算哈希。
            let must_hash = !unchanged || row.path_state != "stable" || row.blob_sha256.is_none();
            if !must_hash {
                tx.execute(
                    "UPDATE case_files SET scan_checked_at = ?2, scan_size = ?3,
                       scan_mtime_ms = ?4, scan_inode = ?5 WHERE id = ?1",
                    params![row.id, now, file.size, file.mtime_ms, file.inode],
                )?;
                if let Some(sha) = row.blob_sha256.as_deref() {
                    tx.execute(
                        "UPDATE dossier_blobs SET last_verified_at = ?2
                         WHERE sha256 = ?1 AND last_verified_at IS NULL",
                        params![sha, now],
                    )?;
                }
                report.stabilized += 1;
                continue;
            }
            match sha256_of_file(&file.absolute) {
                Ok((sha, size)) => {
                    new_hashes.insert(file.relative.clone(), (sha.clone(), size));
                    match row.blob_sha256.as_deref() {
                        // 首次建立内容身份：这不是「内容变化」，不产生提案。
                        None => {
                            upsert_blob(&tx, &sha, size, &now)?;
                            tx.execute(
                                "UPDATE case_files SET blob_sha256 = ?2, file_size = ?3,
                                   path_state = 'stable', scan_checked_at = ?4, scan_size = ?5,
                                   scan_mtime_ms = ?6, scan_inode = ?7 WHERE id = ?1",
                                params![row.id, sha, size, now, file.size, file.mtime_ms, file.inode],
                            )?;
                            report.stabilized += 1;
                        }
                        // 内容一致：只刷新核验时间。
                        Some(existing) if existing == sha => {
                            tx.execute(
                                "UPDATE dossier_blobs SET last_verified_at = ?2
                                 WHERE sha256 = ?1 AND last_verified_at IS NULL",
                                params![existing, now],
                            )?;
                            tx.execute(
                                "UPDATE case_files SET path_state = 'stable', file_size = ?2,
                                   scan_checked_at = ?3, scan_size = ?4, scan_mtime_ms = ?5,
                                   scan_inode = ?6 WHERE id = ?1",
                                params![row.id, size, now, file.size, file.mtime_ms, file.inode],
                            )?;
                            if row.path_state != "stable" {
                                report.stabilized += 1;
                            }
                        }
                        // 内容真的变了：保留旧 blob、建新 blob、换指针、留提案。
                        Some(existing) => {
                            upsert_blob(&tx, &sha, size, &now)?;
                            repoint_blob(
                                &tx,
                                &row.id,
                                Some(existing),
                                &sha,
                                size,
                                &now,
                            )?;
                            report.content_changed += 1;
                            report.proposals_created += 1;
                        }
                    }
                }
                Err(error) => {
                    report.errors.push(format!("哈希失败 {}: {error}", file.relative));
                    report.unreadable += 1;
                }
            }
        }
        refresh_collection_fingerprints(&tx, root_id, &walk.dirs)?;
        tx.commit()?;
    }

    report.collections_touched = walk.dirs.len();
    report.duration_ms = started.elapsed().as_millis();
    report.nas_writes = 0;

    // 把 inode 可信度写回根记录，后续里程碑不必重新探测。
    let capabilities = serde_json::json!({
        "inodeReliability": report.inode_reliability,
        "inodeNote": report.inode_note,
        "lastScanMode": report.mode,
        "lastScanAt": db::now_local(),
    });
    conn.execute(
        "UPDATE dossier_roots SET capabilities_json = json_patch(
             COALESCE(capabilities_json, '{}'), ?2), updated_at = ?3 WHERE id = ?1",
        params![root_id, capabilities.to_string(), db::now_local()],
    )?;

    log::info!(
        "dossier scan finished: root={root_id} mode={mode} files={} new={} stabilized={} missing={} inode={}",
        report.scanned_files,
        report.newly_registered,
        report.stabilized,
        report.marked_missing,
        report.inode_reliability
    );
    emit_changed(serde_json::json!({
        "kind": "scan_finished",
        "rootId": root_id,
        "mode": report.mode,
        "newlyRegistered": report.newly_registered,
        "stabilized": report.stabilized,
        "markedMissing": report.marked_missing,
    }));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::run_migrations;
    use std::collections::BTreeMap;
    use std::time::SystemTime;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn, 0).unwrap();
        conn
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn sha256_of(bytes: &[u8]) -> String {
        sha256_hex(bytes)
    }

    /// 造一条 manifest 行。字段名与 `.卷宗控制/manifest.jsonl` 一致（§14.2）。
    fn manifest_line(relative: &str, bytes: &[u8], sha_override: Option<&str>) -> String {
        serde_json::json!({
            "path": relative,
            "size": bytes.len() as i64,
            "sha256": sha_override.unwrap_or(&sha256_of(bytes)),
            "original_path": if relative.contains("renamed") {
                Some(format!("{relative}.原名.pdf"))
            } else {
                None::<String>
            },
            "document_family": if relative.ends_with("001.pdf") {
                Some("委托材料")
            } else {
                None
            },
            "version": None::<&str>,
            "role": None::<&str>,
            "filing_status": if relative.ends_with("001.pdf") { Some("未核实") } else { None },
        })
        .to_string()
    }

    /// 记录目录树里每个条目的 mtime + size + inode，用于证明「没有产生任何写入」。
    fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, (SystemTime, u64, u64)> {
        let mut out = BTreeMap::new();
        fn visit(dir: &Path, out: &mut BTreeMap<PathBuf, (SystemTime, u64, u64)>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(metadata) = std::fs::symlink_metadata(&path) else { continue };
                let mtime = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                let inode = {
                    use std::os::unix::fs::MetadataExt;
                    metadata.ino()
                };
                out.insert(path.clone(), (mtime, metadata.len(), inode));
                if metadata.is_dir() {
                    visit(&path, out);
                }
            }
        }
        let metadata = std::fs::symlink_metadata(root).unwrap();
        let mtime = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let inode = {
            use std::os::unix::fs::MetadataExt;
            metadata.ino()
        };
        out.insert(root.to_path_buf(), (mtime, metadata.len(), inode));
        visit(root, &mut out);
        out
    }

    fn assert_no_writes(before: &BTreeMap<PathBuf, (SystemTime, u64, u64)>, root: &Path) {
        let after = snapshot_tree(root);
        for (path, state) in before {
            let now = after.get(path).unwrap_or_else(|| panic!("条目消失: {}", path.display()));
            assert_eq!(state.0, now.0, "mtime 被改动: {}", path.display());
            assert_eq!(state.1, now.1, "size 被改动: {}", path.display());
            assert_eq!(state.2, now.2, "inode 被改动: {}", path.display());
        }
        assert_eq!(before.len(), after.len(), "条目数量变化（有新增或删除）");
    }

    fn register(conn: &Connection, dir: &Path, kind: &str, policy: &str) -> DossierRootLite {
        let root = crate::dossier::roots::register_root(
            conn,
            &dir.to_string_lossy(),
            kind,
            policy,
        )
        .unwrap();
        DossierRootLite { id: root.id, uri: root.uri }
    }

    struct DossierRootLite {
        id: String,
        uri: String,
    }

    fn path_state_of(conn: &Connection, root_id: &str, relative: &str) -> String {
        conn.query_row(
            "SELECT path_state FROM case_files WHERE root_id = ?1 AND relative_path = ?2",
            params![root_id, relative],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn blob_of(conn: &Connection, root_id: &str, relative: &str) -> Option<String> {
        conn.query_row(
            "SELECT blob_sha256 FROM case_files WHERE root_id = ?1 AND relative_path = ?2",
            params![root_id, relative],
            |row| row.get(0),
        )
        .unwrap()
    }

    // ── M0.3 ─────────────────────────────────────────────────────────────────

    #[test]
    fn manifest_import_registers_metadata_without_touching_the_nas() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let a = b"contract-a".to_vec();
        let b = b"contract-b".to_vec();
        let c = vec![7u8; 4096];
        write_file(&root_path.join("甲案/001.pdf"), &a);
        write_file(&root_path.join("甲案/002.pdf"), &b);
        write_file(&root_path.join("乙案/子目录/003.bin"), &c);
        let control = root_path.join(".卷宗控制");
        std::fs::create_dir_all(&control).unwrap();
        let manifest = control.join("manifest.jsonl");
        let lines = [
            manifest_line("甲案/001.pdf", &a, None),
            manifest_line("甲案/002.pdf", &b, None),
            manifest_line("乙案/子目录/003.bin", &c, None),
        ]
        .join("\n");
        std::fs::write(&manifest, format!("{lines}\n")).unwrap();

        let before = snapshot_tree(root_path);
        let conn = conn();
        let root = register(&conn, root_path, "protected", "readonly");
        let report = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();

        assert_eq!(report.expected, 3);
        assert_eq!(report.imported, 3);
        assert_eq!(report.blobs_created, 3);
        assert_eq!(report.rejected, 0);
        assert_eq!(report.nas_writes, 0, "M0 硬退出条件：不得对 NAS 产生任何写入");
        assert!(report.missing_in_db.is_empty(), "{:?}", report.missing_in_db);
        assert!(report.extra_in_db.is_empty(), "{:?}", report.extra_in_db);
        // 3 条样本下 5% 抽检可能一条都不中；比例本身的保证由
        // spot_check_is_deterministic_and_lands_near_five_percent 单独验证。
        assert!(report.spot_checked <= report.expected, "抽检数不得超过条目数");
        assert_eq!(report.mismatched, 0);
        assert!(report.manifest_sha256.is_some());

        // 只读证据：mtime / size / inode / 条目数全部不变。
        assert_no_writes(&before, root_path);

        // 三条都落库，控制目录自身不是案卷材料。
        let files: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM case_files WHERE root_id = ?1",
                params![root.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(files, 3);
        let control_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM case_files WHERE relative_path LIKE '.卷宗控制/%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(control_rows, 0, "控制文件不得进入案卷库");

        // 未抽检的条目 hash 只是 manifest 的说法，不得宣称已验证。
        for relative in ["甲案/001.pdf", "甲案/002.pdf", "乙案/子目录/003.bin"] {
            let state = path_state_of(&conn, &root.id, relative);
            assert!(state == "unknown" || state == "stable", "{relative} -> {state}");
        }
        // 目录集合（§5.4）已建立并带 blob 集合指纹。
        let collections: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_collections WHERE kind = 'directory'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(collections, 3, "甲案 / 乙案 / 乙案/子目录 各一个目录集合（父集合一并建立）");
        // 集合指纹在扫描时才算（§5.4「扫描时对目录递归内容计算」），导入只建集合与成员。
        let fingerprint: Option<String> = conn
            .query_row(
                "SELECT json_extract(view_spec_json, '$.blobSetFingerprint')
                 FROM dossier_collections WHERE source_path = '甲案'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(fingerprint.is_none(), "导入阶段不得假装已经算过指纹");
        let members: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_collection_items i
                 JOIN dossier_collections c ON c.id = i.collection_id
                 WHERE c.source_path = '甲案'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(members, 2, "甲案 集合应含 001/002 两个成员");

        // §14.2：manifest 的非空候选字段按原文导入为观察记录，空值不补猜。
        let observations: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_field_observations
                 WHERE source_type = 'manifest' AND field IN
                   ('document_family','version','role','filing_status')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(observations, 2, "001.pdf 的 document_family 与 filing_status");
        let _ = root.uri;
    }

    #[test]
    fn manifest_import_is_idempotent_and_reconciles_both_ways() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let a = b"alpha".to_vec();
        let b = b"beta".to_vec();
        write_file(&root_path.join("甲案/001.pdf"), &a);
        write_file(&root_path.join("甲案/002.pdf"), &b);
        let manifest = root_path.join("manifest.jsonl");
        std::fs::write(
            &manifest,
            format!(
                "{}\n{}\n",
                manifest_line("甲案/001.pdf", &a, None),
                manifest_line("甲案/002.pdf", &b, None)
            ),
        )
        .unwrap();

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");
        let first = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(first.imported, 2);

        let second = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(second.imported, 0, "重复导入不得新建行");
        assert_eq!(second.skipped_existing, 2);
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files WHERE root_id = ?1", params![root.id], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2);

        // 磁盘上多出一个 manifest 里没有的文件：扫描前它不进库，所以对账不报「多余」。
        write_file(&root_path.join("甲案/003.pdf"), b"gamma");
        let scanned = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert!(scanned.extra_in_db.is_empty(), "{:?}", scanned.extra_in_db);
        assert!(scanned.missing_in_db.is_empty());
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files WHERE root_id = ?1", params![root.id], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2, "未扫描的磁盘文件不会被凭空登记");

        // 库内已有、manifest 里没有 → 多余清单必须报出来。
        std::fs::write(
            &manifest,
            format!(
                "{}\n{}\n{}\n",
                manifest_line("甲案/001.pdf", &a, None),
                manifest_line("甲案/002.pdf", &b, None),
                manifest_line("甲案/003.pdf", b"gamma", None)
            ),
        )
        .unwrap();
        let grown = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(grown.imported, 1);
        assert!(grown.extra_in_db.is_empty(), "{:?}", grown.extra_in_db);

        std::fs::write(
            &manifest,
            format!(
                "{}\n{}\n",
                manifest_line("甲案/001.pdf", &a, None),
                manifest_line("甲案/002.pdf", &b, None)
            ),
        )
        .unwrap();
        let extra = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(extra.extra_in_db, vec!["甲案/003.pdf".to_string()]);
        assert!(extra.missing_in_db.is_empty());

        // 「缺失」= manifest 有而库内无。导入会为每条 manifest 记录建行，
        // 所以正常情况下缺失恒为 0；真正会缺的是「导入时就被拒绝」的记录。
        // 这里用一条越出根的绝对路径制造拒绝，验证它进 rejected 而不是静默消失。
        std::fs::write(
            &manifest,
            format!(
                "{}\n{}\n{}\n",
                manifest_line("甲案/001.pdf", &a, None),
                manifest_line("甲案/002.pdf", &b, None),
                manifest_line("/etc/passwd", b"root", None)
            ),
        )
        .unwrap();
        let rejected = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(rejected.rejected, 1, "越出根的路径必须被拒绝并计数");
        assert!(
            rejected.mismatches.iter().any(|item| item.reason.contains("路径不在根内")),
            "{:?}",
            rejected.mismatches
        );
        // 003 上一轮已入 manifest 并落库，这一轮从 manifest 里消失 → 报「多余」。
        assert_eq!(rejected.extra_in_db, vec!["甲案/003.pdf".to_string()]);
        // 缺失：导入会为每条 manifest 记录建行，故正常情况下恒为空。
        assert!(rejected.missing_in_db.is_empty(), "{:?}", rejected.missing_in_db);
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files WHERE root_id = ?1", params![root.id], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 3, "被拒绝的 /etc/passwd 不得落库（001/002/003 三轮累计）");
    }

    // ── C-6：导入必须建 triage 行，否则条目在资料库视图里不可见 ──────────────────

    fn intake_rows(conn: &Connection, root_id: &str) -> Vec<(String, String, Option<String>)> {
        conn.prepare(
            "SELECT f.relative_path, i.source_kind, i.resolution
             FROM dossier_intake i JOIN case_files f ON f.id = i.file_id
             WHERE f.root_id = ?1 ORDER BY f.relative_path",
        )
        .unwrap()
        .query_map(params![root_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    }

    fn write_manifest(root_path: &Path, lines: &[String]) -> std::path::PathBuf {
        let control = root_path.join(".卷宗控制");
        std::fs::create_dir_all(&control).unwrap();
        let manifest = control.join("manifest.jsonl");
        std::fs::write(&manifest, format!("{}\n", lines.join("\n"))).unwrap();
        manifest
    }

    #[test]
    fn manifest_import_creates_an_intake_row_for_every_record() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let a = b"contract-a".to_vec();
        let b = b"contract-b".to_vec();
        write_file(&root_path.join("甲案/001.pdf"), &a);
        write_file(&root_path.join("甲案/002.pdf"), &b);
        let manifest = write_manifest(
            root_path,
            &[
                manifest_line("甲案/001.pdf", &a, None),
                manifest_line("甲案/002.pdf", &b, None),
            ],
        );

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");
        let report = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(report.expected, 2);
        assert_eq!(report.imported, 2);

        // C-6：导入的每条记录都要有一条 resolution 为空的 triage 行。
        // 没有这一行，待归类视图（读 dossier_intake）对它们是 0 命中。
        let rows = intake_rows(&conn, &root.id);
        assert_eq!(rows.len(), 2, "{rows:?}");
        for (relative, source_kind, resolution) in &rows {
            assert_eq!(resolution.as_deref(), None, "{relative} 的归属必须留空");
            assert_eq!(source_kind, "registered_dir", "{relative} 的来源由根种类决定");
        }
        assert_eq!(rows[0].0, "甲案/001.pdf");
        assert_eq!(rows[1].0, "甲案/002.pdf");

        // 「待归类」视图的判据（build_library_views 的同一条 SQL）现在能命中。
        let pending: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_intake i JOIN case_files f ON f.id = i.file_id
                 WHERE f.deleted_at IS NULL AND (i.resolution IS NULL OR i.resolution = 'unclassified')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 2);
    }

    #[test]
    fn manifest_import_is_idempotent_about_intake_rows() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let a = b"contract-a".to_vec();
        write_file(&root_path.join("甲案/001.pdf"), &a);
        let manifest = write_manifest(root_path, &[manifest_line("甲案/001.pdf", &a, None)]);

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");
        import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(intake_rows(&conn, &root.id).len(), 1, "重复导入不得产生第二条 triage 行");

        // 分批续跑同样不得重复：游标只决定处理哪些，不决定是否再建一行。
        // 游标之后没有记录，本轮什么都不处理，triage 行数不变。
        let cursor = Some("甲案/001.pdf".to_string());
        let resumed = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), cursor).unwrap();
        assert_eq!(resumed.imported, 0, "游标之后没有记录");
        assert_eq!(resumed.skipped_existing, 0);
        assert_eq!(intake_rows(&conn, &root.id).len(), 1);
    }

    #[test]
    fn scan_then_import_keeps_exactly_one_intake_row() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let a = b"contract-a".to_vec();
        let bytes = root_path.join("甲案/001.pdf");
        std::fs::create_dir_all(bytes.parent().unwrap()).unwrap();
        std::fs::write(&bytes, &a).unwrap();

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");

        // 先扫描（建 case_files + intake 行，path_state='unstable'，无 blob 指针）。
        let first = scan_root(&conn, &root.id, &quick()).unwrap();
        assert_eq!(first.newly_registered, 1);
        let after_scan = intake_rows(&conn, &root.id);
        assert_eq!(after_scan.len(), 1);
        assert_eq!(after_scan[0].2, None);

        // 同一路径再被 manifest 导入：不得出现第二条 triage 行，
        // 也不得把已有行的 resolution 覆盖掉（人工可能已经裁过）。
        let manifest = write_manifest(root_path, &[manifest_line("甲案/001.pdf", &a, None)]);
        import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(intake_rows(&conn, &root.id).len(), 1, "扫描 + 导入只应有一条 triage 行");
        // 扫描登记的哈希空缺由 manifest 补齐（未知→已知，不是覆盖已知）。
        let blob = blob_of(&conn, &root.id, "甲案/001.pdf");
        assert_eq!(blob.as_deref(), Some(sha256_of(&a).as_str()));
    }

    #[test]
    fn import_of_a_hash_mismatched_record_still_lands_in_intake() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let bytes = [b'x'; 32];
        // 找一个会被 5% 确定性抽检命中的路径，保证这条不一致一定被发现
        // （与 manifest_import_flags_mismatch_without_adopting_the_external_hash 同法）。
        let mut target = String::new();
        for index in 0..500 {
            let candidate = format!("甲案/{index:03}.pdf");
            if deterministic_spot_check(&candidate, DEFAULT_SPOT_CHECK_RATE) {
                target = candidate;
                break;
            }
        }
        assert!(!target.is_empty(), "500 个候选内必然有命中");
        write_file(&root_path.join(&target), &bytes);
        let manifest = write_manifest(
            root_path,
            &[manifest_line(&target, &bytes, Some(&"0".repeat(64)))],
        );

        let conn = conn();
        let root = register(&conn, root_path, "protected", "readonly");
        let report = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(report.mismatched, 1, "构造的哈希必须被抽检判为不一致");
        assert_eq!(path_state_of(&conn, &root.id, &target), "hash_mismatch");

        // 哈希不一致的条目同样要在待归类里可见：归属仍是未知，
        // 「哈希不一致」视图只说明内容身份有问题，不说明它归哪个案。
        let rows = intake_rows(&conn, &root.id);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].0, target);
        assert_eq!(rows[0].2, None);
    }

    #[test]
    fn intake_source_kind_follows_the_root_kind() {
        for (kind, expected) in [
            ("registered", "registered_dir"),
            ("managed", "managed_dir"),
            ("intake", "intake_root"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root_path = dir.path();
            let a = b"contract-a".to_vec();
            write_file(&root_path.join("甲案/001.pdf"), &a);
            let manifest = write_manifest(root_path, &[manifest_line("甲案/001.pdf", &a, None)]);
            let conn = conn();
            let root = register(&conn, root_path, kind, "readonly");
            import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
            let rows = intake_rows(&conn, &root.id);
            assert_eq!(rows.len(), 1, "{kind}");
            assert_eq!(rows[0].1, expected, "根 {kind} 的 source_kind");
        }
    }

    #[test]
    fn manifest_import_flags_mismatch_without_adopting_the_external_hash() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let bytes = b"real-content".to_vec();
        // 找一个会被 5% 抽检命中的路径，保证这条不一致一定被发现。
        let mut target = String::new();
        for index in 0..500 {
            let candidate = format!("甲案/{index:03}.pdf");
            if deterministic_spot_check(&candidate, DEFAULT_SPOT_CHECK_RATE) {
                target = candidate;
                break;
            }
        }
        assert!(!target.is_empty(), "500 个候选内必然有命中");
        write_file(&root_path.join(&target), &bytes);
        let manifest = root_path.join("manifest.jsonl");
        let wrong = "0".repeat(64);
        std::fs::write(
            &manifest,
            format!("{}\n", manifest_line(&target, &bytes, Some(&wrong))),
        )
        .unwrap();

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");
        let report = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();

        assert_eq!(report.mismatched, 1);
        assert_eq!(report.mismatches.len(), 1);
        assert_eq!(report.mismatches[0].reason, "sha256 不一致");
        assert_eq!(path_state_of(&conn, &root.id, &target), "hash_mismatch");
        // 关键：不静默采用外部哈希。
        assert_eq!(blob_of(&conn, &root.id, &target), None, "不得把错的哈希写成指针");
        let phantom: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_blobs WHERE sha256 = ?1",
                params![wrong],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(phantom, 0, "不得为未采信的哈希建 blob");
        // 两侧证据都保留。
        let file_id: String = conn
            .query_row(
                "SELECT id FROM case_files WHERE root_id = ?1 AND relative_path = ?2",
                params![root.id, target],
                |row| row.get(0),
            )
            .unwrap();
        let claimed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_field_observations
                 WHERE file_id = ?1 AND field = 'manifest_sha256' AND status = 'conflicted'",
                params![file_id],
                |row| row.get(0),
            )
            .unwrap();
        let measured: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_field_observations
                 WHERE file_id = ?1 AND field = 'measured_sha256' AND status = 'current'",
                params![file_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(claimed, 1);
        assert_eq!(measured, 1);
    }

    #[test]
    fn manifest_import_resumes_from_a_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        let bytes = [b'x'; 32];
        let mut names = Vec::new();
        for index in 0..6 {
            let name = format!("甲案/{index:03}.pdf");
            write_file(&root_path.join(&name), &bytes);
            names.push(name);
        }
        let manifest = root_path.join("manifest.jsonl");
        std::fs::write(
            &manifest,
            names
                .iter()
                .map(|name| manifest_line(name, &bytes, None))
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");
        let cursor = "甲案/002.pdf".to_string();
        let partial = import_manifest(
            &conn,
            &root.id,
            &manifest.to_string_lossy(),
            Some(cursor.clone()),
        )
        .unwrap();
        assert_eq!(partial.imported, 3, "只导入游标之后的 003/004/005");
        assert_eq!(partial.next_cursor.as_deref(), Some("甲案/005.pdf"));
        // 局部导入的两份清单都必须是干净的：游标之前的三条既不是「缺失」（还没轮到），
        // 也不是「多余」（整份 manifest 里有它们）。拿窗口当基准会把已导入批次误报成多余。
        assert!(partial.extra_in_db.is_empty(), "{:?}", partial.extra_in_db);
        assert!(partial.missing_in_db.is_empty(), "{:?}", partial.missing_in_db);

        // 续跑：不带游标重跑，前面三条应走幂等跳过而不是重复建行。
        let resumed = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
        assert_eq!(resumed.imported, 3);
        assert_eq!(resumed.skipped_existing, 3);
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files WHERE root_id = ?1", params![root.id], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 6, "续跑后总数正确且无重复");
        assert!(resumed.missing_in_db.is_empty());
        assert!(resumed.extra_in_db.is_empty());
    }

    #[test]
    fn spot_check_is_deterministic_and_lands_near_five_percent() {
        // 同一路径每次都必须得到同一结论（续跑不会换成另一批抽检对象）。
        for index in 0..200 {
            let path = format!("甲案/{index:03}.pdf");
            assert_eq!(
                deterministic_spot_check(&path, DEFAULT_SPOT_CHECK_RATE),
                deterministic_spot_check(&path, DEFAULT_SPOT_CHECK_RATE)
            );
        }
        let hits = (0..2000)
            .filter(|index| deterministic_spot_check(&format!("甲案/{index:05}.pdf"), DEFAULT_SPOT_CHECK_RATE))
            .count();
        assert!(
            (40..=160).contains(&hits),
            "抽样比例应接近 5%，实际 {hits}/2000"
        );
    }

    // ── M0.4 扫描 ─────────────────────────────────────────────────────────────

    fn quick() -> DossierScanOptions {
        DossierScanOptions { mode: DossierScanMode::Quick, excluded_dirs: None, sub_path: None }
    }

    fn full() -> DossierScanOptions {
        DossierScanOptions { mode: DossierScanMode::Full, excluded_dirs: None, sub_path: None }
    }

    fn states(conn: &Connection, root_id: &str) -> BTreeMap<String, String> {
        conn.prepare(
            "SELECT relative_path, path_state FROM case_files
             WHERE root_id = ?1 AND deleted_at IS NULL ORDER BY relative_path",
        )
        .unwrap()
        .query_map(params![root_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        .unwrap()
    }

    fn intake_count(conn: &Connection, root_id: &str) -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM dossier_intake i JOIN case_files f ON f.id = i.file_id
             WHERE f.root_id = ?1 AND f.deleted_at IS NULL",
            params![root_id],
            |row| row.get(0),
        )
        .unwrap()
    }

    /// M0.4 完成判据的核心场景：新建 / 修改 / 移动 / 删除 / symlink / 暂存文件。
    #[test]
    fn scan_registers_unstable_files_and_stabilizes_them() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        std::fs::create_dir_all(root_path.join("甲案")).unwrap();
        std::fs::create_dir_all(root_path.join("下载")).unwrap();
        write_file(&root_path.join("甲案/001.pdf"), b"one");
        write_file(&root_path.join("甲案/002.pdf"), b"two");
        write_file(&root_path.join("下载/003.pdf.tmp"), b"partial");
        std::os::unix::fs::symlink(root_path.join("甲案/001.pdf"), root_path.join("甲案/link.pdf"))
            .unwrap();

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");

        // 第一次 quick 扫描：新文件一律登记为 unstable，symlink 跳过，暂存名不进入稳定期。
        let before = snapshot_tree(root_path);
        let first = scan_root(&conn, &root.id, &quick()).unwrap();
        assert_eq!(first.mode, "quick");
        assert_eq!(first.newly_registered, 3, "001/002/003.pdf.tmp 三个真实文件");
        assert_eq!(first.symlinks_skipped, 1, "不跟随 symlink");
        assert_eq!(first.scanned_dirs, 2);
        assert_eq!(first.nas_writes, 0, "M0 硬退出条件：扫描不得写 NAS");
        assert_no_writes(&before, root_path);

        let map = states(&conn, &root.id);
        assert_eq!(map.len(), 3, "symlink 不入库");
        assert_eq!(map["甲案/001.pdf"], "unstable");
        assert_eq!(map["下载/003.pdf.tmp"], "unstable");
        // 登记即建 triage 行：M0.5 的待归类默认视图才看得见刚丢进来的文件。
        assert_eq!(intake_count(&conn, &root.id), 3);
        // quick 模式不算哈希。
        assert!(blob_of(&conn, &root.id, "甲案/001.pdf").is_none());

        // 第二次 quick 扫描：连续两次 size/mtime/inode 不变 → 稳定期已过。
        let second = scan_root(&conn, &root.id, &quick()).unwrap();
        assert_eq!(second.newly_registered, 0);
        assert_eq!(second.stabilized, 2, "001/002 稳定；003.pdf.tmp 是暂存名");
        assert_eq!(second.staging_deferred, 1);
        let map = states(&conn, &root.id);
        assert_eq!(map["甲案/001.pdf"], "unknown", "quick 模式只证明 settled，不证明内容身份");
        assert_eq!(map["下载/003.pdf.tmp"], "unstable", "暂存名永不进入稳定期");
        assert_no_writes(&before, root_path);

        // full 扫描：此刻才算哈希、才建 blob。
        let third = scan_root(&conn, &root.id, &full()).unwrap();
        assert_eq!(third.stabilized, 2);
        let map = states(&conn, &root.id);
        assert_eq!(map["甲案/001.pdf"], "stable");
        assert_eq!(map["甲案/002.pdf"], "stable");
        assert_eq!(map["下载/003.pdf.tmp"], "unstable");
        assert_eq!(
            blob_of(&conn, &root.id, "甲案/001.pdf").as_deref(),
            Some(sha256_of(b"one").as_str())
        );
        let verified: Option<String> = conn
            .query_row(
                "SELECT last_verified_at FROM dossier_blobs WHERE sha256 = ?1",
                params![sha256_of(b"one")],
                |row| row.get(0),
            )
            .unwrap();
        assert!(verified.is_some(), "我们亲自算过的哈希必须记 last_verified_at");
        assert_no_writes(&before, root_path);
    }

    #[test]
    fn scan_detects_content_change_missing_and_resolves_a_unique_move() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        std::fs::create_dir_all(root_path.join("甲案")).unwrap();
        std::fs::create_dir_all(root_path.join("乙案")).unwrap();
        write_file(&root_path.join("甲案/001.pdf"), b"original");
        write_file(&root_path.join("甲案/002.pdf"), b"keep");
        write_file(&root_path.join("甲案/003.pdf"), b"will-move");

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");
        // 先跑一次 full 让三个文件都有 blob 指针。
        scan_root(&conn, &root.id, &full()).unwrap();
        scan_root(&conn, &root.id, &full()).unwrap();
        assert_eq!(states(&conn, &root.id)["甲案/001.pdf"], "stable");

        // 修改：内容变了，size 也变。
        write_file(&root_path.join("甲案/001.pdf"), b"original-plus-more-bytes");
        // 移动：同卷 rename。
        std::fs::rename(
            root_path.join("甲案/003.pdf"),
            root_path.join("乙案/003-renamed.pdf"),
        )
        .unwrap();
        // 删除。
        std::fs::remove_file(root_path.join("甲案/002.pdf")).unwrap();

        // 快照放在测试自己的改动之后：要证明的是「扫描本身」不写 NAS。
        let before = snapshot_tree(root_path);
        let report = scan_root(&conn, &root.id, &full()).unwrap();
        assert_eq!(report.content_changed, 1, "001 内容变化应换 blob 指针");
        assert_eq!(report.moves_resolved, 1, "003 同哈希唯一 → 自动更新路径");
        // 002 与 003 的旧路径都先被观察到缺失；003 随后由移动协调改到新路径。
        assert_eq!(report.marked_missing, 2, "002/003 旧路径都曾缺失");
        assert_eq!(report.nas_writes, 0);

        let map = states(&conn, &root.id);
        assert_eq!(map["甲案/001.pdf"], "stable");
        assert_eq!(map["乙案/003-renamed.pdf"], "stable", "移动后路径已更新");
        assert_eq!(map["甲案/002.pdf"], "missing", "缺失不是删除，行必须留着");
        assert!(!map.contains_key("甲案/003.pdf"), "旧路径不再单独占一行");

        // 旧 blob 保留（§5.3.5：不能用旧 OCR 冒充新内容），新 blob 新建。
        assert_eq!(
            blob_of(&conn, &root.id, "甲案/001.pdf").as_deref(),
            Some(sha256_of(b"original-plus-more-bytes").as_str())
        );
        let old_blob_kept: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_blobs WHERE sha256 = ?1",
                params![sha256_of(b"original")],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(old_blob_kept, 1, "旧 blob 不得删除");
        // 内容变化产生一条待处理提案（新处理任务）。
        let proposals: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_proposals
                 WHERE kind = 'content_changed' AND status = 'pending'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(proposals, 1);

        // 删除的行仍在库里，只是状态是 missing。
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files WHERE root_id = ?1", params![root.id], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 3, "删除文件不删库内行");
        assert_no_writes(&before, root_path);
    }

    #[test]
    fn scan_ambiguous_move_only_generates_a_candidate_proposal() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        std::fs::create_dir_all(root_path.join("甲案")).unwrap();
        std::fs::create_dir_all(root_path.join("备份")).unwrap();
        write_file(&root_path.join("甲案/001.pdf"), b"same-bytes");
        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");
        scan_root(&conn, &root.id, &full()).unwrap();
        scan_root(&conn, &root.id, &full()).unwrap();

        // 把 001 移走，同时在另一个目录放一份**同样字节**的新文件 → 两份同哈希。
        std::fs::rename(
            root_path.join("甲案/001.pdf"),
            root_path.join("甲案/001-moved.pdf"),
        )
        .unwrap();
        write_file(&root_path.join("备份/001-copy.pdf"), b"same-bytes");

        let report = scan_root(&conn, &root.id, &full()).unwrap();
        assert_eq!(report.moves_resolved, 0, "多份同哈希不得自动判定谁被移动了");
        assert_eq!(report.move_candidates, 1, "必须生成候选提案");
        let payload: String = conn
            .query_row(
                "SELECT payload_json FROM dossier_proposals
                 WHERE kind = 'move_candidate' AND status = 'pending' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
        let candidates = value["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 2, "两个候选必须并列存入，不得只留一个");
        // 原行仍是 missing，没有被偷偷改路径。
        assert_eq!(states(&conn, &root.id)["甲案/001.pdf"], "missing");
    }

    #[test]
    fn scan_offline_root_marks_offline_not_missing() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path().to_path_buf();
        std::fs::create_dir_all(root_path.join("甲案")).unwrap();
        write_file(&root_path.join("甲案/001.pdf"), b"one");
        let conn = conn();
        let root = register(&conn, &root_path, "registered", "readonly");
        scan_root(&conn, &root.id, &full()).unwrap();
        scan_root(&conn, &root.id, &full()).unwrap();
        assert_eq!(states(&conn, &root.id)["甲案/001.pdf"], "stable");

        // 卸载：把目录挪走，让根变成 unmounted。
        let stash = root_path.parent().unwrap().join("casy-dossier-stash-root");
        let _ = std::fs::remove_dir_all(&stash);
        std::fs::rename(&root_path, &stash).unwrap();
        let report = scan_root(&conn, &root.id, &quick()).unwrap();
        assert_eq!(report.scanned_files, 0);
        assert_eq!(report.inode_reliability, "not_available");
        // 不变量 9：离线不是删除。
        assert_eq!(states(&conn, &root.id)["甲案/001.pdf"], "offline");
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files WHERE root_id = ?1", params![root.id], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1, "离线不得清空库内文件");
        let _ = std::fs::rename(&stash, &root_path);
    }

    #[test]
    fn scan_sub_path_limits_the_walk_and_collections_carry_a_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path();
        std::fs::create_dir_all(root_path.join("甲案/子目录")).unwrap();
        std::fs::create_dir_all(root_path.join("乙案")).unwrap();
        write_file(&root_path.join("甲案/子目录/001.pdf"), b"one");
        write_file(&root_path.join("乙案/002.pdf"), b"two");

        let conn = conn();
        let root = register(&conn, root_path, "registered", "readonly");
        let report = scan_root(
            &conn,
            &root.id,
            &DossierScanOptions {
                mode: DossierScanMode::Full,
                excluded_dirs: None,
                sub_path: Some("甲案".to_string()),
            },
        )
        .unwrap();
        assert_eq!(report.scanned_files, 1, "只扫甲案子树");
        // 起始目录自身不算「发现」的目录，只算它下面的子目录。
        assert_eq!(report.scanned_dirs, 1, "甲案/子目录");
        scan_root(&conn, &root.id, &full()).unwrap();

        // §5.4：目录带 blob 集合指纹，成员数与递归字节数一并记录。
        let spec: String = conn
            .query_row(
                "SELECT view_spec_json FROM dossier_collections WHERE source_path = '甲案/子目录'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&spec).unwrap();
        assert!(value["blobSetFingerprint"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(value["memberCount"], 1);
        assert_eq!(value["recursiveBytes"], 3);
        // 父目录指纹覆盖子目录。
        let parent_spec: String = conn
            .query_row(
                "SELECT view_spec_json FROM dossier_collections WHERE source_path = '甲案'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            serde_json::from_str::<serde_json::Value>(&parent_spec).unwrap()["childDirectoryCount"] == 1
        );
        // inode 可信度写回根记录，后续里程碑不必重新探测。
        let reliability: Option<String> = conn
            .query_row(
                "SELECT json_extract(capabilities_json, '$.inodeReliability')
                 FROM dossier_roots WHERE id = ?1",
                params![root.id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(reliability.is_some(), "inode 可信度必须落库");
    }

    #[test]
    fn inode_reliability_degrades_when_the_filesystem_lies() {
        let files = vec![
            WalkFile {
                relative: "甲案/001.pdf".to_string(),
                absolute: PathBuf::from("/x/001.pdf"),
                size: 1,
                mtime_ms: 1,
                inode: Some(42),
            },
            WalkFile {
                relative: "甲案/002.pdf".to_string(),
                absolute: PathBuf::from("/x/002.pdf"),
                size: 2,
                mtime_ms: 2,
                inode: Some(42),
            },
        ];
        let (reliability, note) = assess_inode_reliability(&files);
        assert_eq!(reliability, "degraded");
        assert!(note.unwrap().contains("降级"));

        let unique = vec![WalkFile {
            relative: "甲案/001.pdf".to_string(),
            absolute: PathBuf::from("/x/001.pdf"),
            size: 1,
            mtime_ms: 1,
            inode: Some(7),
        }];
        assert_eq!(assess_inode_reliability(&unique).0, "reliable");
        assert_eq!(assess_inode_reliability(&[]).0, "not_available");
    }

    #[test]
    fn extension_of_and_staging_detection() {
        assert_eq!(extension_of("甲案/001.pdf").as_deref(), Some("pdf"));
        assert_eq!(extension_of("甲案/001.PDF").as_deref(), Some("pdf"));
        assert_eq!(extension_of("甲案/.hidden"), None);
        assert_eq!(extension_of("甲案/无扩展名"), None);
        assert!(is_staging_name("甲案/001.pdf.tmp"));
        assert!(is_staging_name("甲案/001.PART"));
        assert!(is_staging_name("下载/001.crdownload"));
        assert!(!is_staging_name("甲案/001.pdf"));
    }
}
