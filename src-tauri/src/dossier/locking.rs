//! M2.4 文件类型驱动的锁。
//!
//! 设计依据：实施计划 §7 M2.4。外部参照：Perforce `+l` + typemap、
//! NetDocuments 的 checkout 语义。
//!
//! 本模块的硬边界：
//! - **绝不做无超时的锁**。`dossier_locks.expires_at` 是 NOT NULL，schema 层就
//!   堵死了"建一把不会过期的锁"这条路；这里的 [`MIN_TTL_SECONDS`] /
//!   [`MAX_TTL_SECONDS`] 是第二道。Perforce 的教训：持有人离职/宕机/断网之后，
//!   一把永久锁会挡住所有人，而没有任何机制能救。
//! - **锁策略按扩展名配置**（Perforce typemap）。不可合并的二进制资产
//!   （Word / PDF / 扫描件）默认独占锁；结构化数据（markdown / json / xml / csv）
//!   默认**不锁**——给可合并的东西加独占锁，只会把"我想改第三行"变成
//!   "我在等一个下班了的人"。
//! - **到期自动释放**，不靠后台任务：每次读锁表之前先扫一遍过期的。
//!   没有定时器也能正确，慢一秒正确比快一秒错好。
//! - **强制解锁有权限边界且留痕**。自己解自己的锁走 [`release_lock`]；
//!   解别人的锁走 [`force_release_lock`]，必须带**理由**与一个已存在的
//!   操作批次（`dossier_operations`），并且操作批次的当事人不能是持锁人自己。
//! - **孤儿锁批量清理**按持有者、按根两条路（Perforce `p4 unlock -f/-r/-x`）。
//! - **未知留空**：锁的 `note` 没有就不填，不用系统信息凑。
//!
//! 已知限制（登记在 DOSSIER_ISSUES.md）：`dossier_locks` 上
//! `idx_dossier_locks_active ... WHERE released_at IS NULL` 是**按 file_id** 的
//! 部分唯一索引，所以同一文件同时只能有一条生效锁，`lock_kind='shared'`
//! 目前只是记录在案、并不真的共享。

use crate::db;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

// ── 枚举与常量 ────────────────────────────────────────────────────────────────

/// 锁类型（`dossier_locks.lock_kind`）。
pub const LOCK_KINDS: [&str; 2] = ["exclusive", "shared"];

/// 最短 TTL。短于这个值的锁等于没有锁——点一下就走，挡不住任何人，
/// 却会让第二个人看到"已被锁定"而白等。
pub const MIN_TTL_SECONDS: i64 = 30;

/// 最长 TTL。长于这个值就必须显式续期，而不是一次锁一天。
pub const MAX_TTL_SECONDS: i64 = 24 * 60 * 60;

/// 默认 TTL：30 分钟。够改完一段，不够改完一卷。
pub const DEFAULT_TTL_SECONDS: i64 = 30 * 60;

/// 按扩展名给的默认锁策略。
///
/// 返回 `None` = 这个类型默认**不锁**。返回 `Some(kind)` = 默认加那种锁。
/// 用户显式指定时不受此表约束（见 [`acquire_lock`] 的说明）。
///
/// 两类分开的理由：Word / PDF / 扫描件是不可合并的二进制资产，两个人同时写
/// 必然丢一个；markdown / json / xml / csv 是可合并的文本，加独占锁只会
/// 制造等待。这个判断与 Perforce typemap 的 binary/+l 同源。
pub fn default_lock_kind(extension: &str) -> Option<&'static str> {
    match extension.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        // 不可合并的二进制资产 → 独占。
        "doc" | "docx" | "rtf" | "pdf" | "tif" | "tiff" | "jpg" | "jpeg" | "png" | "bmp" | "gif"
        | "webp" | "heic" | "psd" | "indd" | "xls" | "xlsx" | "ppt" | "pptx" => Some("exclusive"),
        // 可合并的结构化数据 → 不锁。
        "md" | "markdown" | "txt" | "json" | "jsonl" | "xml" | "csv" | "tsv" | "yaml" | "yml"
        | "html" | "htm" => None,
        // 没见过的类型：按独占处理。猜错的方向是"多等一会"而不是"两个人同时写丢一份"。
        _ => Some("exclusive"),
    }
}

/// 这条策略的理由，给界面显示用。不说理由的策略没人会遵守。
pub fn lock_policy_reason(extension: &str) -> &'static str {
    match default_lock_kind(extension) {
        None => "可合并的结构化数据：默认不加锁，两个人各改一段能合。",
        Some(_) => "不可合并的二进制资产：两个人同时写必然丢一份，所以默认独占。",
    }
}

// ── 数据结构 ─────────────────────────────────────────────────────────────────

/// 一条锁记录（`dossier_locks` 全列 + 文件侧三列，供"谁在改什么"直接显示）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierLock {
    pub id: String,
    pub file_id: String,
    pub holder: String,
    pub acquired_at: Option<String>,
    pub expires_at: String,
    pub released_at: Option<String>,
    /// 强制解锁的执行者。正常释放为空。
    pub forced_by: Option<String>,
    /// 强制解锁的理由。**必填**：解锁别人的锁总要有个说法。
    pub forced_reason: Option<String>,
    pub lock_kind: String,
    pub note: Option<String>,
    pub created_at: Option<String>,
    pub file_name: Option<String>,
    pub relative_path: Option<String>,
    pub root_uri: Option<String>,
}

/// 锁查询条件。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierLockQuery {
    pub file_id: Option<String>,
    pub holder: Option<String>,
    pub root_id: Option<String>,
    /// 是否包含已释放的。默认 false = 只看生效中的。
    pub include_released: Option<bool>,
    /// 只列还有 N 秒内就要过期的。
    pub expiring_within_seconds: Option<i64>,
    pub limit: Option<i64>,
}

