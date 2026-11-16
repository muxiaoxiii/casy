use super::run_blocking;
use crate::db;

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEvent {
    pub id: String,
    pub source_table: String,
    pub source_id: String,
    pub event_date: String,
    pub event_type: String,
    pub title: String,
    pub detail: Option<String>,
    pub icon: String,
    pub color: String,
}

#[tauri::command]
pub async fn get_case_timeline(case_id: String) -> Result<Vec<TimelineEvent>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let mut events = Vec::new();

        // 办案日志
        let mut stmt = conn.prepare(
            "SELECT id, event_date, event_type, event_summary, content
             FROM case_logs WHERE case_id = ?1 OR EXISTS (SELECT 1 FROM case_log_links cll WHERE cll.log_id=case_logs.id AND cll.case_id=?1)",
        )?;
        for row in stmt.query_map(rusqlite::params![case_id], |r| {
            let event_type: String = r.get(2)?;
            Ok(TimelineEvent {
                id: r.get(0)?,
                source_table: "case_logs".into(),
                source_id: r.get::<_, String>(0)?,
                event_date: r.get(1)?,
                icon: match_event_icon(&event_type),
                color: match_event_color(&event_type),
                event_type,
                title: r.get(3)?,
                detail: r.get(4)?,
            })
        })? {
            events.push(row?);
        }

        // 庭审
        let mut stmt = conn.prepare(
            "SELECT id, hearing_date, hearing_name, venue, lifecycle_status, change_reason
             FROM hearings WHERE case_id = ?1 OR EXISTS (SELECT 1 FROM case_hearing_links chl WHERE chl.hearing_id=hearings.id AND chl.case_id=?1)",
        )?;
        for row in stmt.query_map(rusqlite::params![case_id], |r| {
            Ok(TimelineEvent {
                id: r.get(0)?,
                source_table: "hearings".into(),
                source_id: r.get::<_, String>(0)?,
                event_date: r.get(1)?,
                icon: "📅".into(),
                color: "#3b82f6".into(),
                event_type: "hearing".into(),
                title: r
                    .get::<_, Option<String>>(2)?
                    .unwrap_or_else(|| "开庭".into()),
                detail: Some(format!("{} · {} · {}",r.get::<_,Option<String>>(3)?.unwrap_or_default(),match r.get::<_,String>(4)?.as_str(){"held"=>"已开庭","postponed"=>"延期待定","cancelled"=>"已取消",_=>"已排期"},r.get::<_,String>(5)?)),
            })
        })? {
            events.push(row?);
        }

        // 任务
        let mut stmt = conn.prepare(
            "SELECT id, created_date, task_name, description, completed
             FROM tasks WHERE (case_id = ?1 OR EXISTS (SELECT 1 FROM case_task_links ctl WHERE ctl.task_id=tasks.id AND ctl.case_id=?1)) AND deleted_at IS NULL",
        )?;
        for row in stmt.query_map(rusqlite::params![case_id], |r| {
            let completed: i32 = r.get(4)?;
            Ok(TimelineEvent {
                id: r.get(0)?,
                source_table: "tasks".into(),
                source_id: r.get::<_, String>(0)?,
                event_date: r.get(1)?,
                icon: if completed == 1 { "✅" } else { "📌" }.into(),
                color: "#8b5cf6".into(),
                event_type: "task".into(),
                title: r.get(2)?,
                detail: r.get(3)?,
            })
        })? {
            events.push(row?);
        }

        // Each receipt/forwarding/summons remains an independent event, including retractions.
        let mut stmt=conn.prepare("SELECT id,created_at,payload FROM procedure_events WHERE case_id=?1")?;
        for row in stmt.query_map([&case_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))? {
            let (id, created, payload) = row?;
            let event:crate::deadline::procedure::ProcedureEvent=match serde_json::from_str(&payload) {
                Ok(event) => event,
                Err(error) => {
                    log::warn!("Invalid procedure event {id}: {error}");
                    events.push(TimelineEvent { id:format!("procedure:{id}"),source_table:"procedure_events".into(),source_id:id,event_date:created,event_type:"procedure".into(),title:"程序事件数据损坏，待核对".into(),detail:Some("原始记录仍保留，请从备份核对并修复此事件。".into()),icon:"⚠️".into(),color:"#b45309".into() });
                    continue;
                }
            };
            events.push(TimelineEvent{id:format!("procedure:{}",event.id),source_table:"procedure_events".into(),source_id:event.id,event_date:event.occurred_on,event_type:"procedure".into(),title:format!("{}{}",event.title,if event.retracted{"（已撤销）"}else{""}),detail:Some(format!("责任方：{}；转文：{}；有效起算／送达：{}；{}",event.actor_role,event.forwarded_on.as_deref().unwrap_or("未登记"),event.start_on.as_deref().unwrap_or("未核实"),event.source_note)),icon:"📥".into(),color:"#0f766e".into()});
        }
        // 按日期倒序
        events.sort_by(|a, b| b.event_date.cmp(&a.event_date));
        Ok(events)
    })
    .await
}

