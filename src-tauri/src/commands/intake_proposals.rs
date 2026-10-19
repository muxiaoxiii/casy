//! 待确认建议与冲突确认（UPDATE_PLAN 0.2.0 Phase 1 第三步）
//!
//! 文书抽取出的开庭/期限事实**不直接建日程**，而是生成待确认建议；命中冲突时
//! 必须由用户裁决。铁律：低于置信度阈值只进待确认，绝不自动建日程——日程建错
//! 的代价高于漏建。
//!
//! C1 冲突（同案已有开庭且日期不同）是用户点名的核心交互：
//! 「先后下载了两个传票，指向同一个案件，但开庭不同——是真的两个开庭，还是改期了？」
//! 三种裁决：两个开庭都建 / 改期（旧排期标记 rescheduled 并留痕）/ 都不是开庭。

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use specta::Type;

/// 低于该置信度的建议只进待确认，不参与任何自动路径。
pub const AUTO_CONFIRM_THRESHOLD: f64 = 0.95;

/// C5：开庭事实的抽取置信度低于该值时判定"文书类型存疑"。
/// parse 规则库对传票/口审通知书给 0.90、判决 0.88、其余 0.80–0.85、
/// 未命中任何规则仅 0.30——0.85 一刀切掉最弱的匹配与完全没命中的情况。
pub const DOUBTFUL_TYPE_THRESHOLD: f64 = 0.85;

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IntakeProposal {
    pub id: String,
    pub ref_type: String,
    pub ref_id: String,
    /// create_hearing / create_deadline / link_case
    pub kind: String,
    pub payload: serde_json::Value,
    /// 支撑该建议的事实（含页码出处），前端必须展示
    pub evidence: Vec<serde_json::Value>,
    pub confidence: f64,
    /// 命中冲突时为 Some；前端据此渲染三选一
    pub conflict: Option<ConflictCase>,
    /// pending / confirmed / rejected / superseded / expired
    pub status: String,
    pub resolution: Option<serde_json::Value>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

/// 冲突用例。`kind` 决定前端渲染哪些选项。
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConflictCase {
    /// same_case_hearing_date / same_day_collision / duplicate_document /
    /// uncertain_case / doubtful_doc_type
    pub kind: String,
    /// 既有实体摘要（前端展示"已存在的排期"）
    pub existing: Vec<serde_json::Value>,
    /// 建议的新值
    pub proposed: serde_json::Value,
    /// 用户可选的裁决（前端按此渲染按钮）
    pub options: Vec<ConflictOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConflictOption {
    pub value: String,
    pub label: String,
    /// true 表示该选项会写库（其余为"不改动"类）
    pub writes: bool,
}

/// C1 的三个选项（同案开庭日期不一致）。
pub fn c1_options() -> Vec<ConflictOption> {
    vec![
        ConflictOption { value: "two_hearings".into(), label: "两个开庭都建立".into(), writes: true },
        ConflictOption { value: "reschedule".into(), label: "改期：旧排期标记改期并留痕".into(), writes: true },
        ConflictOption { value: "not_hearing".into(), label: "都不是开庭（文书类型误判）".into(), writes: false },
    ]
}

/// C1：同案已有开庭且日期与建议不同。
/// C3 重复材料：同一案件下已存在相同 sha256 的卷宗文件。
///
/// 只对 case_file 生效（inbox_item 没有落盘的 sha256）。sha256 在 OCR 完成后才
/// 写入 case_files，所以抓不到时静默跳过——不阻塞建议生成。
fn detect_c3_duplicate(
    conn: &rusqlite::Connection,
    ref_type: &str,
    ref_id: &str,
    case_id: Option<&str>,
) -> anyhow::Result<Option<ConflictCase>> {
    if ref_type != "case_file" {
        return Ok(None);
    }
    let Some(case_id) = case_id else {
        return Ok(None);
    };
    let sha256: Option<String> = conn
        .query_row(
            "SELECT source_sha256 FROM case_files WHERE id=?1 AND deleted_at IS NULL",
            [ref_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten()
        .filter(|value| !value.is_empty());
    let Some(sha256) = sha256 else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT id, file_name, created_at FROM case_files
         WHERE case_id=?1 AND source_sha256=?2 AND id<>?3 AND deleted_at IS NULL
         ORDER BY created_at ASC LIMIT 20",
    )?;
    let existing: Vec<serde_json::Value> = stmt
        .query_map(rusqlite::params![case_id, sha256, ref_id], |row| {
            Ok(serde_json::json!({
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "createdAt": row.get::<_, Option<String>>(2)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if existing.is_empty() {
        return Ok(None);
    }
    Ok(Some(ConflictCase {
        kind: "duplicate_document".into(),
        existing,
        proposed: serde_json::json!({ "sha256": sha256 }),
        options: vec![
            ConflictOption {
                value: "confirm".into(),
                label: "仍要建立（同一份文书另行处理）".into(),
                writes: true,
            },
            ConflictOption {
                value: "skip".into(),
                label: "跳过：关联到已有文件".into(),
                writes: false,
            },
        ],
    }))
}

fn detect_c1(
    conn: &rusqlite::Connection,
    case_id: &str,
    proposed_date: &str,
) -> anyhow::Result<Option<ConflictCase>> {
    // 只看未取消、未开过的排期（已取消/已开的不构成冲突）
    let mut stmt = conn.prepare(
        "SELECT id, hearing_name, hearing_date, venue, court FROM hearings
         WHERE case_id = ?1 AND lifecycle_status = 'scheduled'
         ORDER BY hearing_date ASC LIMIT 20",
    )?;
    let existing: Vec<serde_json::Value> = stmt
        .query_map(rusqlite::params![case_id], |row| {
            Ok(serde_json::json!({
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, Option<String>>(1)?,
                "date": row.get::<_, String>(2)?,
                "venue": row.get::<_, Option<String>>(3)?,
                "court": row.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // 同日（按日期前缀）同学期不算冲突：同一次开庭的不同来源（可能是同一排期
    // 的二次送达/重复抽取）不应触发"改期"三选项。同日不同时刻的多开庭归 C2。
    let proposed_day = proposed_date.get(..10).unwrap_or(proposed_date);
    let conflicts = existing
        .iter()
        .any(|item| item["date"].as_str().unwrap_or("").starts_with(proposed_day));
    if conflicts {
        return Ok(None);
    }
    if existing.is_empty() {
        return Ok(None);
    }
    Ok(Some(ConflictCase {
        kind: "same_case_hearing_date".into(),
        existing,
        proposed: serde_json::json!({ "date": proposed_date }),
        options: c1_options(),
    }))
}

/// C2：同日多实体（开庭/期限截止/任务到期落在同一天）。
///
/// 与 C1 的分工：C1 管"同案开庭日期不同"（是不是改期），C2 管"同一天堆了多个
/// 硬时间点"（排期风险，不主张谁改期）。已取消/已开过的开庭、已完成的任务与
/// 期限都不计入。完全同时刻的同一条开庭只是同一次开庭的不同来源，不重复报警；
/// 同日不同时刻的多开庭属于 C2。
fn detect_c2_same_day(
    conn: &rusqlite::Connection,
    case_id: &str,
    proposed_date: &str,
    proposed_kind: &str,
) -> anyhow::Result<Option<ConflictCase>> {
    let day = proposed_date.get(..10).unwrap_or(proposed_date);
    let mut items: Vec<serde_json::Value> = Vec::new();

    // 开庭（未取消、未开过）。同日多开庭属于 C2；但"完全同时刻"的同一条开庭
    // 只是同一次开庭的不同来源（二次送达/重复抽取），不重复报警。
    let mut hearings = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, hearing_name, hearing_date, venue, court FROM hearings
             WHERE case_id = ?1 AND lifecycle_status = 'scheduled'
               AND substr(hearing_date,1,10) = ?2
             ORDER BY hearing_date ASC LIMIT 20",
        )?;
        for row in stmt.query_map(rusqlite::params![case_id, day], |row| {
            Ok(serde_json::json!({
                "entityType": "hearing",
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, Option<String>>(1)?.unwrap_or_else(|| "开庭".into()),
                "date": row.get::<_, String>(2)?,
                "venue": row.get::<_, Option<String>>(3)?,
                "court": row.get::<_, Option<String>>(4)?,
            }))
        })? {
            let item = row?;
            if proposed_kind == "hearing" && item["date"].as_str() == Some(proposed_date) {
                continue;
            }
            hearings.push(item);
        }
    }
    items.extend(hearings);

    // 法定期限（未完成）
    let mut stmt = conn.prepare(
        "SELECT id, deadline_name, due_date, legal_basis FROM case_deadlines
         WHERE case_id = ?1 AND completed = 0 AND substr(due_date,1,10) = ?2
         ORDER BY due_date ASC LIMIT 20",
    )?;
    for row in stmt.query_map(rusqlite::params![case_id, day], |row| {
        Ok(serde_json::json!({
            "entityType": "deadline",
            "id": row.get::<_, String>(0)?,
            "name": row.get::<_, String>(1)?,
            "date": row.get::<_, String>(2)?,
            "legalBasis": row.get::<_, Option<String>>(3)?,
        }))
    })? {
        items.push(row?);
    }

    // 任务到期（未完成、未删除）
    let mut stmt = conn.prepare(
        "SELECT id, task_name, COALESCE(NULLIF(due_date,''),deadline) FROM tasks
         WHERE case_id = ?1 AND completed = 0 AND deleted_at IS NULL
           AND substr(COALESCE(NULLIF(due_date,''),deadline),1,10) = ?2
         ORDER BY COALESCE(NULLIF(due_date,''),deadline) ASC LIMIT 20",
    )?;
    for row in stmt.query_map(rusqlite::params![case_id, day], |row| {
        Ok(serde_json::json!({
            "entityType": "task",
            "id": row.get::<_, String>(0)?,
            "name": row.get::<_, String>(1)?,
            "date": row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        }))
    })? {
        items.push(row?);
    }

    if items.is_empty() {
        return Ok(None);
    }
    let proposed = serde_json::json!({ "date": day, "kind": proposed_kind });
    let reject_value = if proposed_kind == "hearing" { "not_hearing" } else { "not_deadline" };
    Ok(Some(ConflictCase {
        kind: "same_day_collision".into(),
        existing: items,
        proposed,
        options: vec![
            ConflictOption { value: "confirm".into(), label: "仍要建立（同一天多个时间点）".into(), writes: true },
            ConflictOption { value: reject_value.into(), label: "不建立（重新核对日期）".into(), writes: false },
        ],
    }))
}

/// 取建议关联的案件。case_file 走 case_files.case_id；inbox_item 走 linked_case_id。
fn resolve_case_id(conn: &rusqlite::Connection, ref_type: &str, ref_id: &str) -> anyhow::Result<Option<String>> {
    let sql = match ref_type {
        "case_file" => "SELECT case_id FROM case_files WHERE id=?1 AND deleted_at IS NULL",
        "inbox_item" => "SELECT linked_case_id FROM inbox_items WHERE id=?1",
        _ => anyhow::bail!("不支持的引用类型: {ref_type}"),
    };
    Ok(conn.query_row(sql, [ref_id], |row| row.get::<_, Option<String>>(0)).optional()?.flatten())
}

/// 从已抽取的事实生成建议（幂等：同一 ref 重复生成会先作废旧 pending 建议）。
///
/// 只有开庭事实会生成 create_hearing 建议；期限事实留待 Phase 3 统一入口。
pub fn generate_proposals(
    conn: &rusqlite::Connection,
    ref_type: &str,
    ref_id: &str,
) -> anyhow::Result<Vec<IntakeProposal>> {
    let facts = super::document_facts::read_facts_row(conn, ref_type, ref_id)
        .map_err(|_| anyhow::anyhow!("尚未抽取事实，请先 extract_document_facts"))?;
    // Phase 3 ②：开庭与期限事实都生成建议。只有能算出日子（due_date 非空）的期限
    // 才生成——"判决送达之日起十五日"这类相对期间没有基准日，建不出日程。
    let deadlines: Vec<&super::document_facts::DeadlineFact> = facts
        .deadlines
        .iter()
        .filter(|deadline| {
            deadline
                .due_date
                .as_deref()
                .is_some_and(|date| !date.trim().is_empty())
        })
        .collect();
    if facts.hearings.is_empty() && deadlines.is_empty() {
        return Ok(Vec::new());
    }
    let case_id = resolve_case_id(conn, ref_type, ref_id)?;

    // 旧 pending 建议作废（重跑覆盖），避免同一文书反复生成
    conn.execute(
        "UPDATE intake_proposals SET status='superseded', resolved_at=datetime('now','localtime')
         WHERE ref_type=?1 AND ref_id=?2 AND status='pending'",
        rusqlite::params![ref_type, ref_id],
    )?;

    let mut out = Vec::new();
    for hearing in &facts.hearings {
        // C5 文书类型存疑：开庭事实来自低置信度抽取（parse 规则库对非传票/非口审
        // 通知书只给 0.80 或更低，未命中任何规则时仅 0.30）时，先让用户确认这真的是
        // 开庭，再决定建不建日程。铁律：存疑只进待确认，绝不自动建。
        let conflict = if hearing.confidence < DOUBTFUL_TYPE_THRESHOLD {
            Some(ConflictCase {
                kind: "doubtful_doc_type".into(),
                existing: Vec::new(),
                proposed: serde_json::json!({
                    "docType": facts.doc_type,
                    "date": hearing.date,
                }),
                options: vec![
                    ConflictOption { value: "confirm".into(), label: "确实是开庭，建立排期".into(), writes: true },
                    ConflictOption { value: "not_hearing".into(), label: "不是开庭（日期看错了）".into(), writes: false },
                ],
            })
        } else if let Some(duplicate) = detect_c3_duplicate(conn, ref_type, ref_id, case_id.as_deref())? {
            // C3 重复材料：同一案件下已存在相同 sha256 的卷宗文件（同一份文书被
            // 重复送达/重复归档）。优先级低于 C5（类型没定谈不上判重）、高于 C1
            // （重复材料不会产生"两个开庭"的问题）。
            Some(duplicate)
        } else {
            match &case_id {
                Some(case_id) => {
                    // C1 优先：同案开庭日期不同（是不是改期）比同日堆叠更关键。
                    // C1 未命中（含"同日同学期"）时才看 C2 同日多实体。
                    match detect_c1(conn, case_id, &hearing.date)? {
                        Some(conflict) => Some(conflict),
                        None => detect_c2_same_day(conn, case_id, &hearing.date, "hearing")?,
                    }
                }
                // 没有案件 → C4 归属未定：建议照常生成，但 payload 不带 case_id，
                // 确认时由用户选择归入哪个案件
                None => Some(ConflictCase {
                    kind: "uncertain_case".into(),
                    existing: Vec::new(),
                    proposed: serde_json::json!({ "date": hearing.date }),
                    options: vec![ConflictOption {
                        value: "assign_case".into(),
                        label: "选择归卷案件".into(),
                        writes: true,
                    }],
                }),
            }
        };
        let id = crate::db::new_id();
        let payload = serde_json::json!({
            "caseId": case_id,
            "hearingName": "开庭",
            "hearingDate": hearing.date,
            "venue": hearing.venue,
            "court": facts.court,
        });
        let evidence = vec![serde_json::json!({
            "docType": facts.doc_type,
            "caseNo": facts.case_no,
            "court": facts.court,
            "date": hearing.date,
            "page": hearing.page,
            "confidence": hearing.confidence,
        })];
        let conflict_json = conflict
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        conn.execute(
            "INSERT INTO intake_proposals
               (id, ref_type, ref_id, kind, payload_json, evidence_json, confidence, conflict_json, status, created_at)
             VALUES (?1, ?2, ?3, 'create_hearing', ?4, ?5, ?6, ?7, 'pending', datetime('now','localtime'))",
            rusqlite::params![
                id,
                ref_type,
                ref_id,
                serde_json::to_string(&payload)?,
                serde_json::to_string(&evidence)?,
                hearing.confidence,
                conflict_json,
            ],
        )?;
        out.push(IntakeProposal {
            id,
            ref_type: ref_type.to_string(),
            ref_id: ref_id.to_string(),
            kind: "create_hearing".into(),
            payload,
            evidence,
            confidence: hearing.confidence,
            conflict,
            status: "pending".into(),
            resolution: None,
            created_at: crate::db::now_local(),
            resolved_at: None,
        });
    }
    // Phase 3 ②：期限事实（举证期限/上诉期/答辩期）生成 create_deadline 建议。
    // 与开庭共用同一套冲突/留痕机制：无案件走 C4，有案件则直接生成
    // （同日撞期由 Phase 3 ③ 的 C2 统一处理）。
    for deadline in &deadlines {
        let due = deadline.due_date.clone().unwrap_or_default();
        let confidence = 0.85;
        let conflict = match &case_id {
            Some(case_id) => detect_c2_same_day(conn, case_id, &due, "deadline")?,
            None => Some(ConflictCase {
                kind: "uncertain_case".into(),
                existing: Vec::new(),
                proposed: serde_json::json!({ "date": due }),
                options: vec![ConflictOption {
                    value: "assign_case".into(),
                    label: "选择归卷案件".into(),
                    writes: true,
                }],
            }),
        };
        let id = crate::db::new_id();
        let payload = serde_json::json!({
            "caseId": case_id,
            "deadlineName": deadline.name,
            "dueDate": due,
            "triggerDate": serde_json::Value::Null,
            "legalBasis": deadline.legal_basis,
        });
        let evidence = vec![serde_json::json!({
            "docType": facts.doc_type,
            "caseNo": facts.case_no,
            "court": facts.court,
            "deadlineName": deadline.name,
            "date": due,
            "legalBasis": deadline.legal_basis,
            "page": deadline.page,
            "confidence": confidence,
        })];
        let conflict_json = conflict
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        conn.execute(
            "INSERT INTO intake_proposals
               (id, ref_type, ref_id, kind, payload_json, evidence_json, confidence, conflict_json, status, created_at)
             VALUES (?1, ?2, ?3, 'create_deadline', ?4, ?5, ?6, ?7, 'pending', datetime('now','localtime'))",
            rusqlite::params![
                id,
                ref_type,
                ref_id,
                serde_json::to_string(&payload)?,
                serde_json::to_string(&evidence)?,
                confidence,
                conflict_json,
            ],
        )?;
        out.push(IntakeProposal {
            id,
            ref_type: ref_type.to_string(),
            ref_id: ref_id.to_string(),
            kind: "create_deadline".into(),
            payload,
            evidence,
            confidence,
            conflict,
            status: "pending".into(),
            resolution: None,
            created_at: crate::db::now_local(),
            resolved_at: None,
        });
    }
    Ok(out)
}

fn row_to_proposal(row: &rusqlite::Row<'_>) -> rusqlite::Result<IntakeProposal> {
    let payload: String = row.get(3)?;
    let evidence: String = row.get(4)?;
    let conflict: Option<String> = row.get(6)?;
    let resolution: Option<String> = row.get(8)?;
    Ok(IntakeProposal {
        id: row.get(0)?,
        ref_type: row.get(1)?,
        ref_id: row.get(2)?,
        kind: row.get(9)?,
        payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
        evidence: serde_json::from_str(&evidence).unwrap_or_default(),
        confidence: row.get(5)?,
        conflict: conflict.and_then(|c| serde_json::from_str(&c).ok()),
        status: row.get(7)?,
        resolution: resolution.and_then(|r| serde_json::from_str(&r).ok()),
        created_at: row.get(10)?,
        resolved_at: row.get(11)?,
    })
}

const PROPOSAL_COLUMNS: &str = "id, ref_type, ref_id, payload_json, evidence_json, confidence, conflict_json, status, resolution_json, kind, created_at, resolved_at";

/// 列出建议（默认 pending，新的在前）。
pub fn list_proposals(conn: &rusqlite::Connection, status: Option<&str>) -> anyhow::Result<Vec<IntakeProposal>> {
    let sql = format!(
        "SELECT {PROPOSAL_COLUMNS} FROM intake_proposals WHERE (?1 IS NULL OR status = ?1) ORDER BY created_at DESC LIMIT 200"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params![status], row_to_proposal)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// 确认一条建议。
///
/// `resolution` 至少含 `option`（冲突选项值）；C1 选 `reschedule` 时还需
/// `supersedeHearingId`。确认后写 hearings + calendar_events +
/// schedule_change_log，全部带证据指针；`create_deadline` 则写 `case_deadlines`
/// （含 `court_order_ref` 指向依据文书）并留痕。
pub fn confirm_proposal(
    conn: &mut rusqlite::Connection,
    id: &str,
    resolution: &serde_json::Value,
) -> anyhow::Result<IntakeProposal> {
    let tx = conn.transaction()?;
    let proposal = tx
        .query_row(
            &format!("SELECT {PROPOSAL_COLUMNS} FROM intake_proposals WHERE id=?1"),
            [id],
            row_to_proposal,
        )
        .map_err(|_| anyhow::anyhow!("建议不存在"))?;
    anyhow::ensure!(proposal.status == "pending", "该建议已处理");

    let option = resolution
        .get("option")
        .and_then(|v| v.as_str())
        .unwrap_or("confirm")
        .to_string();

    let mut hearing_id: Option<String> = None;
    if proposal.kind == "create_deadline" {
        match option.as_str() {
            // C2 同日撞期选择"不建立"：只留痕，不写任何期限
            "not_deadline" | "not_hearing" => {}
            // 无冲突直接确认 / C4 指定归卷案件 / C2 仍要建立
            _ => {
                let case_id = resolution
                    .get("caseId")
                    .and_then(|v| v.as_str())
                    .or_else(|| proposal.payload["caseId"].as_str())
                    .ok_or_else(|| anyhow::anyhow!("请先选择归卷案件"))?
                    .to_string();
                let (deadline_id, created) = insert_deadline_from_proposal(&tx, &proposal, &case_id)?;
                if created {
                    write_change_log(&tx, "deadline", &deadline_id, "created", None,
                        Some(&proposal.payload.to_string()), None, &proposal)?;
                }
            }
        }
    } else if proposal.kind == "create_hearing" {
        match option.as_str() {
            // 都不是开庭：只留痕，不建任何日程
            "not_hearing" => {}
            "reschedule" => {
                let supersede = resolution
                    .get("supersedeHearingId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("改期需要指定要取代的排期"))?
                    .to_string();
                // 旧排期标记改期并留痕（不删除：改期是状态迁移）
                let old_date: String = tx.query_row(
                    "UPDATE hearings SET lifecycle_status='postponed', change_reason=?2 WHERE id=?1 RETURNING hearing_date",
                    rusqlite::params![supersede, resolution.get("reason").and_then(|v| v.as_str()).unwrap_or("传票改期")],
                    |r| r.get(0),
                )?;
                let new_id = insert_hearing_from_proposal(&tx, &proposal)?;
                write_change_log(&tx, "hearing", &new_id, "rescheduled",
                    Some(&serde_json::json!({ "date": old_date }).to_string()),
                    Some(&serde_json::json!({ "date": proposal.payload["hearingDate"] }).to_string()),
                    resolution.get("reason").and_then(|v| v.as_str()),
                    &proposal)?;
                hearing_id = Some(new_id);
            }
            // two_hearings / 无冲突直接确认 / assign_case
            _ => {
                let case_id = resolution
                    .get("caseId")
                    .and_then(|v| v.as_str())
                    .or_else(|| proposal.payload["caseId"].as_str())
                    .ok_or_else(|| anyhow::anyhow!("请先选择归卷案件"))?
                    .to_string();
                let new_id = insert_hearing_from_proposal(&tx, &proposal)?;
                if proposal.payload["caseId"].is_null() {
                    tx.execute("UPDATE hearings SET case_id=?2 WHERE id=?1", rusqlite::params![new_id, case_id])?;
                }
                write_change_log(&tx, "hearing", &new_id, "created", None,
                    Some(&proposal.payload.to_string()), None, &proposal)?;
                hearing_id = Some(new_id);
            }
        }
    }

    tx.execute(
        "UPDATE intake_proposals SET status='confirmed', resolution_json=?2, resolved_at=datetime('now','localtime') WHERE id=?1",
        rusqlite::params![id, serde_json::to_string(resolution)?],
    )?;
    tx.commit()?;
    let _ = hearing_id;
    // 回读最新状态
    let conn = &*conn;
    let updated = conn
        .query_row(&format!("SELECT {PROPOSAL_COLUMNS} FROM intake_proposals WHERE id=?1"), [id], row_to_proposal)?;
    Ok(updated)
}

/// 从建议 payload 插入 case_deadlines 行（Phase 3 ①②：期限建议确认后落库）。
///
/// 返回 `(id, created)`：同案件 + 同名称 + 同截止日已存在时 `created = false`，
/// 不重复插入——"预估审限"与"手动期限"同意图不重复是验收口径。
fn insert_deadline_from_proposal(
    tx: &rusqlite::Transaction<'_>,
    proposal: &IntakeProposal,
    case_id: &str,
) -> anyhow::Result<(String, bool)> {
    let payload = &proposal.payload;
    let due = payload["dueDate"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("建议缺少期限截止日"))?;
    anyhow::ensure!(
        due.len() == 10 && chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d").is_ok(),
        "期限截止日格式应为 YYYY-MM-DD"
    );
    let name = payload["deadlineName"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("建议缺少期限名称"))?;
    crate::db::cases::get_case(tx, case_id)?;

    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM case_deadlines
             WHERE case_id = ?1 AND deadline_name = ?2 AND due_date = ?3 LIMIT 1",
            rusqlite::params![case_id, name, due],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok((id, false));
    }

    let legal_basis = payload["legalBasis"].as_str().map(str::trim).filter(|value| !value.is_empty());
    // 有法条依据的文书抽取期限落 statutory；纯人工兜底才落 manual。
    let source = if legal_basis.is_some() { "statutory" } else { "manual" };
    let id = crate::db::new_id();
    let now = crate::db::now_local();
    tx.execute(
        "INSERT INTO case_deadlines
           (id, case_id, deadline_name, trigger_date, due_date, deadline_source,
            legal_basis, court_order_ref, notes, completed, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, ?10)",
        rusqlite::params![
            id,
            case_id,
            name,
            payload["triggerDate"].as_str(),
            due,
            source,
            legal_basis,
            // 依据文书：建议来自哪份文书/收件箱项，就指向它
            Some(proposal.ref_id.as_str()),
            Some(format!("来源：{} 建议 {}", proposal.ref_type, proposal.id)),
            now,
        ],
    )?;
    Ok((id, true))
}

/// 从建议 payload 插入 hearings 行（复用 create_case_hearing 的字段口径）。
fn insert_hearing_from_proposal(
    tx: &rusqlite::Transaction<'_>,
    proposal: &IntakeProposal,
) -> anyhow::Result<String> {
    let id = crate::db::new_id();
    let payload = &proposal.payload;
    let case_id = payload["caseId"].as_str().unwrap_or_default().to_string();
    let hearing_date = payload["hearingDate"].as_str().unwrap_or_default().to_string();
    crate::commands::cases::validate_hearing_date(&hearing_date)?;
    let hearing_name = payload["hearingName"].as_str().unwrap_or("开庭").to_string();
    tx.execute(
        "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, venue, court, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, datetime('now','localtime'))",
        rusqlite::params![
            id,
            case_id,
            hearing_name,
            hearing_name,
            hearing_date,
            payload["venue"].as_str(),
            payload["court"].as_str(),
        ],
    )?;
    Ok(id)
}

/// 写日程变更留痕（带证据指针：哪份文书、哪个建议）。
#[allow(clippy::too_many_arguments)]
fn write_change_log(
    tx: &rusqlite::Transaction<'_>,
    entity_type: &str,
    entity_id: &str,
    change_kind: &str,
    old_value: Option<&str>,
    new_value: Option<&str>,
    reason: Option<&str>,
    proposal: &IntakeProposal,
) -> anyhow::Result<()> {
    tx.execute(
        "INSERT INTO schedule_change_log
           (id, entity_type, entity_id, change_kind, old_value_json, new_value_json, reason, evidence_ref_type, evidence_ref_id, proposal_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            crate::db::new_id(),
            entity_type,
            entity_id,
            change_kind,
            old_value,
            new_value,
            reason,
            proposal.ref_type,
            proposal.ref_id,
            proposal.id,
        ],
    )?;
    Ok(())
}

/// 拒绝一条建议（记录原因，供学习信号）。
pub fn reject_proposal(
    conn: &rusqlite::Connection,
    id: &str,
    reason: Option<&str>,
) -> anyhow::Result<()> {
    let rows = conn.execute(
        "UPDATE intake_proposals SET status='rejected', resolution_json=?2, resolved_at=datetime('now','localtime')
         WHERE id=?1 AND status='pending'",
        rusqlite::params![id, reason.map(|r| serde_json::json!({ "reason": r }).to_string())],
    )?;
    anyhow::ensure!(rows > 0, "建议不存在或已处理");
    Ok(())
}

/// 从已抽取的事实生成待确认建议（幂等重跑）。
#[tauri::command]
pub async fn generate_intake_proposals(ref_type: String, ref_id: String) -> Result<Vec<IntakeProposal>, String> {
    super::run_blocking(move || {
        let conn = crate::db::open_db()?;
        generate_proposals(&conn, &ref_type, &ref_id)
    })
    .await
}

/// 列出建议（status 为空 = 全部，新的在前）。
#[tauri::command]
pub async fn list_intake_proposals(status: Option<String>) -> Result<Vec<IntakeProposal>, String> {
    super::run_blocking(move || {
        let conn = crate::db::open_db()?;
        list_proposals(&conn, status.as_deref())
    })
    .await
}

/// 确认一条建议。`resolution` 至少含 `option`；C1 选 reschedule 时需
/// `supersedeHearingId` 与 `reason`；无案件时需 `caseId`。
#[tauri::command]
pub async fn confirm_intake_proposal(id: String, resolution: serde_json::Value) -> Result<IntakeProposal, String> {
    super::run_blocking(move || {
        let mut conn = crate::db::open_db()?;
        confirm_proposal(&mut conn, &id, &resolution)
    })
    .await
}

/// 拒绝一条建议（记录原因）。
#[tauri::command]
pub async fn reject_intake_proposal(id: String, reason: Option<String>) -> Result<(), String> {
    super::run_blocking(move || {
        let conn = crate::db::open_db()?;
        reject_proposal(&conn, &id, reason.as_deref())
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
    }

    fn facts_with_hearing(conn: &rusqlite::Connection, date: &str) {
        conn.execute(
            "INSERT INTO document_facts (id, ref_type, ref_id, doc_type, case_no, hearings_json, overall_confidence, extractor_version)
             VALUES ('f1','case_file','file-1','summons','（2026）鲁02民初664号',?1,0.95,'facts-1')",
            rusqlite::params![serde_json::to_string(&vec![serde_json::json!({
                "date": date, "venue": "第五法庭", "page": 2, "confidence": 0.95
            })]).unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, category) VALUES ('file-1','case-1','传票.pdf','/tmp/x.pdf',10,'summons')",
            [],
        )
        .unwrap();
    }

    /// 只有期限事实（无开庭）的文书：应生成 create_deadline 建议。
    fn facts_with_deadline_only(conn: &rusqlite::Connection, due: &str, name: &str, basis: &str) {
        conn.execute(
            "INSERT INTO document_facts (id, ref_type, ref_id, doc_type, case_no, hearings_json, deadlines_json, overall_confidence, extractor_version)
             VALUES ('f1','case_file','file-1','judgment','（2026）鲁02民初664号','[]',?1,0.95,'facts-1')",
            rusqlite::params![serde_json::to_string(&vec![serde_json::json!({
                "name": name, "dueDate": due, "legalBasis": basis, "page": 3
            })]).unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, category) VALUES ('file-1','case-1','判决书.pdf','/tmp/x.pdf',10,'received')",
            [],
        )
        .unwrap();
    }

    /// Phase 3 ②：能算出日子的期限事实生成 create_deadline 建议，且带页码出处。
    #[test]
    fn deadline_facts_generate_create_deadline_proposals() {
        let conn = conn();
        seed(&conn);
        facts_with_deadline_only(&conn, "2026-01-25", "上诉期", "民诉法第 171 条");
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        assert_eq!(proposals.len(), 1, "只应生成一条期限建议");
        let p = &proposals[0];
        assert_eq!(p.kind, "create_deadline");
        assert_eq!(p.payload["deadlineName"], "上诉期");
        assert_eq!(p.payload["dueDate"], "2026-01-25");
        assert_eq!(p.payload["legalBasis"], "民诉法第 171 条");
        // 证据带页码与法条依据
        assert_eq!(p.evidence[0]["page"], 3);
        assert_eq!(p.evidence[0]["legalBasis"], "民诉法第 171 条");
        // 有案件 → 无冲突
        assert!(p.conflict.is_none());
    }

    /// 没有基准日的相对期间（"送达之日起十五日"）建不出日程，不生成建议。
    #[test]
    fn relative_deadline_without_due_date_generates_nothing() {
        let conn = conn();
        seed(&conn);
        facts_with_deadline_only(&conn, "", "上诉期", "民诉法第 171 条");
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        assert!(proposals.is_empty(), "算不出日子的期限不应生成建议");
    }

    /// 开庭 + 期限同时存在时，两类建议都生成。
    #[test]
    fn hearings_and_deadlines_both_generate_proposals() {
        let conn = conn();
        seed(&conn);
        facts_with_hearing(&conn, "2026-10-26 14:00");
        conn.execute(
            "UPDATE document_facts SET deadlines_json=?1 WHERE id='f1'",
            rusqlite::params![serde_json::to_string(&vec![serde_json::json!({
                "name": "举证期限", "dueDate": "2026-11-05", "legalBasis": "民诉法第 65 条", "page": 2
            })]).unwrap()],
        )
        .unwrap();
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let kinds: Vec<&str> = proposals.iter().map(|p| p.kind.as_str()).collect();
        assert!(kinds.contains(&"create_hearing"), "应有开庭建议: {kinds:?}");
        assert!(kinds.contains(&"create_deadline"), "应有期限建议: {kinds:?}");
    }

    #[test]
    fn generates_hearing_proposal_with_page_evidence() {
        let conn = conn();
        seed(&conn);
        facts_with_hearing(&conn, "2026-10-26 14:00");
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        assert_eq!(proposals.len(), 1);
        let p = &proposals[0];
        assert_eq!(p.kind, "create_hearing");
        assert_eq!(p.payload["hearingDate"], "2026-10-26 14:00");
        // 证据必须带页码出处
        assert_eq!(p.evidence[0]["page"], 2);
        assert!(p.conflict.is_none(), "没有既有排期时不应有冲突");
    }

    #[test]
    fn conflicting_hearing_date_requires_user_decision() {
        let conn = conn();
        seed(&conn);
        facts_with_hearing(&conn, "2026-11-05 14:00");
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status)
             VALUES ('h-old','case-1','第一次开庭','第一次开庭','2026-10-20 09:00','scheduled')",
            [],
        )
        .unwrap();
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let conflict = proposals[0].conflict.as_ref().expect("日期不同必须触发 C1");
        assert_eq!(conflict.kind, "same_case_hearing_date");
        assert_eq!(conflict.options.len(), 3, "两个开庭 / 改期 / 类型误判");
        assert_eq!(conflict.options[1].value, "reschedule");
    }

    #[test]
    fn same_date_is_not_a_conflict() {
        let conn = conn();
        seed(&conn);
        facts_with_hearing(&conn, "2026-10-26 14:00");
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status)
             VALUES ('h-same','case-1','第一次开庭','第一次开庭','2026-10-26 14:00','scheduled')",
            [],
        )
        .unwrap();
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        assert!(proposals[0].conflict.is_none(), "同日不构成冲突");
    }

    #[test]
    fn confirming_reschedule_marks_old_and_logs_both() {
        let conn = conn();
        seed(&conn);
        facts_with_hearing(&conn, "2026-11-05 14:00");
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status)
             VALUES ('h-old','case-1','第一次开庭','第一次开庭','2026-10-20 09:00','scheduled')",
            [],
        )
        .unwrap();
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let mut conn = conn;
        let done = confirm_proposal(
            &mut conn,
            &proposals[0].id,
            &serde_json::json!({ "option": "reschedule", "supersedeHearingId": "h-old", "reason": "传票改期" }),
        )
        .unwrap();
        assert_eq!(done.status, "confirmed");
        // 旧排期标记改期，新排期建立
        let old_status: String = conn
            .query_row("SELECT lifecycle_status FROM hearings WHERE id='h-old'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(old_status, "postponed");
        let new_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM hearings WHERE case_id='case-1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(new_count, 2);
        // 留痕：旧→新 + 证据指针
        let logs: i64 = conn
            .query_row("SELECT COUNT(*) FROM schedule_change_log WHERE entity_type='hearing'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(logs, 1);
        let evidence: String = conn
            .query_row("SELECT evidence_ref_id FROM schedule_change_log LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(evidence, "file-1", "留痕必须带证据指针");
    }

    #[test]
    fn rejecting_records_reason_and_blocks_reconfirm() {
        let conn = conn();
        seed(&conn);
        facts_with_hearing(&conn, "2026-10-26 14:00");
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        reject_proposal(&conn, &proposals[0].id, Some("日期看错了")).unwrap();
        let mut conn = conn;
        let err = confirm_proposal(&mut conn, &proposals[0].id, &serde_json::json!({"option":"confirm"}));
        assert!(err.is_err(), "已拒绝的建议不能重复确认");
    }

    #[test]
    fn regenerating_supersedes_previous_pending() {
        let conn = conn();
        seed(&conn);
        facts_with_hearing(&conn, "2026-10-26 14:00");
        generate_proposals(&conn, "case_file", "file-1").unwrap();
        generate_proposals(&conn, "case_file", "file-1").unwrap();
        let pending = list_proposals(&conn, Some("pending")).unwrap();
        assert_eq!(pending.len(), 1, "重跑后只应有一条 pending");
        let superseded = list_proposals(&conn, Some("superseded")).unwrap();
        assert_eq!(superseded.len(), 1);
    }

    /// C5：低置信度开庭事实（parse 未命中传票/口审规则，仅 0.30）必须停下来问类型。
    #[test]
    fn low_confidence_hearing_requires_type_confirmation() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO document_facts (id, ref_type, ref_id, doc_type, case_no, hearings_json, overall_confidence, extractor_version)
             VALUES ('f1','case_file','file-1','other','（2026）鲁02民初664号',?1,0.30,'facts-1')",
            rusqlite::params![serde_json::to_string(&vec![serde_json::json!({
                "date": "2026-10-26 14:00", "venue": "第五法庭", "page": 2, "confidence": 0.30
            })]).unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, category) VALUES ('file-1','case-1','传票.pdf','/tmp/x.pdf',10,'summons')",
            [],
        )
        .unwrap();

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let conflict = proposals[0].conflict.as_ref().expect("低置信度必须触发 C5");
        assert_eq!(conflict.kind, "doubtful_doc_type");
        assert_eq!(conflict.options.len(), 2, "确认是开庭 / 不是开庭");
        assert_eq!(conflict.options[0].value, "confirm");
        assert_eq!(conflict.options[1].value, "not_hearing");
    }

    /// C5 优先于 C1：日期冲突 + 低置信度同时存在时，先问类型（类型没定，谈不改期）。
    #[test]
    fn doubtful_type_takes_precedence_over_date_conflict() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status)
             VALUES ('h-old','case-1','第一次开庭','第一次开庭','2026-10-20 09:00','scheduled')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO document_facts (id, ref_type, ref_id, doc_type, case_no, hearings_json, overall_confidence, extractor_version)
             VALUES ('f1','case_file','file-1','other','（2026）鲁02民初664号',?1,0.30,'facts-1')",
            rusqlite::params![serde_json::to_string(&vec![serde_json::json!({
                "date": "2026-11-05 14:00", "venue": "第五法庭", "page": 2, "confidence": 0.30
            })]).unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, category) VALUES ('file-1','case-1','传票.pdf','/tmp/x.pdf',10,'summons')",
            [],
        )
        .unwrap();

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        assert_eq!(
            proposals[0].conflict.as_ref().map(|c| c.kind.as_str()),
            Some("doubtful_doc_type"),
            "低置信度时应先问类型，而不是直接问改期"
        );
    }

    /// C3 判重：同一案件下已有相同 sha256 的卷宗文件 → 提示重复材料。
    #[test]
    fn duplicate_sha256_in_same_case_flags_duplicate_document() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, category, source_sha256)
             VALUES ('file-0','case-1','传票-旧.pdf','/tmp/x0.pdf',10,'summons','sha-dup')",
            [],
        )
        .unwrap();
        facts_with_hearing(&conn, "2026-10-26 14:00");
        conn.execute("UPDATE case_files SET source_sha256='sha-dup' WHERE id='file-1'", [])
            .unwrap();

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let conflict = proposals[0].conflict.as_ref().expect("相同 sha256 必须触发 C3");
        assert_eq!(conflict.kind, "duplicate_document");
        assert_eq!(conflict.existing.len(), 1, "应列出已存在的同内容文件");
        assert_eq!(conflict.existing[0]["name"], "传票-旧.pdf");
        assert_eq!(conflict.options.len(), 2, "仍要建立 / 跳过关联");
        assert_eq!(conflict.options[1].value, "skip");
    }

    /// C3 不误伤：sha256 不同时不判重。
    #[test]
    fn different_sha256_is_not_a_duplicate() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, category, source_sha256)
             VALUES ('file-0','case-1','判决书.pdf','/tmp/x0.pdf',10,'received','sha-other')",
            [],
        )
        .unwrap();
        facts_with_hearing(&conn, "2026-10-26 14:00");
        conn.execute("UPDATE case_files SET source_sha256='sha-new' WHERE id='file-1'", [])
            .unwrap();

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        assert!(
            proposals[0].conflict.is_none(),
            "sha256 不同不应判重（且无日期冲突、置信度正常）"
        );
    }

    /// C3 只认 case_file：收件箱项没有落盘 sha256，不应判重。
    #[test]
    fn inbox_items_never_trigger_duplicate_detection() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO inbox_items (id, source_type, content_text, status) VALUES ('item-1','sms','传票','pending')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO document_facts (id, ref_type, ref_id, doc_type, case_no, hearings_json, overall_confidence, extractor_version)
             VALUES ('f1','inbox_item','item-1','summons','（2026）鲁02民初664号',?1,0.95,'facts-1')",
            rusqlite::params![serde_json::to_string(&vec![serde_json::json!({
                "date": "2026-10-26 14:00", "venue": "第五法庭", "page": 2, "confidence": 0.95
            })]).unwrap()],
        )
        .unwrap();

        let proposals = generate_proposals(&conn, "inbox_item", "item-1").unwrap();
        let conflict = proposals[0].conflict.as_ref().expect("无案件应触发 C4");
        assert_eq!(conflict.kind, "uncertain_case", "收件箱项走 C4，不走 C3");
    }

    /// Phase 3 ③ C2：同日不同时刻的另一个开庭算同日多开庭，报 C2 撞期；
    /// 完全同时刻的同一条开庭才是"同一次开庭的不同来源"，不报警。
    #[test]
    fn same_day_different_time_hearing_raises_same_day_collision() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status)
             VALUES ('h-same-day','case-1','第一次开庭','第一次开庭','2026-10-26 09:00','scheduled')",
            [],
        )
        .unwrap();
        facts_with_hearing(&conn, "2026-10-26 14:00");

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let conflict = proposals[0].conflict.as_ref().expect("同日不同时刻开庭应触发 C2");
        assert_eq!(conflict.kind, "same_day_collision");
        assert_eq!(conflict.existing[0]["entityType"], "hearing");
    }

    /// Phase 3 ③ C2：期限截止日与既有开庭同日也算撞期（跨实体类型）。
    #[test]
    fn deadline_due_on_hearing_day_raises_same_day_collision() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status)
             VALUES ('h-day','case-1','第一次开庭','第一次开庭','2026-11-05 09:00','scheduled')",
            [],
        )
        .unwrap();
        facts_with_deadline_only(&conn, "2026-11-05", "举证期限", "民诉法第 65 条");

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let conflict = proposals[0].conflict.as_ref().expect("期限与开庭同日应触发 C2");
        assert_eq!(conflict.kind, "same_day_collision");
        assert_eq!(conflict.existing[0]["entityType"], "hearing");
    }

    /// Phase 3 ③ C2：已开过/已取消的开庭不构成同日撞期。
    #[test]
    fn closed_hearings_do_not_raise_same_day_collision() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status)
             VALUES ('h-held','case-1','第一次开庭','第一次开庭','2026-10-26 09:00','held')",
            [],
        )
        .unwrap();
        facts_with_hearing(&conn, "2026-10-26 14:00");

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        assert!(
            proposals[0].conflict.is_none(),
            "已开过的开庭不应再触发撞期"
        );
    }

    /// Phase 3 ③ C2：同一天只有任务到期也算撞期（任务也是硬时间点）。
    #[test]
    fn task_due_same_day_raises_collision() {
        let conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO tasks (id, case_id, task_name, due_date, completed, deleted_at, created_date)
             VALUES ('t-1','case-1','提交证据清单','2026-10-26',0,NULL,datetime('now','localtime'))",
            [],
        )
        .unwrap();
        facts_with_hearing(&conn, "2026-10-26 14:00");

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let conflict = proposals[0].conflict.as_ref().expect("任务同日应触发 C2");
        assert_eq!(conflict.kind, "same_day_collision");
        assert_eq!(conflict.existing[0]["entityType"], "task");
    }

    /// Phase 3 ①② 验收链：文书里的举证期限 → create_deadline 建议 → 确认后
    /// 落 `case_deadlines`（不是任务），且 `court_order_ref` 指向依据文书。
    #[test]
    fn confirming_deadline_proposal_writes_case_deadlines() {
        let mut conn = conn();
        seed(&conn);
        facts_with_deadline_only(&conn, "2026-11-05", "举证期限", "民诉法第 65 条");

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let proposal = proposals
            .iter()
            .find(|p| p.kind == "create_deadline")
            .expect("应生成期限建议");
        let updated = confirm_proposal(&mut conn, &proposal.id, &serde_json::json!({ "option": "confirm" }))
            .unwrap();
        assert_eq!(updated.status, "confirmed");

        let (case_id, name, due, source, basis, order_ref): (String, String, String, String, String, Option<String>) = conn
            .query_row(
                "SELECT case_id, deadline_name, due_date, deadline_source, legal_basis, court_order_ref
                 FROM case_deadlines WHERE case_id='case-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .unwrap();
        assert_eq!(case_id, "case-1");
        assert_eq!(name, "举证期限");
        assert_eq!(due, "2026-11-05");
        assert_eq!(source, "statutory", "有法条依据的文书抽取期限应落 statutory");
        assert_eq!(basis, "民诉法第 65 条");
        assert_eq!(order_ref.as_deref(), Some("file-1"), "court_order_ref 应指向依据文书");

        let tasks: i64 = conn
            .query_row("SELECT count(*) FROM tasks WHERE case_id='case-1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tasks, 0, "确认期限不应再降级建任务");
    }

    /// Phase 3 ③ C2：期限与开庭同日撞期时，用户选"不建立"则不写任何期限。
    #[test]
    fn same_day_deadline_conflict_can_be_declined() {
        let mut conn = conn();
        seed(&conn);
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status)
             VALUES ('h-day','case-1','第一次开庭','第一次开庭','2026-11-05 09:00','scheduled')",
            [],
        )
        .unwrap();
        facts_with_deadline_only(&conn, "2026-11-05", "举证期限", "民诉法第 65 条");

        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let conflict = proposals[0].conflict.as_ref().expect("期限与开庭同日应触发 C2");
        assert_eq!(conflict.kind, "same_day_collision");
        assert_eq!(conflict.options[1].value, "not_deadline", "期限建议的拒绝选项应语义化");

        let updated = confirm_proposal(&mut conn, &proposals[0].id, &serde_json::json!({ "option": "not_deadline" }))
            .unwrap();
        assert_eq!(updated.status, "confirmed", "不建立也要留痕");
        let deadlines: i64 = conn
            .query_row("SELECT count(*) FROM case_deadlines WHERE case_id='case-1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(deadlines, 0, "选不建立时不应写期限");
    }

    /// Phase 3 验收链末端：确认落的期限应阻止期限引擎重复转正
    /// （"预估审限"与"手动/文书期限"同视图不重复）。
    #[test]
    fn confirmed_deadline_blocks_engine_duplicate() {
        let mut conn = conn();
        seed(&conn);
        facts_with_deadline_only(&conn, "2026-11-05", "举证期限", "民诉法第 65 条");
        let proposals = generate_proposals(&conn, "case_file", "file-1").unwrap();
        let proposal = proposals
            .iter()
            .find(|p| p.kind == "create_deadline")
            .expect("应生成期限建议");
        confirm_proposal(&mut conn, &proposal.id, &serde_json::json!({ "option": "confirm" })).unwrap();

        let result = crate::commands::deadline_materialize::materialize_engine_deadline(
            &conn,
            &crate::commands::deadline_materialize::MaterializeDeadlineInput {
                case_id: "case-1".into(),
                rule_id: None,
                rule_name: "举证期限".into(),
                due_date: "2026-11-05".into(),
                legal_basis: Some("民诉法第 65 条".into()),
                deadline_source: "recommended".into(),
            },
        )
        .unwrap();
        assert!(result.already_existed, "同名称同截止日的既有期限应阻止引擎重复转正");
        assert_eq!(result.deadline_source, "statutory", "应返回既有期限的来源");

        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM case_deadlines WHERE case_id='case-1' AND deadline_name='举证期限' AND due_date='2026-11-05'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "同视图只应有一条期限");
    }
}
