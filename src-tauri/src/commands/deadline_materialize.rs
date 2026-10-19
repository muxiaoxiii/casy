//! 期限引擎结果转正：把 `DeadlineEngine::evaluate_case` 算出的预估期限
//! 一键落为正式 `case_deadlines` 行。
//!
//! 关键约束：引擎本身会把已有 `case_deadlines` 行重新算进结果，所以转正必须
//! 去重——同案件、同名称、同截止日的既有期限（无论手动还是引擎落的）都不
//! 应重复插入，否则"预估审限"和"手动期限"会在同一视图里重复出现。

use super::run_blocking;
use crate::db;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MaterializeDeadlineInput {
    pub case_id: String,
    #[serde(default)]
    pub rule_id: Option<String>,
    pub rule_name: String,
    pub due_date: String,
    #[serde(default)]
    pub legal_basis: Option<String>,
    pub deadline_source: String,
}

#[derive(Debug, Serialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MaterializeDeadlineResult {
    pub id: String,
    pub already_existed: bool,
    pub deadline_source: String,
    pub case_id: String,
    pub due_date: String,
}

/// 把一条引擎期限落为正式期限。返回既有行时 `already_existed = true`。
pub fn materialize_engine_deadline(
    conn: &Connection,
    input: &MaterializeDeadlineInput,
) -> anyhow::Result<MaterializeDeadlineResult> {
    let case_id = input.case_id.trim();
    let rule_name = input.rule_name.trim();
    let due_date = input.due_date.trim();
    anyhow::ensure!(!case_id.is_empty(), "缺少案件 ID");
    anyhow::ensure!(!rule_name.is_empty(), "缺少期限名称");
    anyhow::ensure!(
        due_date.len() == 10 && chrono::NaiveDate::parse_from_str(due_date, "%Y-%m-%d").is_ok(),
        "期限截止日格式应为 YYYY-MM-DD"
    );

    let case_exists: Option<String> = conn
        .query_row("SELECT id FROM cases WHERE id = ?1", rusqlite::params![case_id], |row| row.get(0))
        .optional()?;
    anyhow::ensure!(case_exists.is_some(), "案件不存在");

    // 去重：同案件 + 同期限名称 + 同截止日视为同一条期限（含已完成行）。
    let existing: Option<(String, String)> = conn
        .query_row(
            "SELECT id, deadline_source FROM case_deadlines
             WHERE case_id = ?1 AND deadline_name = ?2 AND due_date = ?3 LIMIT 1",
            rusqlite::params![case_id, rule_name, due_date],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((id, deadline_source)) = existing {
        return Ok(MaterializeDeadlineResult {
            id,
            already_existed: true,
            deadline_source,
            case_id: case_id.to_string(),
            due_date: due_date.to_string(),
        });
    }

    // `case_deadlines.deadline_source` 只允许 statutory/court/manual；引擎的
    // recommended/internal/opponent/unconfirmed 等来源统一落 statutory，但在
    // notes 里保留原始来源，避免"转正即丢上下文"。
    let stored_source = match input.deadline_source.trim() {
        "manual" => "manual",
        "court" => "court",
        _ => "statutory",
    };

    // `rule_id` 外键指向 deadline_rules；引擎结果里的 rule_id 可能是程序面板
    // 条目 id，不一定是规则行。只有确实存在于 deadline_rules 才落 rule_id。
    let engine_rule_id = input.rule_id.as_deref().map(str::trim).filter(|id| !id.is_empty());
    let rule_id = match engine_rule_id {
        Some(id) => {
            let exists: Option<i64> = conn
                .query_row("SELECT 1 FROM deadline_rules WHERE id = ?1", rusqlite::params![id], |row| row.get(0))
                .optional()?;
            if exists.is_some() { Some(id.to_string()) } else { None }
        }
        None => None,
    };

    let legal_basis = input
        .legal_basis
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("期限引擎计算");
    let mut notes = format!("来源：期限引擎（{}）", input.deadline_source.trim());
    if engine_rule_id.is_some() && rule_id.is_none() {
        notes.push_str(&format!("；引擎规则 {}", engine_rule_id.unwrap_or_default()));
    }

    let id = db::new_id();
    let now = db::now_local();
    conn.execute(
        "INSERT INTO case_deadlines
           (id, case_id, rule_id, deadline_name, trigger_date, due_date, days_left,
            deadline_source, legal_basis, court_order_ref, notes, completed, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, NULL, ?5, NULL, ?6, ?7, NULL, ?8, 0, ?9, ?9)",
        rusqlite::params![
            id,
            case_id,
            rule_id,
            rule_name,
            due_date,
            stored_source,
            legal_basis,
            notes,
            now,
        ],
    )?;

    Ok(MaterializeDeadlineResult {
        id,
        already_existed: false,
        deadline_source: stored_source.to_string(),
        case_id: case_id.to_string(),
        due_date: due_date.to_string(),
    })
}

/// 期限引擎结果一键转正为正式 `case_deadlines`。
#[tauri::command]
pub async fn materialize_deadline_result(data: MaterializeDeadlineInput) -> Result<MaterializeDeadlineResult, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        materialize_engine_deadline(&conn, &data)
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
            "INSERT INTO cases(id, case_name, client_name) VALUES('case-1','测试案件','客户')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO deadline_rules (id, track, rule_name, legal_basis, trigger_field, offset_value, offset_unit)
             VALUES ('rule-1','civil','举证期限','民诉法第 65 条','service_date',15,'day')",
            [],
        )
        .unwrap();
    }

    fn input() -> MaterializeDeadlineInput {
        MaterializeDeadlineInput {
            case_id: "case-1".into(),
            rule_id: Some("rule-1".into()),
            rule_name: "举证期限".into(),
            due_date: "2026-11-05".into(),
            legal_basis: Some("民诉法第 65 条".into()),
            deadline_source: "statutory".into(),
        }
    }

    #[test]
    fn materializes_engine_deadline_and_dedupes() {
        let conn = conn();
        seed(&conn);
        let first = materialize_engine_deadline(&conn, &input()).unwrap();
        assert!(!first.already_existed, "首次转正应写入");
        assert_eq!(first.deadline_source, "statutory");

        let (rule_id, source, legal_basis): (Option<String>, String, String) = conn
            .query_row(
                "SELECT rule_id, deadline_source, legal_basis FROM case_deadlines WHERE id = ?1",
                rusqlite::params![first.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(rule_id.as_deref(), Some("rule-1"), "规则 id 应保留");
        assert_eq!(source, "statutory");
        assert_eq!(legal_basis, "民诉法第 65 条");

        let second = materialize_engine_deadline(&conn, &input()).unwrap();
        assert!(second.already_existed, "同期限二次转正不应重复写入");
        assert_eq!(second.id, first.id);
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM case_deadlines WHERE case_id='case-1' AND deadline_name='举证期限' AND due_date='2026-11-05'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "去重后只应有一行");
    }

    #[test]
    fn maps_unsupported_source_and_unknown_rule() {
        let conn = conn();
        seed(&conn);
        let mut data = input();
        data.rule_id = Some("procedure-item-1".into());
        data.deadline_source = "recommended".into();
        data.legal_basis = None;
        let result = materialize_engine_deadline(&conn, &data).unwrap();
        assert_eq!(result.deadline_source, "statutory", "非允许来源统一落 statutory");

        let (rule_id, legal_basis, notes): (Option<String>, String, String) = conn
            .query_row(
                "SELECT rule_id, legal_basis, notes FROM case_deadlines WHERE id = ?1",
                rusqlite::params![result.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(rule_id, None, "非 deadline_rules 的 rule_id 不应落外键");
        assert_eq!(legal_basis, "期限引擎计算");
        assert!(notes.contains("procedure-item-1"), "原始引擎规则 id 应留在 notes");
    }

    #[test]
    fn existing_manual_deadline_is_not_duplicated() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO case_deadlines (id, case_id, deadline_name, due_date, deadline_source, legal_basis, completed)
             VALUES ('manual-1','case-1','举证期限','2026-11-05','manual','手动录入',0)",
            [],
        )
        .unwrap();
        let result = materialize_engine_deadline(&conn, &input()).unwrap();
        assert!(result.already_existed, "手动期限应阻止引擎重复转正");
        assert_eq!(result.deadline_source, "manual");
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM case_deadlines WHERE case_id='case-1' AND deadline_name='举证期限' AND due_date='2026-11-05'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
}