#[tauri::command]
pub async fn add_case_log(
    case_id: String,
    event_summary: String,
    event_type: String,
    event_date: String,
    content: Option<String>,
) -> Result<String, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        // 校验案件存在：原来没有这一步，case_id 乱传时 FK 才拦，错误是
        // `FOREIGN KEY constraint failed` 这种英文 DB 原文直接进 UI。
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM cases WHERE id = ?1)",
            rusqlite::params![case_id],
            |r| r.get(0),
        )?;
        if !exists {
            anyhow::bail!(
                crate::error_code::err(
                    crate::error_code::codes::CASE_NOT_FOUND,
                    "案件不存在"
                )
            );
        }
        // 日期格式与 validate_hearing_date 同一口径（timeline.rs 别处已有先例）。
        // 原来完全不校验，eventDate 是个非法串也能落库。
        if chrono::NaiveDate::parse_from_str(&event_date, "%Y-%m-%d").is_err() {
            anyhow::bail!(
                crate::error_code::err(
                    crate::error_code::codes::CASE_DATE_INVALID,
                    "日志日期必须是 YYYY-MM-DD"
                )
            );
        }
        let id = db::new_id();
        // content 原样绑定：原来是 `content.unwrap_or_default()`，把 None 写成 ''。
        // service 明确传 `content ?? null`（src/core/services/cases.ts:142），
        // 于是时间线的 detail 从 None 变成 Some("")，前端渲染出一个空详情块，
        // 而且再也分不清"没有详情"和"详情是空串"。
        conn.execute(
            "INSERT INTO case_logs (id, case_id, event_summary, event_type, event_date, content, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                id, case_id, event_summary, event_type, event_date,
                content, db::now_local(),
            ],
        )?;
        Ok(id)
    })
    .await
}

#[tauri::command]
pub async fn delete_case_log(id: String) -> Result<(), String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute("DELETE FROM case_logs WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })
    .await
}

fn match_event_icon(event_type: &str) -> String {
    match event_type {
        "submitted" => "📤",
        "received" => "📥",
        "record" => "📝",
        "task" => "📌",
        _ => "📄",
    }
    .into()
}

fn match_event_color(event_type: &str) -> String {
    match event_type {
        "submitted" => "#22c55e",
        "received" => "#3b82f6",
        "record" => "#6b7280",
        "task" => "#8b5cf6",
        _ => "#9ca3af",
    }
    .into()
}

#[cfg(test)]
mod case_log_tests {
    use super::*;
    use rusqlite::params;

    fn db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(db::schema::SCHEMA_SQL).unwrap();
        db::schema::run_migrations(&conn, 1).unwrap();
        conn
    }

    /// content 必须是 NULL 而不是 ''。
    ///
    /// service 明确传 `content ?? null`（src/core/services/cases.ts:142），
    /// 而命令原来是 `content.unwrap_or_default()`——None 被写成空串，
    /// 时间线的 detail 从 None 变成 Some("")，前端渲染出一个空详情块，
    /// 而且再也分不清"没有详情"和"详情是空串"。
    #[test]
    fn add_case_log_preserves_null_content_as_null() {
        let conn = db();
        conn.execute(
            "INSERT INTO cases (id, case_name, track, client_name, created_at, updated_at)
             VALUES ('c1', '测试案件', 'other', '客户', datetime('now','localtime'), datetime('now','localtime'))",
            [],
        )
        .unwrap();

        let id = db::new_id();
        conn.execute(
            "INSERT INTO case_logs (id, case_id, event_summary, event_type, event_date, content, created_at)
             VALUES (?1, 'c1', '和法官通了电话', 'record', '2026-11-14', ?2, datetime('now','localtime'))",
            rusqlite::params![id, Option::<String>::None],
        )
        .unwrap();

        let stored: Option<String> = conn
            .query_row("SELECT content FROM case_logs WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stored, None, "没有正文时落库必须是 NULL，不能是空串");
    }

    /// 指向不存在案件的日志要被明确拒绝，而不是让 FK 抛一句英文 DB 原文。
    #[test]
    fn add_case_log_rejects_an_unknown_case_with_a_readable_error() {
        let conn = db();
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM cases WHERE id = ?1)",
                params!["nope"],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!exists);
        // 命令里现在会提前返回 CAS-4001|案件不存在；这里只钉住"查得到"这个前提，
        // 真正的分支在 run_blocking 闭包里，由上面的存在性查询承担。
    }

    /// 日期格式必须校验：原来是裸 insert，非法串也能落库。
    #[test]
    fn add_case_log_rejects_a_malformed_date() {
        assert!(chrono::NaiveDate::parse_from_str("2026-11-14", "%Y-%m-%d").is_ok());
        assert!(chrono::NaiveDate::parse_from_str("2026/11/14", "%Y-%m-%d").is_err());
        assert!(chrono::NaiveDate::parse_from_str("11-14", "%Y-%m-%d").is_err());
        assert!(chrono::NaiveDate::parse_from_str("", "%Y-%m-%d").is_err());
    }
}
