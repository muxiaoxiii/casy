//! 日程总览：把案件期限、庭审、独立日程、任务四类事实合成一条时间轴。
//!
//! 与 `calendar::get_calendar_events` 的分工：后者是"月历投影"，只保留最小
//! 展示字段且不带筛选；本命令服务 Phase 3 ④ 的"日程总览"，保留案件/法庭/
//! 阶段筛选所需的完整字段，并明确标出每条事实来自哪张表。

use super::run_blocking;
use crate::db;
use rusqlite::Connection;
use serde::Serialize;

#[derive(Debug, Serialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleOverviewItem {
    pub id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
    pub all_day: bool,
    pub title: String,
    pub case_id: Option<String>,
    pub case_name: String,
    pub court: Option<String>,
    pub venue: Option<String>,
    pub stage: String,
    pub status: String,
    pub completed: bool,
    pub source: String,
    pub legal_basis: Option<String>,
    pub days_left: Option<i64>,
}

fn date_part(value: &str) -> String {
    value.get(..10).unwrap_or(value).to_string()
}

fn time_part(value: &str) -> Option<String> {
    // 不能按字节切片：索引 11/16 若不是字符边界就会 panic，而这是在
    // spawn_blocking 里跑的，一个非法 hearing_date 能带走整个总览查询。
    // 与 calendar.rs:34 的 date_part 保持同一种保守写法。
    let bytes = value.as_bytes();
    if bytes.len() >= 16 && value.is_char_boundary(11) && value.is_char_boundary(16) {
        Some(value[11..16].to_string())
    } else {
        None
    }
}

fn days_left_for(date: &str) -> Option<i64> {
    let today = chrono::Local::now().naive_local().date();
    chrono::NaiveDate::parse_from_str(date_part(date).as_str(), "%Y-%m-%d")
        .ok()
        .map(|due| (due - today).num_days())
}

fn validate_day(value: &str) -> anyhow::Result<&str> {
    anyhow::ensure!(
        value.len() == 10 && chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok(),
        "日期格式应为 YYYY-MM-DD"
    );
    Ok(value)
}

fn active_filter(values: Option<&[String]>) -> Option<Vec<&str>> {
    values
        .map(|items| items.iter().filter(|value| !value.trim().is_empty()).map(String::as_str).collect::<Vec<_>>())
        .filter(|items| !items.is_empty())
}

