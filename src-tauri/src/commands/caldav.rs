//! CalDAV 日历同步命令（设计哲学 §11.2 M1）
//!
//! - test_caldav_connection:      测试 CalDAV 连接（OPTIONS + PROPFIND）
//! - sync_reminders_to_calendar:  手动补同步 pending/sync_failed/delivery_unknown 作业
//! - get_calendar_sync_status:    同步状态统计
//!
//! 作业执行（execute_calendar_job）由提醒引擎 dispatch 路径与手动补同步共用。

use super::run_blocking;
use crate::db;
use crate::sync::caldav::{self, CalDavClient};
use anyhow::Result;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use rusqlite::params;
use serde::Serialize;

static CALENDAR_OPERATIONS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 单个日历同步作业的载荷
pub struct CalendarJobPayload {
    /// reminder_jobs.id
    pub job_id: String,
    /// ICS UID（= job_id，不可变）
    pub uid: String,
    /// 脱敏标题
    pub summary: String,
    pub description: String,
    pub dtstart: NaiveDateTime,
    pub alarm_minutes: i64,
    /// 同步失败时回退本地提醒的完整消息
    pub fallback_message: String,
}

/// R 等级 → VALARM 提前分钟数（事件定于截止日 09:00）
///
/// R1 温和：当天 09:00 → 0 分钟（事件开始时提醒）
/// R2 明确：提前 1 天 → 1440 分钟
/// R3 强提醒：当天 09:00 → 0 分钟
/// R4 逾期：立即 → 0 分钟（日历客户端收到即弹）
pub(crate) fn alarm_minutes_for_level(level: &str) -> i64 {
    match level {
        "R2" => 1440,
        _ => 0,
    }
}

/// 截止日期 → 当天 09:00（本地浮动时间，无具体时间点时的默认）
pub(crate) fn parse_due_morning(due_date: &str) -> Option<NaiveDateTime> {
    ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
        .iter().find_map(|format| NaiveDateTime::parse_from_str(due_date, format).ok())
        .or_else(||parse_due_datetime(due_date, None))
}

/// 截止日期 + 具体时间点 → 提醒日历事件时间（设计哲学 §7/§11.2：交接真实时间点）
/// due_time 优先；无则默认 09:00（与旧行为一致）
///
/// `%H:%M:%S` 也要认：`<input type="time">` 只会给 `HH:MM`，但任务补丁的校验器
/// 明确同时接受这两种（commands/tasks.rs），AI/API 路径送得进 `14:30:00`。
/// 原来只解析 `%H:%M`，于是 `14:30:00` 静默落到 09:00——事件时间差 5.5 小时，
/// 警报在一个错误的时间点响。
pub(crate) fn parse_due_datetime(due_date: &str, due_time: Option<&str>) -> Option<NaiveDateTime> {
    let date = NaiveDate::parse_from_str(due_date, "%Y-%m-%d").ok()?;
    if let Some(t) = due_time {
        for format in ["%H:%M:%S", "%H:%M"] {
            if let Ok(time) = NaiveTime::parse_from_str(t, format) {
                return Some(date.and_time(time));
            }
        }
    }
    date.and_hms_opt(9, 0, 0)
}

/// 打开 CalDAV 客户端（配置缺失返回 Err）
fn open_client() -> Result<CalDavClient> {
    let conn = db::open_db()?;
    let config = caldav::load_caldav_config(&conn)?.ok_or_else(|| {
        anyhow::anyhow!(crate::error_code::err(
            crate::error_code::codes::CALDAV_NOT_CONFIGURED,
            "未配置 CalDAV（caldav_url / caldav_user / caldav_pass）",
        ))
    })?;
    CalDavClient::from_config(&config)
}

