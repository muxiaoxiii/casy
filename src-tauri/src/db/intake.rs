use anyhow::{bail, Result};
use rusqlite::{params, Connection};
use serde_json::Value;

/// 有 CHECK 约束的枚举列的合法值集合，与 schema.rs 里的定义逐字对应
/// （`CREATE TABLE cases` 在 schema.rs 的 v25 重建段 + 各 ALTER 迁移里）。
///
/// `validate_case` / `validate_patch` 原来只校验案件名称、第三人和金额，
/// 枚举列一个都不看。于是任何越界值（AI 提案 / MCP / 直调 / 未来新入口）
/// 会一路走到 SQLite，用户看到的是 `CHECK constraint failed: civil_status`
/// 这种英文 DB 原文——不是一句人能看懂的话。
///
/// 尤其 `Case` 派生 `Default` + `#[serde(default)]`，而 `CreateCasePayload`
/// （src/types/ipc.ts）并不要求这些列：缺 `case_route` 时反序列化成 `""`，
/// 插入即 `CHECK constraint failed: case_route`。所以这里对空串按"未提供"
/// 放行，由 insert 路径落默认值。
const ENUM_COLUMNS: &[(&str, &[&str])] = &[
    ("track", &["patent_invalidation", "admin_litigation", "civil_tort", "other"]),
    (
        "caseRoute",
        &[
            "民事诉讼",
            "专利无效",
            "行政诉讼",
            "民事诉讼+专利无效",
            "民事诉讼+行政诉讼",
            "专利无效+行政诉讼",
            "三轨并行",
            "其他",
        ],
    ),
    ("caseLevel", &["一审", "二审", "再审", "结案"]),
    ("procedureType", &["普通", "简易"]),
    ("verdictType", &["判决", "裁定"]),
    (
        "civilStatus",
        &[
            "intake",
            "filed",
            "pre_hearing",
            "in_trial",
            "settled",
            "awaiting_verdict",
            "verdict_issued",
            "appeal_period",
            "second_instance",
            "second_verdict",
            "retrial",
            "enforcement",
            "suspended",
            "closed",
        ],
    ),
    (
        "invalidationStatus",
        &["preparing", "filed", "pre_oral", "oral_done", "awaiting_decision", "decision_issued"],
    ),
    (
        "adminStatus",
        &["filed", "pre_hearing", "in_trial", "awaiting_verdict", "verdict_issued", "second_instance", "closed"],
    ),
    ("caseType", &["computational", "exploratory", "growth"]),
];

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("").trim()
}

fn required<'a>(value: &'a Value, key: &str, label: &str) -> Result<&'a str> {
    let result = text(value, key);
    if result.is_empty() {
        bail!("{label}不能为空");
    }
    Ok(result)
}

pub fn validate_case(data: &Value) -> Result<()> {
    required(data, "caseName", "案件名称")?;
    validate_patch(data)
}

pub fn validate_patch(data: &Value) -> Result<()> {
    if data.get("caseName").is_some() {
        required(data, "caseName", "案件名称")?;
    }
    let parties = match &data["thirdParties"] {
        Value::Null => vec![],
        Value::String(raw) if raw.trim().is_empty() => vec![],
        Value::String(raw) => serde_json::from_str::<Vec<Value>>(raw)?,
        Value::Array(parties) => parties.clone(),
        _ => bail!("第三人必须是列表"),
    };
    for party in &parties {
        required(party, "name", "第三人名称")?;
    }
    for key in ["caseAmount", "legalFees"] {
        let amount = match &data[key] {
            Value::Null => continue,
            Value::String(raw) if raw.trim().is_empty() => continue,
            Value::String(raw) => raw
                .trim()
                .parse::<f64>()
                .map_err(|_| anyhow::anyhow!("金额格式不正确"))?,
            Value::Number(raw) => raw
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("金额格式不正确"))?,
            _ => bail!("金额格式不正确"),
        };
        if !amount.is_finite() || amount < 0.0 {
            bail!("金额不能为负数");
        }
    }
    validate_enum_columns(data)?;
    Ok(())
}

