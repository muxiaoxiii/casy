//! 应用内通知中心（W2 · Linear 式 Inbox-Zero：处理即消失， dismissed_at 非空即隐藏）
use rusqlite::params;
use serde::Serialize;

use super::run_blocking;
use crate::db;

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AppNotification {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub body: Option<String>,
    pub payload_json: Option<String>,
    pub created_at: Option<String>,
    pub read_at: Option<String>,
}

fn row_to_notification(row: &rusqlite::Row) -> rusqlite::Result<AppNotification> {
    Ok(AppNotification {
        id: row.get("id")?,
        kind: row.get("type")?,
        title: row.get("title")?,
        body: row.get("body")?,
        payload_json: row.get("payload_json")?,
        created_at: row.get("created_at")?,
        read_at: row.get("read_at")?,
    })
}

const SELECT_ACTIVE: &str = "SELECT id, type, title, body, payload_json, created_at, read_at
     FROM notifications WHERE dismissed_at IS NULL";

/// 列出通知中心活跃通知（未 dismissed），新的在前
#[tauri::command]
pub async fn list_notifications() -> Result<Vec<AppNotification>, String> {
    run_blocking(|| {
        let conn = db::open_db()?;
        if let Err(error) = super::rest_day_reminders::refresh(&conn, chrono::Local::now().date_naive()) {
            log::warn!("休息日提醒检查失败: {error}");
        }
        let mut stmt = conn.prepare(&format!("{SELECT_ACTIVE} ORDER BY created_at DESC"))?;
        let rows = stmt.query_map([], row_to_notification)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .await
}

/// 未读数量（顶栏铃铛角标）
#[tauri::command]
pub async fn unread_notification_count() -> Result<i64, String> {
    run_blocking(|| {
        let conn = db::open_db()?;
        if let Err(error) = super::rest_day_reminders::refresh(&conn, chrono::Local::now().date_naive()) {
            log::warn!("休息日提醒检查失败: {error}");
        }
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM notifications WHERE dismissed_at IS NULL AND read_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(n)
    })
    .await
}

/// 写入一条通知（供 reminder / OCR / smart rules 等内部复用，也暴露给前端测试）
#[tauri::command]
pub async fn create_notification(
    kind: String,
    title: String,
    body: Option<String>,
    payload_json: Option<String>,
) -> Result<String, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let id = db::new_id();
        conn.execute(
            "INSERT INTO notifications (id, type, title, body, payload_json) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, kind, title, body, payload_json],
        )?;
        Ok(id)
    })
    .await
}

#[tauri::command]
pub async fn mark_notification_read(id: String) -> Result<(), String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute(
            "UPDATE notifications SET read_at = datetime('now','localtime') WHERE id = ?1 AND read_at IS NULL",
            params![id],
        )?;
        Ok(())
    })
    .await
}