/// 更新作业状态（失败只记日志，不 panic）
///
/// 返回受影响行数：调用方靠它判断"这次更新到底落到哪一行"。
/// 特别是 `synced` 这条——如果返回 0，说明这一行在 PUT 在飞的时候被撤销了
/// （见 `execute_calendar_job_inner` 的孤儿事件处理）。
fn update_job_status(job_id: &str, status: &str, etag: Option<&str>, error: Option<&str>) -> usize {
    let apply = || -> Result<usize> {
        let conn = db::open_db()?;
        if status == "synced" {
            Ok(conn.execute(
                "UPDATE reminder_jobs
                 SET status='synced', calendar_event_id=?2, calendar_etag=?3,
                     last_error=NULL, attempts=attempts+1, updated_at=datetime('now','localtime')
                 WHERE id=?1 AND status != 'cancelled'",
                params![job_id, job_id, etag],
            )?)
        } else {
            Ok(conn.execute(
                "UPDATE reminder_jobs
                 SET status=?2, last_error=?3, attempts=attempts+1, next_attempt_at=datetime('now','localtime','+5 minutes'), updated_at=datetime('now','localtime')
                 WHERE id=?1 AND status != 'cancelled'",
                params![job_id, status, error],
            )?)
        }
    };
    match apply() {
        Ok(rows) => rows,
        Err(e) => {
            log::error!("[日历同步] 更新作业 {} 状态失败: {}", job_id, e);
            0
        }
    }
}

/// 同步失败达到这个次数就进死信队列：不再重试，也不再发本地通知。
/// 原来没有上限——密码错了的时候每个待同步期限每 5 分钟弹一条系统通知，
/// 十个期限就是每 5 分钟十条，除了关掉同步没有别的办法停下。
const CALENDAR_MAX_ATTEMPTS: i64 = 10;

/// 失败时是否该发本地通知。只在该作业**第一次**失败时发：
/// `attempts` 在 update_job_status 里已经 +1，所以 1 就是首败。
fn should_notify_on_failure(job_id: &str) -> bool {
    let Ok(conn) = db::open_db() else { return true };
    conn.query_row(
        "SELECT attempts FROM reminder_jobs WHERE id=?1",
        [job_id],
        |r| r.get::<_, i64>(0),
    )
    .map(|attempts| attempts <= 1)
    .unwrap_or(true)
}