/// 按列校验枚举取值。空串按"未提供"放行——insert 路径会落默认值，
/// update 路径的空串则由调用方决定语义（清空/忽略）。
fn validate_enum_columns(data: &Value) -> Result<()> {
    for (key, allowed) in ENUM_COLUMNS {
        let Some(value) = data.get(*key) else { continue };
        if value.is_null() {
            continue;
        }
        // 数字/布尔等非字符串值一律拒绝：这些列都是 TEXT
        let Some(raw) = value.as_str() else {
            bail!("{} 的取值类型不正确", key);
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !allowed.contains(&trimmed) {
            bail!(
                "{} 的取值「{}」不合法，合法值：{}",
                key,
                trimmed,
                allowed.join(" / ")
            );
        }
    }
    Ok(())
}

/// Called within the same transaction as the case, so a rejected child rolls back everything.
pub fn insert_children(conn: &Connection, case_id: &str, data: &Value) -> Result<()> {
    for (key, label) in [
        ("relatedCases", "关联案件"),
        ("hearings", "庭审"),
        ("logs", "日志"),
        ("tasks", "任务"),
        ("officials", "联系人"),
    ] {
        if let Some(value) = data.get(key) {
            if !value.is_array() {
                bail!("{label}必须是列表");
            }
        }
    }
    for item in data["relatedCases"].as_array().into_iter().flatten() {
        let target = required(item, "caseId", "关联案件")?;
        if target == case_id {
            bail!("不能关联案件自身");
        }
        let kind = required(item, "relationType", "关联类型")?;
        conn.execute("INSERT INTO case_relations (id,source_case_id,target_case_id,relation_type,label) VALUES (?1,?2,?3,?4,?5)",
            params![super::new_id(),case_id,target,kind,text(item,"label")])?;
    }
    for item in data["hearings"].as_array().into_iter().flatten() {
        let name = required(item, "hearingName", "庭审名称")?;
        let date = required(item, "hearingDate", "庭审时间")?;
        conn.execute("INSERT INTO hearings (id,case_id,hearing_record,hearing_name,hearing_date,venue,attendees,judges,court,case_level,contact_info,actual_status) VALUES (?1,?2,?3,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![super::new_id(),case_id,name,date,text(item,"venue"),text(item,"attendees"),text(item,"judges"),text(item,"court"),text(item,"caseLevel"),text(item,"contactInfo"),item["actualStatus"].as_str().filter(|s| !s.is_empty())])?;
    }
    for item in data["logs"].as_array().into_iter().flatten() {
        let summary = required(item, "eventSummary", "日志概述")?;
        let date = required(item, "eventDate", "发生时间")?;
        let kind = required(item, "eventType", "事件类型")?;
        conn.execute("INSERT INTO case_logs (id,case_id,event_summary,event_name,event_date,event_type,content) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![super::new_id(),case_id,summary,text(item,"eventName"),date,kind,text(item,"content")])?;
    }
    for item in data["tasks"].as_array().into_iter().flatten() {
        let name = required(item, "taskName", "任务名称")?;
        let date = text(item, "deadline");
        let deadline = (!date.is_empty()).then_some(date);
        conn.execute("INSERT INTO tasks (id,case_id,task_name,description,created_date,deadline,due_date,priority,completed,assignee,finish_note) VALUES (?1,?2,?3,?4,?5,?6,?6,?7,?8,?9,?10)",
            params![super::new_id(),case_id,name,text(item,"description"),super::now_local(),deadline,
                item["priority"].as_str().unwrap_or("normal"),item["completed"].as_bool().unwrap_or(false) as i32,text(item,"assignee"),text(item,"finishNote")])?;
    }
    for item in data["officials"].as_array().into_iter().flatten() {
        let name = required(item, "name", "联系人姓名")?;
        let id = super::new_id();
        conn.execute("INSERT INTO officials (id,name,role,court,contact_detail,contact_text,contact_record) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![id,name,required(item,"role","身份")?,text(item,"court"),text(item,"contactDetail"),text(item,"contactText"),text(item,"contactRecord")])?;
        conn.execute(
            "INSERT INTO case_officials (case_id,official_id) VALUES (?1,?2)",
            params![case_id, id],
        )?;
        conn.execute(
            "INSERT INTO persons (id,kind,name,org,phone,notes) VALUES (?1,'judge',?2,?3,?4,?5)",
            params![
                id,
                name,
                text(item, "court"),
                text(item, "contactDetail"),
                text(item, "contactRecord")
            ],
        )?;
        conn.execute(
            "INSERT INTO case_persons (id,case_id,person_id,role) VALUES (?1,?2,?3,?4)",
            params![super::new_id(), case_id, id, text(item, "role")],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod enum_validation_tests {
    use super::*;

    /// 越界枚举值必须在 Rust 层就被挡住。
    ///
    /// 原来 validate_patch 一个枚举列都不看，越界值一路走到 SQLite，
    /// 用户看到的是 `CHECK constraint failed: civil_status` 这种英文 DB 原文。
    /// 尤其 `Case` 派生 Default + #[serde(default)]，AI/MCP 载荷缺列时
    /// 反序列化成 ""，插入即 CHECK 失败——错误信息完全不指向真实原因。
    #[test]
    fn out_of_range_enum_values_are_rejected_with_a_readable_message() {
        for (key, bad) in [
            ("track", "patent"),
            ("caseRoute", "刑事诉讼"),
            ("caseLevel", "高级"),
            ("procedureType", "first"),
            ("civilStatus", "open"),
            ("invalidationStatus", "filing"),
            ("adminStatus", "pending"),
            ("caseType", "routine"),
        ] {
            let err = validate_patch(&serde_json::json!({ key: bad }))
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("不合法") && err.contains(bad),
                "{key}={bad} 应该被明确拒绝，实际错误：{err}"
            );
        }
    }

    #[test]
    fn legal_enum_values_pass() {
        let data = serde_json::json!({
            "track": "civil_tort",
            "caseRoute": "民事诉讼+专利无效",
            "caseLevel": "二审",
            "procedureType": "简易",
            "verdictType": "判决",
            "civilStatus": "in_trial",
            "invalidationStatus": "oral_done",
            "adminStatus": "second_instance",
            "caseType": "growth",
        });
        validate_patch(&data).unwrap();
    }

    /// 空串和 null 都按"这一列没提供"放行：insert 路径会落默认值，
    /// 否则 `Case` 的 serde(default) 会把缺失列变成 ""，反而过不了 CHECK。
    #[test]
    fn empty_string_and_null_are_treated_as_absent() {
        validate_patch(&serde_json::json!({ "caseRoute": "", "civilStatus": "" })).unwrap();
        validate_patch(&serde_json::json!({ "caseRoute": null, "civilStatus": null })).unwrap();
    }

    /// 非字符串值（数字/布尔/数组）一律拒绝，这些列都是 TEXT。
    #[test]
    fn non_string_enum_values_are_rejected() {
        for value in [serde_json::json!(3), serde_json::json!(true), serde_json::json!(["民事诉讼"])] {
            let err = validate_patch(&serde_json::json!({ "caseRoute": value }))
                .unwrap_err()
                .to_string();
            assert!(err.contains("取值类型不正确"), "实际错误：{err}");
        }
    }

    /// 完全没带这些键的载荷（最常见的局部 PATCH）必须照旧通过。
    #[test]
    fn a_patch_without_any_enum_column_still_passes() {
        validate_patch(&serde_json::json!({ "notes": "改了个备注" })).unwrap();
        validate_patch(&serde_json::json!({})).unwrap();
    }
}