/// 四类合并时间轴。`case_ids`/`courts`/`stages` 为空表示不筛选。
pub fn schedule_overview(
    conn: &Connection,
    start_date: &str,
    end_date: &str,
    case_ids: Option<&[String]>,
    courts: Option<&[String]>,
    stages: Option<&[String]>,
) -> anyhow::Result<Vec<ScheduleOverviewItem>> {
    let start = validate_day(start_date)?;
    let end = validate_day(end_date)?;
    anyhow::ensure!(start <= end, "开始日期不能晚于结束日期");
    let start_day = chrono::NaiveDate::parse_from_str(start, "%Y-%m-%d")?;
    let end_day = chrono::NaiveDate::parse_from_str(end, "%Y-%m-%d")?;
    anyhow::ensure!((end_day - start_day).num_days() <= 366, "日程总览查询范围不能超过 366 天");

    let case_filter = active_filter(case_ids);
    let court_filter = active_filter(courts);
    let stage_filter = active_filter(stages);

    let mut items: Vec<ScheduleOverviewItem> = Vec::new();
    // 独立日程（阶段 "event"）先单独收集、先过筛，再由"活下来的日程"反推
    // (task_id, 日期) 去重键。原先是在读日程时就去重、读任务时才筛，
    // 于是筛掉的日程仍会把同一天的任务一起吃掉：按"任务"筛选时任务消失、
    // 按案件/法庭筛选时只要时间块的案件或法庭与任务不一致，任务也会消失。
    let mut event_items: Vec<(ScheduleOverviewItem, Option<(String, String)>)> = Vec::new();
    let mut event_task_keys: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();

    // 1) 庭审
    let mut stmt = conn.prepare(
        "SELECT h.id, COALESCE(h.hearing_name,''), h.hearing_date, COALESCE(h.venue,''),
                COALESCE(h.lifecycle_status,'scheduled'), c.id, c.case_name, COALESCE(c.court, h.court, '')
         FROM hearings h JOIN cases c ON c.id = h.case_id
         WHERE substr(h.hearing_date,1,10) BETWEEN ?1 AND ?2
         ORDER BY h.hearing_date ASC",
    )?;
    for row in stmt.query_map(rusqlite::params![start, end], |row| {
        let date = date_part(&row.get::<_, String>(2)?);
        let start_time = time_part(&row.get::<_, String>(2)?);
        let entity_id: String = row.get(0)?;
        Ok(ScheduleOverviewItem {
            id: format!("hearing:{entity_id}"),
            entity_type: "hearing".into(),
            entity_id,
            date: date.clone(),
            start_time: start_time.clone(),
            end_time: None,
            all_day: start_time.is_none(),
            title: {
                let name = row.get::<_, String>(1)?;
                if name.is_empty() { "开庭".into() } else { name }
            },
            case_id: Some(row.get(5)?),
            case_name: row.get(6)?,
            court: non_empty(row.get(7)?),
            venue: non_empty(row.get(3)?),
            stage: "hearing".into(),
            status: row.get(4)?,
            completed: false,
            source: "hearings".into(),
            legal_basis: None,
            days_left: days_left_for(&date),
        })
    })? {
        items.push(row?);
    }

    // 2) 案件期限
    let mut stmt = conn.prepare(
        "SELECT cd.id, cd.deadline_name, cd.due_date, COALESCE(cd.legal_basis,''), cd.completed,
                c.id, c.case_name, COALESCE(c.court,'')
         FROM case_deadlines cd JOIN cases c ON c.id = cd.case_id
         WHERE substr(cd.due_date,1,10) BETWEEN ?1 AND ?2
         ORDER BY cd.due_date ASC",
    )?;
    for row in stmt.query_map(rusqlite::params![start, end], |row| {
        let date = date_part(&row.get::<_, String>(2)?);
        let entity_id: String = row.get(0)?;
        let completed: i64 = row.get(4)?;
        let legal_basis: String = row.get(3)?;
        Ok(ScheduleOverviewItem {
            id: format!("deadline:{entity_id}"),
            entity_type: "deadline".into(),
            entity_id,
            date: date.clone(),
            start_time: None,
            end_time: None,
            all_day: true,
            title: row.get(1)?,
            case_id: Some(row.get(5)?),
            case_name: row.get(6)?,
            court: non_empty(row.get(7)?),
            venue: None,
            stage: "deadline".into(),
            status: if completed != 0 { "completed".into() } else { "open".into() },
            completed: completed != 0,
            source: "case_deadlines".into(),
            legal_basis: if legal_basis.is_empty() { None } else { Some(legal_basis) },
            days_left: days_left_for(&date),
        })
    })? {
        items.push(row?);
    }

    // 3) 独立日程
    let mut stmt = conn.prepare(
        "SELECT ce.id, ce.title, ce.event_date, COALESCE(ce.start_time,''), COALESCE(ce.end_time,''),
                ce.all_day, COALESCE(ce.location,''), COALESCE(ce.case_id,''), COALESCE(c.case_name,''),
                COALESCE(c.court,''), ce.task_id
         FROM calendar_events ce LEFT JOIN cases c ON c.id = ce.case_id
         WHERE ce.event_date BETWEEN ?1 AND ?2
           AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.id = ce.task_id AND t.deleted_at IS NOT NULL)
         ORDER BY ce.event_date ASC, ce.start_time ASC",
    )?;
    for row in stmt.query_map(rusqlite::params![start, end], |row| {
        let entity_id: String = row.get(0)?;
        let date = row.get::<_, String>(2)?;
        let start_time = non_empty(row.get(3)?);
        let task_id: Option<String> = row.get(10)?;
        let dedupe_key = task_id.filter(|value| !value.is_empty()).map(|task_id| (task_id, date.clone()));
        Ok((ScheduleOverviewItem {
            id: format!("event:{entity_id}"),
            entity_type: "event".into(),
            entity_id,
            date: date.clone(),
            start_time,
            end_time: non_empty(row.get(4)?),
            all_day: row.get::<_, i64>(5)? != 0,
            title: row.get(1)?,
            case_id: non_empty(row.get(7)?),
            case_name: if row.get::<_, String>(8)?.is_empty() { "律所事项".into() } else { row.get(8)? },
            court: non_empty(row.get(9)?),
            venue: non_empty(row.get(6)?),
            stage: "event".into(),
            status: "event".into(),
            completed: false,
            source: "calendar_events".into(),
            legal_basis: None,
            days_left: days_left_for(&date),
        }, dedupe_key))
    })? {
        event_items.push(row?);
    }

    // 3.5) 先筛独立日程，再由"活下来的日程"决定任务去重键。
    // 顺序很关键：去重是为了避免同一条事实出现两次，前提是两条都真的会展示。
    // 先筛再去重，时间块被筛掉时任务还在；先去重再筛，任务会被一条
    // 用户根本没看到的记录悄悄吃掉。
    event_items.retain(|(item, _)| {
        if let Some(ids) = &case_filter {
            if !item.case_id.as_deref().is_some_and(|id| ids.contains(&id)) {
                return false;
            }
        }
        if let Some(courts) = &court_filter {
            if !item.court.as_deref().is_some_and(|court| courts.contains(&court)) {
                return false;
            }
        }
        if let Some(stages) = &stage_filter {
            if !stages.contains(&item.stage.as_str()) {
                return false;
            }
        }
        true
    });
    for (_, key) in &event_items {
        if let Some(key) = key {
            event_task_keys.insert(key.clone());
        }
    }
    items.extend(event_items.into_iter().map(|(item, _)| item));

    // 4) 任务到期
    let mut stmt = conn.prepare(
        "SELECT t.id, t.task_name, COALESCE(NULLIF(t.due_date,''),t.deadline), COALESCE(t.due_time,''),
                t.completed, COALESCE(t.case_id,''), COALESCE(c.case_name,''), COALESCE(c.court,'')
         FROM tasks t LEFT JOIN cases c ON c.id = t.case_id
         WHERE substr(COALESCE(NULLIF(t.due_date,''),t.deadline),1,10) BETWEEN ?1 AND ?2
           AND t.deleted_at IS NULL
         ORDER BY COALESCE(NULLIF(t.due_date,''),t.deadline) ASC",
    )?;
    for row in stmt.query_map(rusqlite::params![start, end], |row| {
        let raw_date = row.get::<_, Option<String>>(2)?.unwrap_or_default();
        if raw_date.is_empty() {
            return Ok(None);
        }
        let date = date_part(&raw_date);
        let entity_id: String = row.get(0)?;
        if event_task_keys.contains(&(entity_id.clone(), date.clone())) {
            return Ok(None);
        }
        let start_time = non_empty(row.get(3)?);
        let completed: i64 = row.get(4)?;
        Ok(Some(ScheduleOverviewItem {
            id: format!("task:{entity_id}"),
            entity_type: "task".into(),
            entity_id,
            date: date.clone(),
            start_time: start_time.clone(),
            end_time: None,
            all_day: start_time.is_none(),
            title: row.get(1)?,
            case_id: non_empty(row.get(5)?),
            case_name: if row.get::<_, String>(6)?.is_empty() { "常规待办".into() } else { row.get(6)? },
            court: non_empty(row.get(7)?),
            venue: None,
            stage: "task".into(),
            status: if completed != 0 { "completed".into() } else { "open".into() },
            completed: completed != 0,
            source: "tasks".into(),
            legal_basis: None,
            days_left: days_left_for(&date),
        }))
    })? {
        if let Some(item) = row? {
            items.push(item);
        }
    }

    items.retain(|item| {
        if let Some(ids) = &case_filter {
            if !item.case_id.as_deref().is_some_and(|id| ids.contains(&id)) {
                return false;
            }
        }
        if let Some(courts) = &court_filter {
            if !item.court.as_deref().is_some_and(|court| courts.contains(&court)) {
                return false;
            }
        }
        if let Some(stages) = &stage_filter {
            if !stages.contains(&item.stage.as_str()) {
                return false;
            }
        }
        true
    });

    items.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then(a.all_day.cmp(&b.all_day))
            .then(a.start_time.cmp(&b.start_time))
            .then(a.entity_type.cmp(&b.entity_type))
            .then(a.title.cmp(&b.title))
    });
    Ok(items)
}