/// 执行单个日历同步作业
///
/// 幂等：PUT 同 UID 覆盖更新。
/// delivery_unknown 语义：结果不明（超时/网络错误）时不盲目重 PUT，
/// 先 get_event_etag 对账确认存在性。
/// 返回最终状态（"synced" / "sync_failed" / "delivery_unknown"）。
pub async fn execute_calendar_job(p: CalendarJobPayload) -> &'static str {
    let activity=crate::processing::Activity::start("calendar","同步日历提醒");
    let status=execute_calendar_job_inner(p).await;
    let result=if matches!(status,"synced"|"cancelled") {Ok(())}else{Err(status)};
    activity.finish(&result);
    status
}
async fn execute_calendar_job_inner(p: CalendarJobPayload) -> &'static str {
    let _operation = CALENDAR_OPERATIONS.lock().await;
    let state = db::open_db().ok().and_then(|conn|conn.query_row("SELECT status FROM reminder_jobs WHERE id=?1",[&p.job_id],|r|r.get::<_,String>(0)).ok());
    match state.as_deref() {
        Some("synced") => return "synced",
        Some("pending" | "sync_failed" | "delivery_unknown") => {},
        _ => return "cancelled",
    }
    let result = match open_client() {
        Ok(client) => {
            client
                .upsert_event(
                    &p.uid,
                    &p.summary,
                    &p.description,
                    p.dtstart,
                    30,
                    p.alarm_minutes,
                )
                .await
        }
        Err(e) => Err(caldav::CalDavError::Client(0, e.to_string())),
    };

    match result {
        Ok(etag) => {
            let rows = update_job_status(&p.job_id, "synced", etag.as_deref(), None);
            if rows == 0 {
                // PUT 成功但这一行已经不在可同步状态——只可能是用户在 PUT 在飞的
                // 时候完成/删掉了任务：cancel_jobs_for_entity 只把真正上传过的行
                // 标上 calendar_event_id，pending 行它不标，于是这个刚刚落地的
                // 事件没有任何一条路径会去删。日历里留下一条用户删不掉的提醒。
                // UID 就是 job id 且不可变，删它不会碰到别的作业的事件。
                log::warn!(
                    "[日历同步] 作业 {} 的 PUT 在撤销之后才成功，补删远端事件",
                    p.job_id
                );
                if let Err(error) = delete_calendar_event_by_uid(&p.job_id).await {
                    log::error!("[日历同步] 补删孤儿日历事件 {} 失败: {}", p.job_id, error);
                }
                return "cancelled";
            }
            log::info!("[日历同步] 作业 {} 已同步（etag: {:?}）", p.job_id, etag);
            "synced"
        }
        Err(e) if e.is_delivery_unknown() => {
            // 结果不明：先对账，确认事件是否已写入
            // 必须把"对账失败"和"确认不存在"分开：401/500 时 .ok().flatten()
            // 会得到 None，于是作业被判成 delivery_unknown、还白发一条通知，
            // 而事件其实好好地在那里。
            let reconciled = match open_client() {
                Ok(client) => match client.get_event_etag(&p.uid).await {
                    Ok(found) => Ok(found),
                    Err(error) => Err(error),
                },
                Err(error) => Err(caldav::CalDavError::Client(0, error.to_string())),
            };
            match reconciled {
                Ok(Some(etag)) => {
                    update_job_status(&p.job_id, "synced", Some(&etag), None);
                    log::info!(
                        "[日历同步] 作业 {} 对账确认已写入（etag: {}）",
                        p.job_id,
                        etag
                    );
                    "synced"
                }
                Ok(None) => {
                    mark_calendar_failure(&p.job_id, "delivery_unknown", &e.to_string());
                    log::warn!("[日历同步] 作业 {} 投递结果不明: {}", p.job_id, e);
                    if should_notify_on_failure(&p.job_id) {
                        notify_local(&p.fallback_message);
                    }
                    "delivery_unknown"
                }
                Err(error) => {
                    // 对账本身也没做成：什么都不要改，留给下一轮重试。
                    log::warn!(
                        "[日历同步] 作业 {} 对账失败，保持原状等下一轮: {}",
                        p.job_id,
                        error
                    );
                    "delivery_unknown"
                }
            }
        }
        Err(e) => {
            mark_calendar_failure(&p.job_id, "sync_failed", &e.to_string());
            log::error!("[日历同步] 作业 {} 同步失败: {}", p.job_id, e);
            // 同步失败不阻塞提醒：回退本地通知（执行方互斥：仅在未 synced 时发）
            if should_notify_on_failure(&p.job_id) {
                notify_local(&p.fallback_message);
            }
            "sync_failed"
        }
    }
}

/// 记录一次日历投递失败；超过上限转死信队列，不再重试也不再通知。
fn mark_calendar_failure(job_id: &str, status: &str, error: &str) {
    update_job_status(job_id, status, None, Some(error));
    let Ok(conn) = db::open_db() else { return };
    let attempts: i64 = conn
        .query_row("SELECT attempts FROM reminder_jobs WHERE id=?1", [job_id], |r| {
            r.get(0)
        })
        .unwrap_or(0);
    if attempts >= CALENDAR_MAX_ATTEMPTS {
        // next_attempt_at 推到 2099 年：补同步的筛选条件是
        // `attempts=0 OR next_attempt_at <= now`，这样它就不会再被选中，
        // 而 attempts/时间戳仍然留着可供排查。
        let _ = conn.execute(
            "UPDATE reminder_jobs SET status='dead_lettered', next_attempt_at='2099-01-01 00:00:00',
             updated_at=datetime('now','localtime') WHERE id=?1",
            [job_id],
        );
        log::warn!(
            "[日历同步] 作业 {} 连续失败 {} 次，转入死信队列（不再重试、不再通知）",
            job_id,
            attempts
        );
    }
}