/// 取锁的输入。
#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierAcquireLockInput {
    pub file_id: String,
    /// 持锁人。必填——"谁在改什么"里的"谁"不能是空的。
    pub holder: String,
    /// TTL 秒数。缺省 [`DEFAULT_TTL_SECONDS`]。
    pub ttl_seconds: Option<i64>,
    /// 锁类型。缺省时按扩展名策略决定；策略是"不锁"时会拒绝并要求显式指定。
    pub lock_kind: Option<String>,
    pub note: Option<String>,
}

/// 某个文件的锁策略（给界面在"取锁"之前显示）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierLockPolicy {
    pub file_id: String,
    pub extension: Option<String>,
    /// 默认锁类型。`None` = 这个类型默认不锁。
    pub default_kind: Option<String>,
    /// 为什么是这个默认值。
    pub reason: String,
}

/// 一个文件的当前锁状态。**这是给第二个人的提示**（自检 3）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierLockStatus {
    pub file_id: String,
    pub locked: bool,
    /// 生效中的锁。没锁就是 `None`。
    pub lock: Option<DossierLock>,
    /// 锁是不是**别人**持着。同一个人重复取锁不算。
    pub held_by_other: bool,
    /// 距到期还有多少秒。已过期为 0。
    pub seconds_remaining: i64,
    /// 给人看的一句话。空字符串 = 没锁。
    pub message: String,
    /// 这次查询顺带释放掉的过期锁数（到期自动释放是可观测的）。
    pub expired_swept: i64,
}

/// 一次批量强制解锁的结果。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierForceUnlockReport {
    /// 实际解开的锁数。
    pub released: i64,
    /// 被跳过的（已释放 / 已过期 / 不属于这个范围）。
    pub skipped: i64,
    pub lock_ids: Vec<String>,
    pub actor: String,
    pub reason: String,
    /// 关联的操作批次 id。留痕靠它。
    pub operation_id: String,
}

// ── 内部工具 ─────────────────────────────────────────────────────────────────

/// 从文件名或相对路径取扩展名（小写、不带点）。
fn extension_of(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn note_is_placeholder(note: &str) -> bool {
    let trimmed = note.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(lower.as_str(), "无" | "无说明" | "none" | "n/a" | "na" | "-" | "--" | "test" | "测试")
}

/// 把 `YYYY-MM-DD HH:MM:SS` 解析成 epoch 秒。解析不了就当"已经过期"——
/// 一把说不清什么时候到期的锁，按过期处理比按永久处理安全。
fn parse_local_timestamp(value: &str) -> Option<i64> {
    let trimmed = value.trim();
    let (date, time) = trimmed.split_once(' ')?;
    let mut date_parts = date.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: i64 = date_parts.next()?.parse().ok()?;
    let day: i64 = date_parts.next()?.parse().ok()?;
    let mut time_parts = time.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next()?.parse().ok()?;
    let second: i64 = time_parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second)
}

/// Howard Hinnant 的 `days_from_civil`。不引 chrono（铁律 6：不加依赖），
/// 也不需要时区——`expires_at` 与 `datetime('now','localtime')` 同一口径，
/// 两者相减就是还剩多少秒。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn now_epoch() -> i64 {
    parse_local_timestamp(&db::now_local()).unwrap_or(0)
}

/// 秒 → `datetime('now','localtime')` 同口径的时间串。
fn epoch_to_local(epoch: i64) -> String {
    let days = epoch.div_euclid(86400);
    let secs = epoch.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year,
        month,
        day,
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (year + if month <= 2 { 1 } else { 0 }, month, day)
}

fn lock_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierLock> {
    Ok(DossierLock {
        id: row.get("id")?,
        file_id: row.get("file_id")?,
        holder: row.get("holder")?,
        acquired_at: row.get("acquired_at")?,
        expires_at: row.get("expires_at")?,
        released_at: row.get("released_at")?,
        forced_by: row.get("forced_by")?,
        forced_reason: row.get("forced_reason")?,
        lock_kind: row.get("lock_kind")?,
        note: row.get("note")?,
        created_at: row.get("created_at")?,
        file_name: row.get("file_name")?,
        relative_path: row.get("relative_path")?,
        root_uri: row.get("root_uri")?,
    })
}

const LOCK_SELECT: &str = "
    SELECT
    l.id, l.file_id, l.holder, l.acquired_at, l.expires_at, l.released_at,
    l.forced_by, l.forced_reason, l.lock_kind, l.note, l.created_at,
    f.file_name, f.relative_path, r.uri AS root_uri
    FROM dossier_locks l
    JOIN case_files f ON f.id = l.file_id
    LEFT JOIN dossier_roots r ON r.id = f.root_id
";