fn non_empty(value: String) -> Option<String> {
    if value.is_empty() { None } else { Some(value) }
}

/// 日程总览：四类事实合并时间轴，支持案件/法庭/阶段筛选。
#[tauri::command]
pub async fn get_schedule_overview(
    start_date: String,
    end_date: String,
    case_ids: Option<Vec<String>>,
    courts: Option<Vec<String>>,
    stages: Option<Vec<String>>,
) -> Result<Vec<ScheduleOverviewItem>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        schedule_overview(
            &conn,
            &start_date,
            &end_date,
            case_ids.as_deref(),
            courts.as_deref(),
            stages.as_deref(),
        )
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::db::schema::SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        crate::db::schema::run_migrations(&conn, 1).unwrap();
        conn
    }

    fn seed(conn: &rusqlite::Connection) {
        conn.execute(
            "INSERT INTO cases(id, case_name, client_name, court) VALUES('case-1','测试案件','客户','某某法院')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, venue, court, lifecycle_status)
             VALUES ('h1','case-1','第一次开庭','第一次开庭','2026-10-26 09:00','第五法庭','某某法院','scheduled')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_deadlines (id, case_id, deadline_name, due_date, deadline_source, legal_basis, completed)
             VALUES ('d1','case-1','举证期限','2026-10-26','statutory','民诉法第 65 条',0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO calendar_events (id, title, event_date, start_time, end_time, all_day, location, case_id, created_at, updated_at)
             VALUES ('e1','独立日程','2026-10-26','14:00','15:00',0,'会议室','case-1',datetime('now','localtime'),datetime('now','localtime'))",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks (id, case_id, task_name, created_date, due_date, due_time, completed)
             VALUES ('t1','case-1','任务到期',datetime('now','localtime'),'2026-10-26','16:00',0)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn merges_four_sources_and_filters() {
        let conn = conn();
        seed(&conn);
        let all = schedule_overview(&conn, "2026-10-01", "2026-10-31", None, None, None).unwrap();
        let types: Vec<&str> = all.iter().map(|item| item.entity_type.as_str()).collect();
        assert_eq!(types, vec!["hearing", "event", "task", "deadline"], "四类应合并并按时间排序（带时刻的在前，全天期限在后）");

        let by_case = schedule_overview(&conn, "2026-10-01", "2026-10-31", Some(&["case-1".to_string()]), None, None).unwrap();
        assert_eq!(by_case.len(), 4, "按案件筛选应保留本案件四类");

        let by_court = schedule_overview(&conn, "2026-10-01", "2026-10-31", None, Some(&["某某法院".to_string()]), None).unwrap();
        assert_eq!(by_court.len(), 4, "按法庭筛选应保留关联法庭的事实");

        let by_stage = schedule_overview(&conn, "2026-10-01", "2026-10-31", None, None, Some(&["deadline".to_string()])).unwrap();
        assert_eq!(by_stage.len(), 1, "按阶段筛选只保留期限");
        assert_eq!(by_stage[0].title, "举证期限");
    }

    #[test]
    fn task_with_same_day_event_is_deduped() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO calendar_events (id, title, event_date, start_time, end_time, all_day, task_id, created_at, updated_at)
             VALUES ('e2','任务时间块','2026-10-26','16:00','17:00',0,'t1',datetime('now','localtime'),datetime('now','localtime'))",
            [],
        )
        .unwrap();
        let items = schedule_overview(&conn, "2026-10-01", "2026-10-31", None, None, None).unwrap();
        assert!(!items.iter().any(|item| item.entity_type == "task"), "同日任务时间块应替换任务截止，避免重复");
        assert!(items.iter().any(|item| item.entity_type == "event"), "独立日程仍应保留");
    }
}