/// 本地通知失败也要留痕：`let _ =` 会把"没提醒成"吞得干干净净，
/// 用户既没看到日历事件也没收到通知，且没有任何地方能查。
fn notify_local(message: &str) {
    if let Err(error) = super::reminder::send_local_notification(message, None, None) {
        log::warn!("[日历同步] 本地通知发送失败: {}", error);
    }
}

// ============================================================
// Tauri Commands
// ============================================================

/// 测试 CalDAV 连接
#[tauri::command]
pub async fn test_caldav_connection() -> Result<String, String> {
    let client = run_blocking(open_client).await?;
    client.test_connection().await.map_err(|e| e.to_string())
}

/// 补同步结果
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CalendarSyncReport {
    /// 待处理作业总数
    pub total: usize,
    /// 本轮成功同步
    pub synced: usize,
    /// 本轮失败（sync_failed / delivery_unknown）
    pub failed: usize,
    /// 已撤销等不再需要投递的作业
    pub skipped: usize,
}

/// 手动把 pending/sync_failed/delivery_unknown 的 reminder_jobs 补同步到日历
/// 每个失败作业至少间隔五分钟重试，断网恢复后仍可继续。
#[tauri::command]
pub async fn sync_reminders_to_calendar() -> Result<CalendarSyncReport, String> {
    // 清理失败不能拦住整个补同步。原来是 `retry_cancelled_calendar_jobs().await?`：
    // 只要有一条取消记录的 DELETE 失败（服务器 503、凭据被轮换、DNS 挂掉），
    // 这条命令在 pending 循环开始之前就返回 Err——用户看到
    // "补同步失败: 日历清理状态保存失败…"，而**一条待同步的期限都没有被尝试**。
    // 提醒引擎每 300 秒调一次同一个命令，于是一条卡住的 DELETE
    // 就把日历投递无限期锁死。错误文本也是错的：写的是"状态保存失败"，
    // 真正失败的是网络/DELETE。
    if let Err(error) = retry_cancelled_calendar_jobs().await {
        log::warn!("[日历同步] 撤销事件清理未完成，继续补同步: {}", error);
    }
    let jobs = run_blocking(|| {
        let conn = db::open_db()?;
        if !caldav::calendar_sync_enabled(&conn) || caldav::load_caldav_config(&conn)?.is_none() { return Ok(Vec::new()); }
        let mut stmt = conn.prepare(
            "SELECT id, masked_content, due_snapshot, offset_snapshot, content, attempts
             FROM reminder_jobs
             WHERE channel = 'calendar'
               AND status IN ('pending', 'sync_failed', 'delivery_unknown')
               AND (attempts=0 OR COALESCE(next_attempt_at,datetime(updated_at,'+5 minutes')) <= datetime('now','localtime'))
             ORDER BY scheduled_at LIMIT 100",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .await?;

    let mut report = CalendarSyncReport {
        total: jobs.len(),
        synced: 0,
        failed: 0,
        skipped: 0,
    };

    for (job_id, masked, due, level, content, _attempts) in jobs {
        let Some(dtstart) = due.as_deref().and_then(parse_due_morning) else {
            update_job_status(&job_id, "sync_failed", None, Some("缺少/无法解析截止日期"));
            report.failed += 1;
            continue;
        };

        let payload = CalendarJobPayload {
            uid: job_id.clone(),
            job_id,
            summary: masked.unwrap_or_else(|| "案件提醒".to_string()),
            description: format!("截止：{}\n由 Casy 补同步", due.as_deref().unwrap_or("")),
            dtstart,
            alarm_minutes: alarm_minutes_for_level(level.as_deref().unwrap_or("R1")),
            fallback_message: content.unwrap_or_default(),
        };

        match execute_calendar_job(payload).await {
            "synced" => report.synced += 1,
            "cancelled" => report.skipped += 1,
            _ => report.failed += 1,
        }
    }

    log::info!(
        "[日历同步] 补同步完成：共 {}，成功 {}，失败 {}，跳过 {}",
        report.total,
        report.synced,
        report.failed,
        report.skipped
    );
    Ok(report)
}

// ============================================================
// 提醒作业撤销（任务完成/删除后清理日历事件）
// ============================================================

/// 按 UID 删除 CalDAV 事件（提醒撤销清理用）
pub(crate) async fn delete_calendar_event_by_uid(uid: &str) -> Result<()> {
    let client = open_client()?;
    client
        .delete_event(uid)
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    log::info!("[日历同步] 已删除日历事件 {}", uid);
    Ok(())
}

async fn finish_calendar_deletion(uid: &str) -> Result<()> {
    let result = delete_calendar_event_by_uid(uid).await;
    let conn = db::open_db()?;
    match result {
        Ok(()) => { conn.execute("UPDATE reminder_jobs SET calendar_event_id=NULL, calendar_etag=NULL,last_error=NULL,updated_at=datetime('now','localtime') WHERE id=?1 AND status='cancelled'", [uid])?; }
        Err(error) => { conn.execute("UPDATE reminder_jobs SET last_error=?2,next_attempt_at=datetime('now','localtime','+5 minutes'),updated_at=datetime('now','localtime') WHERE id=?1 AND status='cancelled'", params![uid,error.to_string()])?; }
    }
    Ok(())
}

async fn retry_cancelled_calendar_jobs() -> Result<(), String> {
    let _operation = CALENDAR_OPERATIONS.lock().await;
    let jobs = run_blocking(|| {
        let conn = db::open_db()?;
        if !caldav::calendar_sync_enabled(&conn) || caldav::load_caldav_config(&conn)?.is_none() { return Ok(Vec::new()); }
        let mut stmt = conn.prepare("SELECT id FROM reminder_jobs WHERE status='cancelled' AND executor='calendar' AND calendar_event_id IS NOT NULL AND (last_error IS NULL OR COALESCE(next_attempt_at,datetime(updated_at,'+5 minutes'))<=datetime('now','localtime')) LIMIT 100")?;
        let rows = stmt.query_map([], |r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }).await?;
    let mut failures=Vec::new();
    for uid in jobs { if let Err(error)=finish_calendar_deletion(&uid).await {failures.push(format!("{uid}: {error}"));} }
    if !failures.is_empty(){return Err(format!("日历清理状态保存失败：{}",failures.join("；")));}
    Ok(())
}

/// Persist cancellation before contacting the server. The UID remains until DELETE succeeds.
pub async fn cancel_jobs_for_entity(entity_type: &str, entity_id: &str) -> Result<usize, String> {
    let _operation = CALENDAR_OPERATIONS.lock().await;
    let et = entity_type.to_string();
    let eid = entity_id.to_string();

    let (synced_uids, cancelled) = run_blocking(move || {
        let mut conn = db::open_db()?;
        let tx = conn.transaction()?;
        // 已同步到日历的作业（ICS UID = job id），撤销后需删除远端事件。
        // 只挑真正 PUT 过的行：status='pending' 的作业从未上传过，
        // dispatch_calendar_channel 插入时也不会写 calendar_event_id。
        // 原先把 pending 一并算进来，于是对这些不存在的 UID 反复发 DELETE，
        // 而 delete_event 对 404 返回 Ok，看起来还"删除成功"。
        let mut stmt = tx.prepare(
            "SELECT id FROM reminder_jobs
             WHERE entity_type=?1 AND entity_id=?2 AND executor='calendar'
               AND status IN ('synced','delivery_unknown','sync_failed')
               AND (calendar_etag IS NOT NULL OR status <> 'sync_failed')",
        )?;
        let uids: Vec<String> = stmt
            .query_map(params![et, eid], |row| row.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        drop(stmt);
        let n = tx.execute(
            // 同理，只有上传过的作业才记 calendar_event_id——这个字段是
             // "远端存在一个对应事件"的唯一标记，retry_cancelled_calendar_jobs
             // 靠它决定要不要重试 DELETE。给 pending 行也打上标记，
             // 等于凭空造出一个永远删不掉的远端事件：失败路径不清标记，
             // 于是每 5 分钟重试一次，无限循环。
            "UPDATE reminder_jobs SET status='cancelled',calendar_event_id=CASE WHEN executor='calendar' AND (calendar_etag IS NOT NULL OR status IN ('synced','delivery_unknown')) THEN id ELSE calendar_event_id END,last_error=NULL,updated_at=datetime('now','localtime')
             WHERE entity_type=?1 AND entity_id=?2
               AND status IN ('pending','synced','delivery_unknown','sync_failed')",
            params![et, eid],
        )?;
        tx.commit()?;
        Ok((uids, n))
    })
    .await?;

    for uid in synced_uids { finish_calendar_deletion(&uid).await.map_err(|error|error.to_string())?; }

    Ok(cancelled)
}

/// 撤销某实体（task/case/hearing/deadline）关联的全部未完成提醒作业
#[tauri::command]
pub async fn cancel_reminder_jobs_for(
    entity_type: String,
    entity_id: String,
) -> Result<serde_json::Value, String> {
    let cancelled = cancel_jobs_for_entity(&entity_type, &entity_id).await?;
    Ok(serde_json::json!({ "cancelledCount": cancelled }))
}

/// 获取日历同步状态
#[tauri::command]
pub async fn get_calendar_sync_status() -> Result<serde_json::Value, String> {
    run_blocking(|| {
        let conn = db::open_db()?;
        let enabled = caldav::calendar_sync_enabled(&conn);
        let configured = caldav::caldav_configured(&conn)?;

        let count = |statuses: &[&str]| -> Result<i64> {
            let placeholders = statuses.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT COUNT(*) FROM reminder_jobs WHERE channel='calendar' AND status IN ({})",
                placeholders
            );
            let mut stmt = conn.prepare(&sql)?;
            let params: Vec<&dyn rusqlite::ToSql> =
                statuses.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            Ok(stmt.query_row(params.as_slice(), |row| row.get(0))?)
        };

        let synced = count(&["synced"])?;
        let pending = count(&["pending"])?;
        let failed = count(&["sync_failed", "delivery_unknown"])?;

        let last_sync_at: Option<String> = conn
            .query_row(
                "SELECT MAX(updated_at) FROM reminder_jobs WHERE channel='calendar' AND status='synced'",
                [],
                |row| row.get(0),
            )
            .ok()
            .flatten();

        Ok(serde_json::json!({
            "enabled": enabled,
            "configured": configured,
            "syncedCount": synced,
            "pendingCount": pending,
            "failedCount": failed,
            "lastSyncAt": last_sync_at,
        }))
    })
    .await
}

#[cfg(test)]
mod due_time_tests {
    use super::*;

    /// `<input type="time">` 给 HH:MM，但任务补丁校验器同时接受 HH:MM:SS，
    /// AI/API 路径送得进 `14:30:00`。只认 HH:MM 的话，这个值会静默落到
    /// 09:00——日历事件和警报整体偏移 5.5 小时。
    #[test]
    fn a_time_with_seconds_is_not_silently_moved_to_nine_in_the_morning() {
        let parsed = parse_due_datetime("2026-03-10", Some("14:30:00")).unwrap();
        assert_eq!(parsed.to_string(), "2026-03-10 14:30:00");
    }

    #[test]
    fn a_time_without_seconds_still_works_and_the_default_is_nine() {
        assert_eq!(
            parse_due_datetime("2026-03-10", Some("14:30")).unwrap().to_string(),
            "2026-03-10 14:30:00"
        );
        assert_eq!(
            parse_due_datetime("2026-03-10", None).unwrap().to_string(),
            "2026-03-10 09:00:00"
        );
    }

    /// 认不出的时间点退回 09:00，而不是把整天搞丢。
    #[test]
    fn an_unparsable_time_falls_back_to_the_morning_default() {
        assert_eq!(
            parse_due_datetime("2026-03-10", Some("not-a-time")).unwrap().to_string(),
            "2026-03-10 09:00:00"
        );
        assert!(parse_due_datetime("not-a-date", Some("14:30")).is_none());
    }

    /// parse_due_morning 是补同步的入口：截止日期列里可能存的是完整时间戳，
    /// 那时应当尊重它自带的时分秒，不要一律压到 09:00。
    #[test]
    fn a_full_timestamp_in_the_due_column_keeps_its_own_time() {
        assert_eq!(
            parse_due_morning("2026-03-10 16:45:00").unwrap().to_string(),
            "2026-03-10 16:45:00"
        );
        assert_eq!(
            parse_due_morning("2026-03-10").unwrap().to_string(),
            "2026-03-10 09:00:00"
        );
    }
}

#[cfg(test)]
mod failure_cap_tests {
    use super::*;

    fn fresh_db() -> crate::db::ManagedConnection {
        crate::db::enable_test_mode();
        let conn = db::open_db().unwrap();
        crate::db::init_db(&conn).unwrap();
        conn
    }

    /// 密码错了的时候，旧实现让每个待同步期限每 5 分钟弹一条系统通知，永远不停。
    /// 现在有上限：到达后转死信队列，补同步的筛选条件
    /// （attempts=0 OR next_attempt_at <= now）也不会再选中它。
    #[test]
    fn repeated_failures_end_in_the_dead_letter_queue_instead_of_forever() {
        let _lock = crate::db::TEST_DB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let conn = fresh_db();
        conn.execute(
            "INSERT INTO reminder_jobs (id, entity_type, entity_id, channel, executor, scheduled_at, status)
             VALUES ('cal-1','case','case-1','calendar','calendar','2026-03-10 09:00:00','pending')",
            [],
        )
        .unwrap();

        for _ in 0..CALENDAR_MAX_ATTEMPTS {
            mark_calendar_failure("cal-1", "sync_failed", "CalDAV 密码错误");
        }

        let (status, attempts, next): (String, i64, String) = conn
            .query_row(
                "SELECT status, attempts, next_attempt_at FROM reminder_jobs WHERE id='cal-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "dead_lettered");
        assert_eq!(attempts, CALENDAR_MAX_ATTEMPTS);
        assert!(next.as_str() > "2026-01-01 00:00:00", "next_attempt_at 必须推到未来，{next}");

        // 首败才通知：attempts=1 时该发，之后不该再发。
        assert!(!should_notify_on_failure("cal-1"));
    }

    /// 只失败一两次时照旧重试、照旧通知——上限不能把正常的临时故障也埋掉。
    #[test]
    fn a_single_failure_still_retries_and_notifies() {
        let _lock = crate::db::TEST_DB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let conn = fresh_db();
        conn.execute(
            "INSERT INTO reminder_jobs (id, entity_type, entity_id, channel, executor, scheduled_at, status)
             VALUES ('cal-2','case','case-2','calendar','calendar','2026-03-10 09:00:00','pending')",
            [],
        )
        .unwrap();
        mark_calendar_failure("cal-2", "sync_failed", "网络中断");
        let (status, attempts): (String, i64) = conn
            .query_row(
                "SELECT status, attempts FROM reminder_jobs WHERE id='cal-2'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "sync_failed");
        assert_eq!(attempts, 1);
        assert!(should_notify_on_failure("cal-2"));
    }
}