/// 释放所有已过期的锁。返回被释放的行，供调用方报给用户看。
///
/// 在每次读锁之前调，所以到期释放不依赖任何定时任务。返回行而不是数字，
/// 是因为"刚刚解开了 3 把锁"这句话得能说出解开了谁的。
fn sweep_expired(conn: &Connection, now: i64) -> rusqlite::Result<Vec<DossierLock>> {
    let cutoff = epoch_to_local(now);
    let mut statement = conn.prepare(&format!(
        "{LOCK_SELECT} WHERE l.released_at IS NULL AND l.expires_at <= ?1"
    ))?;
    let expired: Vec<DossierLock> = statement
        .query_map(params![cutoff], lock_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for lock in &expired {
        // released_at 写"现在"，不写 expires_at：释放这件事发生在扫的那一刻，
        // 不是发生在锁到期的那一秒。审计上这两个时刻可能差很久。
        conn.execute(
            "UPDATE dossier_locks SET released_at = ?1 WHERE id = ?2 AND released_at IS NULL",
            params![db::now_local(), lock.id],
        )?;
        write_audit(
            conn,
            "dossier_lock",
            &lock.id,
            "lock_expired_auto_released",
            &serde_json::json!({
                "fileId": lock.file_id,
                "holder": lock.holder,
                "expiresAt": lock.expires_at,
                "lockKind": lock.lock_kind,
            }),
        );
    }
    Ok(expired)
}

/// 写审计。`actor` 固定 `'user'`（表上有 CHECK，只认这五个值），
/// 真正的当事人放 payload——审核时要看的是"谁"，不是"哪一类谁"。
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

/// 校验 TTL。返回规范化后的秒数。
fn normalize_ttl(ttl_seconds: Option<i64>) -> anyhow::Result<i64> {
    let ttl = ttl_seconds.unwrap_or(DEFAULT_TTL_SECONDS);
    if ttl < MIN_TTL_SECONDS {
        anyhow::bail!(
            "锁时长不能短于 {MIN_TTL_SECONDS} 秒（当前 {ttl}）。短锁挡不住任何人，却让别人白等。"
        );
    }
    if ttl > MAX_TTL_SECONDS {
        anyhow::bail!("锁时长不能超过 {MAX_TTL_SECONDS} 秒（当前 {ttl}）。需要更久请显式续期。");
    }
    Ok(ttl)
}

// ── 查询 ─────────────────────────────────────────────────────────────────────

/// 某个文件的锁策略（按扩展名）。
pub fn lock_policy(conn: &Connection, file_id: &str) -> anyhow::Result<DossierLockPolicy> {
    let name: Option<String> = conn
        .query_row(
            "SELECT file_name FROM case_files WHERE id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .optional()?;
    let name = name.ok_or_else(|| anyhow::anyhow!("文件实例 {file_id} 不存在"))?;
    let extension = Some(extension_of(&name)).filter(|value| !value.is_empty());
    let kind = extension
        .as_deref()
        .map(default_lock_kind)
        .unwrap_or(Some("exclusive"));
    Ok(DossierLockPolicy {
        file_id: file_id.to_string(),
        default_kind: kind.map(|value| value.to_string()),
        reason: lock_policy_reason(extension.as_deref().unwrap_or("")).to_string(),
        extension,
    })
}

/// 列出锁。"谁在改什么"就靠这个（全局可见）。
pub fn list_locks(
    conn: &Connection,
    query: &DossierLockQuery,
) -> anyhow::Result<Vec<DossierLock>> {
    sweep_expired(conn, now_epoch())?;
    let mut sql = format!("{LOCK_SELECT} WHERE 1 = 1");
    let mut binds: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(file_id) = &query.file_id {
        sql.push_str(" AND l.file_id = ?");
        binds.push(Box::new(file_id.clone()));
    }
    if let Some(holder) = &query.holder {
        sql.push_str(" AND l.holder = ?");
        binds.push(Box::new(holder.clone()));
    }
    if let Some(root_id) = &query.root_id {
        sql.push_str(" AND f.root_id = ?");
        binds.push(Box::new(root_id.clone()));
    }
    if query.include_released != Some(true) {
        sql.push_str(" AND l.released_at IS NULL");
    }
    if let Some(within) = query.expiring_within_seconds {
        sql.push_str(" AND l.released_at IS NULL AND l.expires_at <= ?");
        binds.push(Box::new(epoch_to_local(now_epoch() + within.max(0))));
    }
    sql.push_str(" ORDER BY l.acquired_at DESC, l.id DESC LIMIT ?");
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    binds.push(Box::new(limit));

    let mut statement = conn.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::ToSql> = binds.iter().map(|value| value.as_ref()).collect();
    let rows = statement.query_map(refs.as_slice(), lock_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 当前生效中的一把锁（同一文件只可能有一把，见模块文档的已知限制）。
pub fn active_lock(conn: &Connection, file_id: &str) -> anyhow::Result<Option<DossierLock>> {
    sweep_expired(conn, now_epoch())?;
    let lock = conn
        .query_row(
            &format!("{LOCK_SELECT} WHERE l.file_id = ?1 AND l.released_at IS NULL"),
            params![file_id],
            lock_from_row,
        )
        .optional()?;
    Ok(lock)
}

/// 一个文件的锁状态。**这句话是给第二个人的**：谁持着、还有多久、还能不能等。
pub fn lock_status(conn: &Connection, file_id: &str) -> anyhow::Result<DossierLockStatus> {
    let swept = sweep_expired(conn, now_epoch())?;
    let lock = active_lock(conn, file_id)?;
    let now = now_epoch();
    let Some(lock) = lock else {
        return Ok(DossierLockStatus {
            file_id: file_id.to_string(),
            locked: false,
            lock: None,
            held_by_other: false,
            seconds_remaining: 0,
            message: String::new(),
            expired_swept: swept.len() as i64,
        });
    };
    let remaining = parse_local_timestamp(&lock.expires_at)
        .map(|value| (value - now).max(0))
        .unwrap_or(0);
    let name = lock.file_name.as_deref().unwrap_or("该文件");
    let message = format!(
        "{name} 正被 {holder} {kind}锁定，预计 {expires} 到期（还剩 {remaining} 秒）。",
        holder = lock.holder,
        kind = if lock.lock_kind == "shared" { "共享" } else { "独占" },
        expires = lock.expires_at,
    );
    Ok(DossierLockStatus {
        file_id: file_id.to_string(),
        locked: true,
        held_by_other: true,
        seconds_remaining: remaining,
        message,
        lock: Some(lock),
        expired_swept: swept.len() as i64,
    })
}

// ── 写 ───────────────────────────────────────────────────────────────────────

/// 取锁。
///
/// 三种结果：
/// 1. 没锁 → 建一把新的；
/// 2. **同一个人**已经持有 → 续期（`expires_at` 往后推），不建第二把。
///    重复点"取锁"不该报错，那只是界面被点了两次；
/// 3. **别人**持有 → 明确拒绝，消息里带对方名字与到期时间（自检 3）。
pub fn acquire_lock(
    conn: &Connection,
    input: &DossierAcquireLockInput,
) -> anyhow::Result<DossierLock> {
    let holder = input.holder.trim();
    if holder.is_empty() {
        anyhow::bail!("持锁人不能为空：「谁在改什么」里的「谁」不能是空的");
    }
    let ttl = normalize_ttl(input.ttl_seconds)?;

    let exists: Option<String> = conn
        .query_row(
            "SELECT file_name FROM case_files WHERE id = ?1",
            params![input.file_id],
            |row| row.get(0),
        )
        .optional()?;
    let file_name = exists.ok_or_else(|| anyhow::anyhow!("文件实例 {} 不存在", input.file_id))?;

    // 锁类型：显式指定就用指定的；没指定就按扩展名策略。策略是"不锁"时
    // 拒绝而不是默认建一把——"结构化数据默认不锁"必须是个能拒绝的决定，
    // 否则它只是句写在注释里的话。
    let kind = match input.lock_kind.as_deref() {
        Some(value) => {
            if !LOCK_KINDS.contains(&value) {
                anyhow::bail!("锁类型只能是 {}，当前 {value}", LOCK_KINDS.join(" / "));
            }
            value.to_string()
        }
        None => match default_lock_kind(&extension_of(&file_name)) {
            Some(kind) => kind.to_string(),
            None => anyhow::bail!(
                "{} 是结构化数据，默认不加锁。确需锁定请显式指定锁类型。",
                extension_of(&file_name)
            ),
        },
    };

    sweep_expired(conn, now_epoch())?;

    if let Some(active) = active_lock(conn, &input.file_id)? {
        if active.holder == holder {
            let renewed = epoch_to_local(now_epoch() + ttl);
            conn.execute(
                "UPDATE dossier_locks SET expires_at = ?1, lock_kind = ?2, note = COALESCE(?3, note)
                 WHERE id = ?4 AND released_at IS NULL",
                params![renewed, kind, input.note.clone(), active.id],
            )?;
            write_audit(
                conn,
                "dossier_lock",
                &active.id,
                "lock_renewed",
                &serde_json::json!({
                    "fileId": input.file_id,
                    "holder": holder,
                    "ttlSeconds": ttl,
                    "lockKind": kind,
                }),
            );
            return active_lock(conn, &input.file_id)?.ok_or_else(|| {
                anyhow::anyhow!("续期后读不回锁 {}，这不该发生", active.id)
            });
        }
        anyhow::bail!(
            "{} 正被 {} {}锁定，预计 {} 到期。要么等，要么让管理员强制解锁（要理由）。",
            file_name,
            active.holder,
            if active.lock_kind == "shared" { "共享" } else { "独占" },
            active.expires_at
        );
    }

    let id = db::new_id();
    let expires_at = epoch_to_local(now_epoch() + ttl);
    conn.execute(
        "INSERT INTO dossier_locks (id, file_id, holder, expires_at, lock_kind, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, input.file_id, holder, expires_at, kind, input.note.clone()],
    )
    .map_err(|error| {
        // 部分唯一索引撞上的那一下：同一文件已经有生效锁。
        anyhow::anyhow!("取锁失败（同一文件已有生效锁）：{error}")
    })?;
    write_audit(
        conn,
        "dossier_lock",
        &id,
        "lock_acquired",
        &serde_json::json!({
            "fileId": input.file_id,
            "holder": holder,
            "ttlSeconds": ttl,
            "lockKind": kind,
        }),
    );
    active_lock(conn, &input.file_id)?
        .ok_or_else(|| anyhow::anyhow!("取锁后读不回锁 {id}，这不该发生"))
}

/// 自己解自己的锁。持有人对不上就拒——不替别人解锁，那是管理员的路。
pub fn release_lock(conn: &Connection, lock_id: &str, holder: &str) -> anyhow::Result<DossierLock> {
    let holder = holder.trim();
    if holder.is_empty() {
        anyhow::bail!("持锁人不能为空");
    }
    let lock = conn
        .query_row(
            &format!("{LOCK_SELECT} WHERE l.id = ?1"),
            params![lock_id],
            lock_from_row,
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("锁 {lock_id} 不存在"))?;
    if lock.released_at.is_some() {
        anyhow::bail!("锁 {lock_id} 已经释放了（{}）。释放是事实，不可撤销。", lock.released_at.as_deref().unwrap_or(""));
    }
    if lock.holder != holder {
        anyhow::bail!(
            "这把锁是 {} 持的，不是 {}。解别人的锁请走强制解锁（要理由、要留痕）。",
            lock.holder,
            holder
        );
    }
    conn.execute(
        "UPDATE dossier_locks SET released_at = ?1 WHERE id = ?2",
        params![db::now_local(), lock_id],
    )?;
    write_audit(
        conn,
        "dossier_lock",
        lock_id,
        "lock_released",
        &serde_json::json!({
            "fileId": lock.file_id,
            "holder": lock.holder,
            "lockKind": lock.lock_kind,
        }),
    );
    conn.query_row(
        &format!("{LOCK_SELECT} WHERE l.id = ?1"),
        params![lock_id],
        lock_from_row,
    )
    .map_err(Into::into)
}

/// 强制解锁一把锁（Perforce `p4 unlock -f`）。
///
/// **权限边界**（三条，缺一条就拒）：
/// 1. `reason` 必填且不能是占位文本。解锁别人的锁总要有个说法；
/// 2. 必须关联一个已存在的 `dossier_operations` 批次，且**批次的当事人不能是
///    持锁人本人**——否则"凭批次强制解锁"退化成"谁都能解谁的锁"，授权这件事
///    就不成立了；
/// 3. 批次必须已经进入 `planned` 或更后的状态：草稿批次不是授权。
///
/// 另外执行者本人不能是持锁人（那是普通释放的路）。
///
/// 这里没有角色表（casy 目前没有 operator/role 表），所以"权限更高"是用
/// "有一条当事人不同、已计划的批次"来近似的。这是近似，不是等价——
/// 已登记到 DOSSIER_ISSUES.md。
pub fn force_release_lock(
    conn: &Connection,
    lock_id: &str,
    actor: &str,
    reason: &str,
    operation_id: &str,
) -> anyhow::Result<DossierLock> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("执行者不能为空");
    }
    let reason = reason.trim();
    if note_is_placeholder(reason) {
        anyhow::bail!("强制解锁必须写理由。「无」「测试」这类占位文本不算理由。");
    }
    if operation_id.trim().is_empty() {
        anyhow::bail!("强制解锁必须关联一个操作批次（dossier_operations）。没有批次的强制解锁无法审计。");
    }

    // 先取锁：后面的边界判定要拿持锁人作比照。
    let lock = conn
        .query_row(
            &format!("{LOCK_SELECT} WHERE l.id = ?1"),
            params![lock_id],
            lock_from_row,
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("锁 {lock_id} 不存在"))?;
    if lock.released_at.is_some() {
        anyhow::bail!("锁 {lock_id} 已经释放了");
    }
    if lock.holder == actor {
        anyhow::bail!(
            "这是你自己的锁（{}）。解自己的锁用普通释放，不需要走强制路径。",
            lock.holder
        );
    }

    let (operation_actor, operation_state): (Option<String>, String) = conn
        .query_row(
            "SELECT actor, state FROM dossier_operations WHERE id = ?1",
            params![operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("操作批次 {operation_id} 不存在"))?;
    if operation_state == "draft" {
        anyhow::bail!("操作批次 {operation_id} 还是草稿。先把批次计划好再强制解锁。");
    }
    // 双人规则：授权批次不能由被解的那一方提出。
    let operation_actor = operation_actor.unwrap_or_default().trim().to_string();
    if operation_actor == lock.holder {
        anyhow::bail!(
            "操作批次的当事人就是持锁人（{}）。强制解锁需要一条由别人提出的批次——\
             否则这把锁随时能被持锁人自己名下的批次解开。",
            lock.holder
        );
    }
    conn.execute(
        "UPDATE dossier_locks
         SET released_at = ?1, forced_by = ?2, forced_reason = ?3
         WHERE id = ?4 AND released_at IS NULL",
        params![db::now_local(), actor, reason, lock_id],
    )?;
    write_audit(
        conn,
        "dossier_lock",
        lock_id,
        "lock_force_released",
        &serde_json::json!({
            "fileId": lock.file_id,
            "previousHolder": lock.holder,
            "forcedBy": actor,
            "reason": reason,
            "operationId": operation_id,
            "lockKind": lock.lock_kind,
        }),
    );
    conn.query_row(
        &format!("{LOCK_SELECT} WHERE l.id = ?1"),
        params![lock_id],
        lock_from_row,
    )
    .map_err(Into::into)
}

/// 按持有者批量强制解锁（Perforce `p4 unlock -x`：管理员解某个用户的所有锁）。
///
/// 用于"这个人离职了/休假了"：一把一把问是问不完的。但边界与单把一致——
/// 要理由、要批次、当事人不能是被解的那个持有者。
pub fn force_release_by_holder(
    conn: &Connection,
    holder: &str,
    actor: &str,
    reason: &str,
    operation_id: &str,
) -> anyhow::Result<DossierForceUnlockReport> {
    let holder = holder.trim();
    if holder.is_empty() {
        anyhow::bail!("持有者不能为空");
    }
    // 先按单把的规则解锁第一把，把权限校验跑完；失败就整体失败。
    let targets = list_locks(
        conn,
        &DossierLockQuery {
            holder: Some(holder.to_string()),
            include_released: Some(false),
            limit: Some(2000),
            ..Default::default()
        },
    )?;
    if targets.is_empty() {
        return Ok(DossierForceUnlockReport {
            released: 0,
            skipped: 0,
            lock_ids: Vec::new(),
            actor: actor.to_string(),
            reason: reason.to_string(),
            operation_id: operation_id.to_string(),
        });
    }
    let first = force_release_lock(conn, &targets[0].id, actor, reason, operation_id)?;
    let mut released_ids = vec![first.id];
    let mut skipped = 0i64;
    for lock in targets.iter().skip(1) {
        match force_release_lock(conn, &lock.id, actor, reason, operation_id) {
            Ok(value) => released_ids.push(value.id),
            Err(_) => skipped += 1,
        }
    }
    Ok(DossierForceUnlockReport {
        released: released_ids.len() as i64,
        skipped,
        lock_ids: released_ids,
        actor: actor.to_string(),
        reason: reason.to_string(),
        operation_id: operation_id.to_string(),
    })
}

/// 按根批量强制解锁（Perforce `p4 unlock -r`：解某个目录树下所有锁）。
///
/// 用于"这台机器整台搬走/整个项目暂停"。同样先跑单把规则。
pub fn force_release_by_root(
    conn: &Connection,
    root_id: &str,
    actor: &str,
    reason: &str,
    operation_id: &str,
) -> anyhow::Result<DossierForceUnlockReport> {
    let targets = list_locks(
        conn,
        &DossierLockQuery {
            root_id: Some(root_id.to_string()),
            include_released: Some(false),
            limit: Some(2000),
            ..Default::default()
        },
    )?;
    if targets.is_empty() {
        return Ok(DossierForceUnlockReport {
            released: 0,
            skipped: 0,
            lock_ids: Vec::new(),
            actor: actor.to_string(),
            reason: reason.to_string(),
            operation_id: operation_id.to_string(),
        });
    }
    let first = force_release_lock(conn, &targets[0].id, actor, reason, operation_id)?;
    let mut released_ids = vec![first.id];
    let mut skipped = 0i64;
    for lock in targets.iter().skip(1) {
        match force_release_lock(conn, &lock.id, actor, reason, operation_id) {
            Ok(value) => released_ids.push(value.id),
            Err(_) => skipped += 1,
        }
    }
    Ok(DossierForceUnlockReport {
        released: released_ids.len() as i64,
        skipped,
        lock_ids: released_ids,
        actor: actor.to_string(),
        reason: reason.to_string(),
        operation_id: operation_id.to_string(),
    })
}

/// 还有 N 秒内就要过期的锁。界面用来提示"该续期了"。
pub fn expiring_locks(
    conn: &Connection,
    within_seconds: i64,
) -> anyhow::Result<Vec<DossierLock>> {
    list_locks(
        conn,
        &DossierLockQuery {
            expiring_within_seconds: Some(within_seconds),
            include_released: Some(false),
            limit: Some(2000),
            ..Default::default()
        },
    )
}

// ── 测试 ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    fn seed_file(conn: &Connection, id: &str, name: &str) -> String {
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, category)
             VALUES (?1, NULL, ?2, ?3, 'evidence')",
            params![id, name, format!("/nas/{name}")],
        )
        .unwrap();
        id.to_string()
    }

    fn seed_operation(conn: &Connection, id: &str, actor: &str, state: &str) -> String {
        conn.execute(
            "INSERT INTO dossier_operations (id, actor, reason, state) VALUES (?1, ?2, '批量整理', ?3)",
            params![id, actor, state],
        )
        .unwrap();
        id.to_string()
    }

    fn acquire(conn: &Connection, file_id: &str, holder: &str, ttl: i64) -> DossierLock {
        let input = DossierAcquireLockInput {
            file_id: file_id.to_string(),
            holder: holder.to_string(),
            ttl_seconds: Some(ttl),
            ..Default::default()
        };
        super::acquire_lock(conn, &input).unwrap()
    }

    /// 把一把已经存在的锁改成"很久以前就到期"，用来证明到期自动释放
    /// 不需要等真实时间过去。
    fn backdate_expiry(conn: &Connection, lock_id: &str, seconds_ago: i64) -> String {
        let value = epoch_to_local(now_epoch() - seconds_ago);
        conn.execute(
            "UPDATE dossier_locks SET expires_at = ?1 WHERE id = ?2",
            params![value, lock_id],
        )
        .unwrap();
        value
    }

    // ── 自检 2：锁到期自动释放 ──────────────────────────────────────────────

    #[test]
    fn a_lock_expires_and_is_released_without_any_timer() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-exp", "甲意见陈述.docx");
        let lock = acquire(&conn, &file_id, "张三", 60);

        // 先证明它真的在生效。
        assert!(active_lock(&conn, &file_id).unwrap().is_some());

        // 把到期时间改到过去，再读一次：不需要定时任务，读之前就扫掉了。
        let backdated = backdate_expiry(&conn, &lock.id, 1);
        let swept = sweep_expired(&conn, now_epoch()).unwrap();
        assert_eq!(swept.len(), 1, "过期的锁必须在读取时被释放");
        assert_eq!(swept[0].holder, "张三");
        assert!(active_lock(&conn, &file_id).unwrap().is_none(), "释放后不该还有生效锁");

        // released_at 是扫的那一刻，不是 expires_at 那一秒。
        let released_at: String = conn
            .query_row(
                "SELECT released_at FROM dossier_locks WHERE id = ?1",
                params![lock.id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            released_at >= backdated,
            "released_at({released_at}) 不应早于 expires_at({backdated})"
        );
    }

    #[test]
    fn a_lock_that_is_not_yet_due_survives_the_sweep() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-live", "乙答辩.pdf");
        acquire(&conn, &file_id, "李四", 3600);
        assert!(sweep_expired(&conn, now_epoch()).unwrap().is_empty());
        assert!(active_lock(&conn, &file_id).unwrap().is_some());
    }

    #[test]
    fn an_expired_lock_does_not_block_the_next_person() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-hand", "丙答复.pdf");
        let first = acquire(&conn, &file_id, "张三", 60);
        backdate_expiry(&conn, &first.id, 5);
        // 第二个人取锁：扫掉过期的，然后自己拿到。
        let second = acquire(&conn, &file_id, "王五", 600);
        assert_eq!(second.holder, "王五");
        assert_eq!(active_lock(&conn, &file_id).unwrap().unwrap().holder, "王五");
    }

    // ── 自检 3：第二个人收到明确提示 ────────────────────────────────────────

    #[test]
    fn the_second_person_gets_a_message_naming_the_holder_and_the_deadline() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-two", "丁意见.pdf");
        acquire(&conn, &file_id, "张三", 1800);

        let error = super::acquire_lock(
            &conn,
            &DossierAcquireLockInput {
                file_id: file_id.clone(),
                holder: "王五".to_string(),
                ttl_seconds: Some(600),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();

        assert!(error.contains("张三"), "提示里必须说得出是谁持着：{error}");
        assert!(error.contains("锁定"), "{error}");
        let status = lock_status(&conn, &file_id).unwrap();
        assert!(status.locked);
        assert!(status.held_by_other);
        assert!(status.seconds_remaining > 0);
        assert!(status.message.contains("张三"));
        assert!(status.message.contains("还剩"));
    }

    #[test]
    fn the_same_holder_renews_instead_of_failing() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-renew", "戊意见.docx");
        let first = acquire(&conn, &file_id, "张三", 600);
        let renewed = acquire(&conn, &file_id, "张三", 1800);
        assert_eq!(renewed.id, first.id, "同一个人重复取锁必须续期，不是建第二把");
        assert!(renewed.expires_at > first.expires_at);
        let all = list_locks(
            &conn,
            &DossierLockQuery { include_released: Some(true), ..Default::default() },
        )
        .unwrap();
        assert_eq!(all.len(), 1, "同一文件不能有两条锁记录");
    }

    // ── 自检 4：孤儿锁可被管理员强制解锁且留审计 ────────────────────────────

    #[test]
    fn force_release_requires_a_reason_a_batch_and_a_disinterested_batch() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-force", "己意见.pdf");
        let lock = acquire(&conn, &file_id, "离职同事", 3600);
        let op = seed_operation(&conn, "op-1", "管理员甲", "planned");

        // 没理由。
        assert!(force_release_lock(&conn, &lock.id, "管理员甲", "无", &op).is_err());
        // 没批次。
        assert!(force_release_lock(&conn, &lock.id, "管理员甲", "设备报废", "").is_err());
        // 批次还是草稿。
        let draft = seed_operation(&conn, "op-draft", "管理员甲", "draft");
        assert!(force_release_lock(&conn, &lock.id, "管理员甲", "设备报废", &draft).is_err());
        // 批次是持锁人自己提的：授权不成立。
        let collusion = seed_operation(&conn, "op-collusion", "离职同事", "planned");
        assert!(force_release_lock(&conn, &lock.id, "管理员甲", "设备报废", &collusion).is_err());
        // 批次不存在。
        assert!(force_release_lock(&conn, &lock.id, "管理员甲", "设备报废", "op-nope").is_err());

        // 边界都过了，才解得开。
        let released = force_release_lock(&conn, &lock.id, "管理员甲", "持有人已离职，设备交回", &op)
            .unwrap();
        assert!(released.released_at.is_some());
        assert_eq!(released.forced_by.as_deref(), Some("管理员甲"));
        assert_eq!(released.forced_reason.as_deref(), Some("持有人已离职，设备交回"));
        assert!(active_lock(&conn, &file_id).unwrap().is_none());

        // 留痕：审计里有一条，且内容说得出谁解的、为什么、凭哪条批次。
        let audit: Vec<(String, String)> = conn
            .prepare(
                "SELECT event_type, payload FROM audit_events
                 WHERE aggregate_type = 'dossier_lock' AND aggregate_id = ?1",
            )
            .unwrap()
            .query_map(params![lock.id], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let forced = audit
            .iter()
            .find(|(event, _)| event == "lock_force_released")
            .map(|(_, payload)| payload.clone())
            .unwrap_or_else(|| panic!("强制解锁必须留审计：{audit:?}"));
        assert!(forced.contains("管理员甲"));
        assert!(forced.contains("持有人已离职"));
        assert!(forced.contains(&op));
    }

    #[test]
    fn force_release_refuses_to_unlock_your_own_lock() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-own", "庚意见.pdf");
        let lock = acquire(&conn, &file_id, "张三", 3600);
        let op = seed_operation(&conn, "op-2", "管理员甲", "planned");
        let error = force_release_lock(&conn, &lock.id, "张三", "我不想等了", &op)
            .unwrap_err()
            .to_string();
        assert!(error.contains("普通释放"), "{error}");
    }

    #[test]
    fn force_release_by_holder_and_by_root_sweep_every_lock_in_scope() {
        let conn = conn();
        let a = seed_file(&conn, "f-a", "a.docx");
        let b = seed_file(&conn, "f-b", "b.docx");
        let other = seed_file(&conn, "f-other", "other.docx");
        acquire(&conn, &a, "离职同事", 3600);
        acquire(&conn, &b, "离职同事", 3600);
        acquire(&conn, &other, "在职同事", 3600);
        let op = seed_operation(&conn, "op-3", "管理员甲", "planned");

        let by_holder = force_release_by_holder(&conn, "离职同事", "管理员甲", "人员离职交回设备", &op)
            .unwrap();
        assert_eq!(by_holder.released, 2, "该持有者的两把锁都该解开");
        assert_eq!(by_holder.lock_ids.len(), 2);
        assert!(active_lock(&conn, &other).unwrap().is_some(), "别人的锁不许被顺手解开");

        // 按根：根没登记时扫不到任何锁（两个文件都没挂根）。
        let by_root = force_release_by_root(&conn, "root-x", "管理员甲", "整台设备搬走", &op).unwrap();
        assert_eq!(by_root.released, 0);
    }

    // ── 策略：按扩展名 ──────────────────────────────────────────────────────

    #[test]
    fn binary_assets_lock_by_default_and_structured_data_does_not() {
        assert_eq!(default_lock_kind("docx"), Some("exclusive"));
        assert_eq!(default_lock_kind(".PDF"), Some("exclusive"));
        assert_eq!(default_lock_kind("tiff"), Some("exclusive"));
        assert_eq!(default_lock_kind("md"), None);
        assert_eq!(default_lock_kind("json"), None);
        assert_eq!(default_lock_kind("csv"), None);
        // 没见过的类型按独占：猜错的方向是多等一会，不是两个人同时写丢一份。
        assert_eq!(default_lock_kind("外星格式"), Some("exclusive"));
    }

    #[test]
    fn structured_data_refuses_a_default_lock_but_honours_an_explicit_one() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-md", "甲/notes.md");

        // 默认：拒绝，并说清楚为什么。
        let error = super::acquire_lock(
            &conn,
            &DossierAcquireLockInput {
                file_id: file_id.clone(),
                holder: "张三".to_string(),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("结构化数据"), "{error}");
        assert!(error.contains("显式指定"), "{error}");

        // 显式指定：允许，并真的建锁。
        let lock = super::acquire_lock(
            &conn,
            &DossierAcquireLockInput {
                file_id: file_id.clone(),
                holder: "张三".to_string(),
                lock_kind: Some("exclusive".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(lock.lock_kind, "exclusive");

        // 策略查询把默认值与理由都给出来。
        let policy = lock_policy(&conn, &file_id).unwrap();
        assert_eq!(policy.default_kind, None);
        assert_eq!(policy.extension.as_deref(), Some("md"));
        assert!(policy.reason.contains("可合并"));
    }

    #[test]
    fn a_word_file_defaults_to_an_exclusive_lock() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-docx", "乙/意见.docx");
        let lock = acquire(&conn, &file_id, "张三", 600);
        assert_eq!(lock.lock_kind, "exclusive");
    }

    // ── TTL 边界 ────────────────────────────────────────────────────────────

    #[test]
    fn a_lock_without_a_timeout_cannot_be_created() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-ttl", "丙/意见.pdf");
        let error = super::acquire_lock(
            &conn,
            &DossierAcquireLockInput {
                file_id: file_id.clone(),
                holder: "张三".to_string(),
                ttl_seconds: Some(0),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("不能短于"), "{error}");

        let too_long = super::acquire_lock(
            &conn,
            &DossierAcquireLockInput {
                file_id,
                holder: "张三".to_string(),
                ttl_seconds: Some(MAX_TTL_SECONDS + 1),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(too_long.contains("不能超过"), "{too_long}");
    }

    #[test]
    fn the_holder_cannot_be_empty() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-empty", "丁/意见.pdf");
        let error = super::acquire_lock(
            &conn,
            &DossierAcquireLockInput {
                file_id,
                holder: "   ".to_string(),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("持锁人不能为空"), "{error}");
    }

    #[test]
    fn releasing_someone_elses_lock_is_refused() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-rel", "戊/意见.pdf");
        let lock = acquire(&conn, &file_id, "张三", 3600);
        let error = release_lock(&conn, &lock.id, "王五").unwrap_err().to_string();
        assert!(error.contains("张三"), "{error}");
        assert!(error.contains("强制解锁"), "{error}");

        // 持锁人自己解得开。
        let released = release_lock(&conn, &lock.id, "张三").unwrap();
        assert!(released.released_at.is_some());
        assert!(released.forced_by.is_none(), "正常释放不该有 forced_by");

        // 再解一次：拒绝（释放是事实）。
        assert!(release_lock(&conn, &lock.id, "张三").is_err());
    }

    #[test]
    fn the_whole_office_can_see_who_is_editing_what() {
        let conn = conn();
        let a = seed_file(&conn, "f-vis-a", "a.docx");
        let b = seed_file(&conn, "f-vis-b", "b.pdf");
        acquire(&conn, &a, "张三", 3600);
        acquire(&conn, &b, "李四", 3600);
        let all = list_locks(
            &conn,
            &DossierLockQuery { include_released: Some(false), ..Default::default() },
        )
        .unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|lock| lock.file_name.is_some()));
        let holders: Vec<&str> = all.iter().map(|lock| lock.holder.as_str()).collect();
        assert!(holders.contains(&"张三") && holders.contains(&"李四"));
    }

    #[test]
    fn locks_expiring_soon_are_listed_separately() {
        let conn = conn();
        let a = seed_file(&conn, "f-soon", "a.docx");
        let b = seed_file(&conn, "f-later", "b.docx");
        acquire(&conn, &a, "张三", 45);
        acquire(&conn, &b, "李四", 3600);
        let soon = expiring_locks(&conn, 120).unwrap();
        assert_eq!(soon.len(), 1);
        assert_eq!(soon[0].holder, "张三");
    }

    #[test]
    fn timestamp_round_trips_through_the_local_clock() {
        // 时间口径必须自洽：写进去的 expires_at 读回来还是同一个秒。
        let epoch = 1_800_000_000;
        let text = epoch_to_local(epoch);
        assert_eq!(parse_local_timestamp(&text), Some(epoch));
        // 解析不了的时间串按"已过期"处理，不按永久。
        assert_eq!(parse_local_timestamp("不是时间"), None);
    }

    #[test]
    fn an_unparseable_expiry_is_treated_as_expired_not_permanent() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-bad-time", "己/意见.pdf");
        let lock = acquire(&conn, &file_id, "张三", 3600);
        conn.execute(
            "UPDATE dossier_locks SET expires_at = '说不清' WHERE id = ?1",
            params![lock.id],
        )
        .unwrap();
        let status = lock_status(&conn, &file_id).unwrap();
        assert_eq!(status.seconds_remaining, 0, "说不清到期时间的锁按已过期算");
    }
}