/// Inbox-Zero 核心：处理一条即消失一条
#[tauri::command]
pub async fn dismiss_notification(id: String) -> Result<(), String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute(
            "UPDATE notifications SET dismissed_at = datetime('now','localtime') WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn dismiss_all_notifications() -> Result<i64, String> {
    run_blocking(|| {
        let conn = db::open_db()?;
        let n = conn.execute(
            "UPDATE notifications SET dismissed_at = datetime('now','localtime') WHERE dismissed_at IS NULL",
            [],
        )?;
        Ok(n as i64)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 通知中心此前 0 条测试。这里钉的是**前端两个页签依赖的语义**：
    /// 「待处理」= 未 dismissed 且未读，「已处理」= 未 dismissed 但已读；
    /// 以及"全部清空"把这两类一起清掉（条件只有 dismissed_at IS NULL）——
    /// NotificationBell 的 dismissAll 因此整份清空本地列表。
    async fn fresh_db() -> db::ManagedConnection {
        crate::db::enable_test_mode();
        let conn = db::open_db().unwrap();
        crate::db::init_db(&conn).unwrap();
        conn
    }

    /// 读回某一行的 (read_at, dismissed_at)
    fn state(conn: &db::ManagedConnection, title: &str) -> (Option<String>, Option<String>) {
        conn.query_row(
            "SELECT read_at, dismissed_at FROM notifications WHERE title = ?1",
            [title],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn pending_and_handled_rows_are_both_listed_but_dismissed_is_not() {
        let _lock = crate::db::TEST_DB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 锁不能跨 .await 持有（clippy::await_holding_lock），所以用例本体是同步的，
        // 由 block_on 驱动那些 async 命令。
        tauri::async_runtime::block_on(async {
            let _conn = fresh_db().await;

            create_notification("reminder".into(), "notif-test-pending".into(), None, None).await.unwrap();
            let handled = create_notification("reminder".into(), "notif-test-handled".into(), None, None).await.unwrap();
            mark_notification_read(handled).await.unwrap();
            let gone = create_notification("reminder".into(), "notif-test-gone".into(), None, None).await.unwrap();
            dismiss_notification(gone).await.unwrap();

            let titles: Vec<String> = list_notifications()
                .await
                .unwrap()
                .into_iter()
                .map(|n| n.title)
                .collect();
            assert!(titles.contains(&"notif-test-pending".to_string()), "未读项必须在列表里，「待处理」页签靠它");
            assert!(titles.contains(&"notif-test-handled".to_string()), "已读但没清掉的也必须在列表里，「已处理」页签靠它");
            assert!(!titles.contains(&"notif-test-gone".to_string()), "dismissed 的项不许再出现");
        })
    }

    /// 临时库在整个 `--lib` 进程里是共享的（`db_path()` 是 OnceLock），别的测试模块
    /// 可能留下没清掉的通知，所以只断言增量、不断言绝对值。
    #[test]
    fn unread_count_tracks_only_active_unread_rows() {
        let _lock = crate::db::TEST_DB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 锁不能跨 .await 持有（clippy::await_holding_lock），所以用例本体是同步的，
        // 由 block_on 驱动那些 async 命令。
        tauri::async_runtime::block_on(async {
            let _conn = fresh_db().await;
            let before = unread_notification_count().await.unwrap();

            let pending = create_notification("reminder".into(), "notif-test-unread".into(), None, None).await.unwrap();
            assert_eq!(unread_notification_count().await.unwrap(), before + 1, "插入一条未读，角标 +1");

            mark_notification_read(pending.clone()).await.unwrap();
            assert_eq!(unread_notification_count().await.unwrap(), before, "读过之后不再计入未读");

            dismiss_notification(pending).await.unwrap();
            assert_eq!(unread_notification_count().await.unwrap(), before, "清掉之后也不再计入");
        })
    }

    #[test]
    fn dismiss_all_clears_pending_and_handled_rows_alike() {
        let _lock = crate::db::TEST_DB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 锁不能跨 .await 持有（clippy::await_holding_lock），所以用例本体是同步的，
        // 由 block_on 驱动那些 async 命令。
        tauri::async_runtime::block_on(async {
            let conn = fresh_db().await;

            create_notification("reminder".into(), "notif-test-da-pending".into(), None, None).await.unwrap();
            let handled = create_notification("reminder".into(), "notif-test-da-handled".into(), None, None).await.unwrap();
            mark_notification_read(handled).await.unwrap();

            let cleared = dismiss_all_notifications().await.unwrap();

            let (_, pending_dismissed) = state(&conn, "notif-test-da-pending");
            assert!(pending_dismissed.is_some(), "还没处理的必须被清掉");

            let (handled_read, handled_dismissed) = state(&conn, "notif-test-da-handled");
            assert!(handled_read.is_some(), "它本来是已处理的");
            assert!(
                handled_dismissed.is_some(),
                "已处理档案同样被清掉——条件只有 dismissed_at IS NULL，不区分读没读。NotificationBell 的 dismissAll 因此整份清空"
            );
            assert!(cleared >= 2, "返回值是本次真的清掉的条数");
        })
    }

    /// 稍后提醒是"先 dismiss，1 小时后按原 payload 重新 create"（snoozeOne）。
    /// payload 丢了用户就白等一小时：跳转目标、案件 id 全在里面。
    /// 顺带钉住 `#[serde(rename = "type")]`——前端的 typeIcon(n.type) 读的就是它。
    #[test]
    fn payload_and_kind_round_trip_through_the_list() {
        let _lock = crate::db::TEST_DB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 锁不能跨 .await 持有（clippy::await_holding_lock），所以用例本体是同步的，
        // 由 block_on 驱动那些 async 命令。
        tauri::async_runtime::block_on(async {
            let _conn = fresh_db().await;
            let payload = serde_json::json!({"caseId": "c1", "taskId": null, "calendarDate": null}).to_string();

            let id = create_notification(
                "reminder".into(),
                "notif-test-snooze".into(),
                Some("正文".into()),
                Some(payload.clone()),
            )
            .await
            .unwrap();

            let found = list_notifications()
                .await
                .unwrap()
                .into_iter()
                .find(|n| n.id == id)
                .expect("刚插入的通知必须能读回来");
            assert_eq!(found.kind, "reminder", "DTO 的 kind 要序列化成 type，前端按 type 取图标");
            assert_eq!(found.payload_json.as_deref(), Some(payload.as_str()), "payload 原样往返，稍后提醒才补得回同一条");
            assert_eq!(found.body.as_deref(), Some("正文"));
            assert!(found.read_at.is_none(), "新建的通知是未读");
        })
    }
}
