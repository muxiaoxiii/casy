//! M0.5：新增文件 triage。
//!
//! 设计依据：实施计划 §5 M0.5；设计文档 §2 不变量 7/13、§5.2、§12.2。
//!
//! M0 **不调用 AI**：只用确定性规则（路径、文件名、兄弟节点、既有案件规则）。
//! 因此这里的"候选"全部来自可复现的证据，`candidates_json` 里每一条都带
//! `evidence` 与 `sourceType`；没有任何证据时给 `no_evidence` 而不是猜一个。
//!
//! 三条硬约束：
//! - **不自动落盘任何归属**（不变量 7）：本模块只写 `dossier_intake` 与
//!   `dossier_proposals`，绝不改 `case_files.relative_path`、绝不移动文件；
//! - **不因为无法归类而拒绝或隐藏文件**（不变量 13）：默认 `unclassified` +
//!   `no_evidence`，"先放着"是合法终态，无期限；
//! - `multiple_candidates` 必须把所有候选并存入 `candidates_json`，UI 全部展示，
//!   不得自动挑一个。

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::db;

/// 六种 resolution（实施计划 M0.5）。`unclassified` 是默认且永远合法。
pub const RESOLUTIONS: [&str; 6] = [
    "unclassified",
    "case_stage",
    "existing_document",
    "existing_collection",
    "new_document",
    "duplicate",
];

/// 四级置信度。`multiple_candidates` 与 `no_evidence` 都不得被自动裁决掉。
pub const CONFIDENCES: [&str; 4] = ["certain", "likely", "multiple_candidates", "no_evidence"];

/// 待归类列表的一条。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierIntakeItem {
    pub id: String,
    pub file_id: String,
    pub file_name: String,
    pub relative_path: Option<String>,
    pub root_id: Option<String>,
    pub root_uri: Option<String>,
    pub root_kind: Option<String>,
    pub path_state: String,
    pub file_size: Option<i64>,
    pub blob_sha256: Option<String>,
    pub source_kind: String,
    pub source_uri: Option<String>,
    pub observed_at: Option<String>,
    /// 候选列表；`multiple_candidates` 时长度 > 1，UI 必须全部展示。
    pub candidates: Option<serde_json::Value>,
    pub confidence: Option<String>,
    pub resolution: Option<String>,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<String>,
    /// 同字节实例数（duplicate 判定的直接依据）
    pub same_blob_instances: i64,
}

/// 一次 triage 的结果统计。
#[derive(Debug, Clone, Serialize, Default, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierTriageReport {
    pub scanned: usize,
    pub resolved: usize,
    pub left_unclassified: usize,
    pub duplicates: usize,
    pub multiple_candidates: usize,
    pub no_evidence: usize,
    pub proposals_created: usize,
    /// 本次没有调用任何 AI
    pub ai_calls: u32,
}

// ── 确定性规则 ───────────────────────────────────────────────────────────────

/// 一个候选归属。全部字段都是证据，不是猜测。
#[derive(Debug, Clone, Serialize)]
struct Candidate {
    kind: &'static str,
    target_id: String,
    label: String,
    source_type: &'static str,
    evidence: String,
}

/// 兄弟节点证据：同目录下其它文件已经归属到某个案件/集合时，
/// 新文件"和它们放在一起"是一条可复现的路径证据（确定性，非 AI）。
fn sibling_evidence(
    tx: &rusqlite::Transaction<'_>,
    relative_path: &str,
) -> anyhow::Result<Vec<Candidate>> {
    let Some(index) = relative_path.rfind('/') else {
        return Ok(Vec::new());
    };
    let dir = &relative_path[..index];
    let prefix = format!("{dir}/%");
    let mut statement = tx.prepare(
        "SELECT DISTINCT case_id, relative_path FROM case_files
         WHERE deleted_at IS NULL AND case_id IS NOT NULL
           AND relative_path LIKE ?1 ESCAPE '\\' LIMIT 20",
    )?;
    let rows = statement
        .query_map(params![prefix], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(case_id, sibling)| Candidate {
            kind: "case_stage",
            target_id: case_id.clone(),
            label: format!("同目录已归属案件的文件: {sibling}"),
            source_type: "path",
            evidence: format!("兄弟节点 {sibling} 已归属 case_id={case_id}"),
        })
        .collect())
}

/// 案件目录命名规则：目录名形如 `（2024）京01民初123号` / `甲案` 等既有案件名。
///
/// 只做"名字是否与某个案件显示名相同"的确定性匹配，不做语义推断。
fn case_name_evidence(
    tx: &rusqlite::Transaction<'_>,
    relative_path: &str,
) -> anyhow::Result<Vec<Candidate>> {
    let segments: Vec<&str> = relative_path.split('/').collect();
    let mut candidates = Vec::new();
    for segment in &segments[..segments.len().saturating_sub(1)] {
        if segment.trim().is_empty() {
            continue;
        }
        let matches = tx
            .prepare(
                "SELECT id, COALESCE(NULLIF(case_name, ''), case_no, id) AS label
                 FROM cases WHERE case_name = ?1 OR case_no = ?1 LIMIT 5",
            )?
            .query_map(params![segment], |row| {
                Ok(Candidate {
                    kind: "case_stage",
                    target_id: row.get::<_, String>(0)?,
                    label: row.get::<_, String>(1)?,
                    source_type: "path",
                    evidence: format!("目录名 {segment} 与案件标识完全一致"),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        candidates.extend(matches);
    }
    Ok(candidates)
}

/// duplicate 判定：blob 已存在 → 只加位置记录，不新建任何对象。
fn duplicate_instances(tx: &rusqlite::Transaction<'_>, blob: &str) -> anyhow::Result<i64> {
    Ok(tx.query_row(
        "SELECT COUNT(*) FROM case_files WHERE blob_sha256 = ?1 AND deleted_at IS NULL",
        params![blob],
        |row| row.get(0),
    )?)
}

// ── 查询 ────────────────────────────────────────────────────────────────────

const INTAKE_COLUMNS: &str = "i.id, i.file_id, f.file_name, f.relative_path, f.root_id,
    r.uri AS root_uri, r.kind AS root_kind, f.path_state, f.file_size, f.blob_sha256,
    i.source_kind, i.source_uri, i.observed_at, i.candidates_json, i.confidence,
    i.resolution, i.resolved_by, i.resolved_at";

fn row_to_intake(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierIntakeItem> {
    Ok(DossierIntakeItem {
        id: row.get("id")?,
        file_id: row.get("file_id")?,
        file_name: row.get("file_name")?,
        relative_path: row.get("relative_path")?,
        root_id: row.get("root_id")?,
        root_uri: row.get("root_uri")?,
        root_kind: row.get("root_kind")?,
        path_state: row.get("path_state")?,
        file_size: row.get("file_size")?,
        blob_sha256: row.get("blob_sha256")?,
        source_kind: row.get("source_kind")?,
        source_uri: row.get("source_uri")?,
        observed_at: row.get("observed_at")?,
        candidates: row
            .get::<_, Option<String>>("candidates_json")?
            .and_then(|raw| serde_json::from_str(&raw).ok()),
        confidence: row.get("confidence")?,
        resolution: row.get("resolution")?,
        resolved_by: row.get("resolved_by")?,
        resolved_at: row.get("resolved_at")?,
        same_blob_instances: row.get::<_, Option<i64>>("same_blob_instances")?.unwrap_or(0),
    })
}

/// 待归类列表（M0.5 默认视图）= `resolution IS NULL` 或 `resolution = 'unclassified'`。
///
/// 「先放着」不设期限，所以没有"超期未归类"的过滤条件。
pub fn list_intake(
    conn: &Connection,
    resolution: Option<String>,
    limit: Option<i64>,
) -> anyhow::Result<Vec<DossierIntakeItem>> {
    if let Some(value) = resolution.as_deref() {
        if !RESOLUTIONS.contains(&value) {
            anyhow::bail!("未知 resolution {value}；M0 仅支持 {}", RESOLUTIONS.join(" / "));
        }
    }
    let cap = limit.unwrap_or(500).clamp(1, 5000);
    let filter = resolution
        .as_deref()
        .map(|value| format!("AND i.resolution = '{value}'"))
        .unwrap_or_else(|| "AND (i.resolution IS NULL OR i.resolution = 'unclassified')".to_string());
    let sql = format!(
        "SELECT {INTAKE_COLUMNS},
           (SELECT COUNT(*) FROM case_files dup
             WHERE dup.blob_sha256 = f.blob_sha256 AND dup.deleted_at IS NULL
               AND f.blob_sha256 IS NOT NULL) AS same_blob_instances
         FROM dossier_intake i
         JOIN case_files f ON f.id = i.file_id
         LEFT JOIN dossier_roots r ON r.id = f.root_id
         WHERE f.deleted_at IS NULL {filter}
         ORDER BY i.observed_at DESC, i.id ASC
         LIMIT {cap}"
    );
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map([], row_to_intake)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

// ── triage 执行 ──────────────────────────────────────────────────────────────

/// 对单条 intake 跑确定性规则。
///
/// 返回 `(confidence, resolution, candidates_json)`。
/// 只有 `certain` 才会写 `resolution`；`likely` / `multiple_candidates` /
/// `no_evidence` 一律保持 `resolution = 'unclassified'`，交给人裁决。
fn triage_one(
    tx: &rusqlite::Transaction<'_>,
    file_id: &str,
) -> anyhow::Result<(&'static str, Option<&'static str>, Option<serde_json::Value>)> {
    let (relative, blob) = tx
        .query_row(
            "SELECT relative_path, blob_sha256 FROM case_files WHERE id = ?1 AND deleted_at IS NULL",
            params![file_id],
            |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?
        .unwrap_or((None, None));

    // duplicate：blob 已存在 → 只加位置记录，不新建任何对象。
    if let Some(blob) = blob.as_deref() {
        let instances = duplicate_instances(tx, blob)?;
        if instances > 1 {
            return Ok((
                "certain",
                Some("duplicate"),
                Some(serde_json::json!([{
                    "kind": "duplicate",
                    "blobSha256": blob,
                    "instances": instances,
                    "sourceType": "content",
                    "evidence": format!("全库已有 {instances} 条同 SHA-256 记录，本条只登记位置"),
                }])),
            ));
        }
    }

    let Some(relative) = relative else {
        return Ok(("no_evidence", None, None));
    };
    let mut candidates = sibling_evidence(tx, &relative)?;
    candidates.extend(case_name_evidence(tx, &relative)?);

    match candidates.len() {
        0 => Ok(("no_evidence", None, None)),
        1 => {
            let candidate = &candidates[0];
            Ok((
                "likely",
                None,
                Some(serde_json::json!([{
                    "kind": candidate.kind,
                    "targetId": candidate.target_id,
                    "label": candidate.label,
                    "sourceType": candidate.source_type,
                    "evidence": candidate.evidence,
                }])),
            ))
        }
        _ => {
            // 多候选：全部并列存入，绝不自动挑一个。
            let payload: Vec<serde_json::Value> = candidates
                .iter()
                .map(|candidate| {
                    serde_json::json!({
                        "kind": candidate.kind,
                        "targetId": candidate.target_id,
                        "label": candidate.label,
                        "sourceType": candidate.source_type,
                        "evidence": candidate.evidence,
                    })
                })
                .collect();
            Ok(("multiple_candidates", None, Some(serde_json::json!(payload))))
        }
    }
}

/// 对指定根（或全部根）里尚未裁决的 intake 跑确定性规则。
///
/// 只写 `dossier_intake` 与 `dossier_proposals`：不改路径、不移动文件、不建 document。
pub fn triage_intake(
    conn: &Connection,
    root_id: Option<String>,
    limit: Option<i64>,
) -> anyhow::Result<DossierTriageReport> {
    let cap = limit.unwrap_or(500).clamp(1, 5000);
    // 用 COALESCE(?1,'') 让「限定根」与「不限根」走同一条 SQL，
    // 免得两条语句的类型在编译期对不上。
    let pending: Vec<String> = conn
        .prepare(
            "SELECT i.id FROM dossier_intake i
             JOIN case_files f ON f.id = i.file_id
             WHERE f.deleted_at IS NULL
               AND (?1 IS NULL OR f.root_id = ?1)
               AND (i.resolution IS NULL OR i.resolution = 'unclassified')
             ORDER BY i.observed_at ASC LIMIT ?2",
        )?
        .query_map(params![root_id, cap], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut report = DossierTriageReport { ai_calls: 0, ..Default::default() };
    for intake_id in pending {
        let tx = conn.unchecked_transaction()?;
        let file_id: String = match tx.query_row(
            "SELECT file_id FROM dossier_intake WHERE id = ?1",
            params![intake_id],
            |row| row.get(0),
        ) {
            Ok(file_id) => file_id,
            Err(error) => {
                log::warn!("dossier triage: intake {intake_id} 读取失败: {error}");
                continue;
            }
        };
        report.scanned += 1;
        let (confidence, resolution, candidates) = triage_one(&tx, &file_id)?;
        let now = db::now_local();
        tx.execute(
            "UPDATE dossier_intake SET confidence = ?2, resolution = ?3, candidates_json = ?4,
               updated_at = ?5 WHERE id = ?1",
            params![
                intake_id,
                confidence,
                resolution.unwrap_or("unclassified"),
                candidates.map(|value| value.to_string()),
                now,
            ],
        )?;
        // duplicate 是唯一可以在 M0 内自动落定的 resolution（不涉及任何物理归属，
        // 只是"这条记录指向已存在的字节"）。其余一律留给用户裁决。
        if resolution == Some("duplicate") {
            report.duplicates += 1;
            report.resolved += 1;
        } else {
            report.left_unclassified += 1;
            match confidence {
                "multiple_candidates" => report.multiple_candidates += 1,
                "no_evidence" => report.no_evidence += 1,
                _ => {}
            }
        }
        tx.commit()?;
    }
    log::info!(
        "dossier triage finished: scanned={} resolved={} unclassified={} multi={} no_evidence={} ai_calls=0",
        report.scanned,
        report.resolved,
        report.left_unclassified,
        report.multiple_candidates,
        report.no_evidence
    );
    Ok(report)
}

/// 用户裁决。M0 只改逻辑归属记录，**绝不在此移动或改写文件**。
///
/// `resolution` 为 `duplicate` 时不动 `case_files` 的任何定位列 ——
/// duplicate 的语义就是"同一字节的另一个位置"。
pub fn resolve_intake(
    conn: &Connection,
    intake_id: &str,
    resolution: &str,
    resolved_by: Option<String>,
    candidate_index: Option<usize>,
) -> anyhow::Result<DossierIntakeItem> {
    if !RESOLUTIONS.contains(&resolution) {
        anyhow::bail!("未知 resolution {resolution}；M0 仅支持 {}", RESOLUTIONS.join(" / "));
    }
    let now = db::now_local();
    let tx = conn.unchecked_transaction()?;
    let current = tx
        .query_row(
            "SELECT file_id, candidates_json FROM dossier_intake WHERE id = ?1",
            params![intake_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("triage 记录不存在: {intake_id}"))?;

    // 用户显式选中的候选要留痕（哪一条、什么时候、谁选的）。
    let chosen = candidate_index.and_then(|index| {
        current
            .1
            .as_deref()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .and_then(|value| value.as_array().and_then(|items| items.get(index).cloned()))
    });
    if candidate_index.is_some() && chosen.is_none() {
        anyhow::bail!("候选序号越界：{candidate_index:?} 不在 candidates_json 内");
    }

    tx.execute(
        "UPDATE dossier_intake SET resolution = ?2, resolved_by = ?3, resolved_at = ?4,
           updated_at = ?4 WHERE id = ?1",
        params![intake_id, resolution, resolved_by, now],
    )?;

    // 裁决本身也作为一条字段观察留痕（source_type='user'），便于回溯。
    tx.execute(
        "INSERT INTO dossier_field_observations
           (id, file_id, field, raw_value, normalized_value, source_type, source_locator,
            extractor, status, created_at)
         VALUES (?1, ?2, 'intake_resolution', ?3, ?4, 'user', ?5, ?6, 'confirmed', ?7)",
        params![
            db::new_id(),
            current.0,
            resolution,
            chosen.as_ref().map(|value| value.to_string()),
            intake_id,
            resolved_by,
            now,
        ],
    )?;
    tx.commit()?;

    let item = conn
        .query_row(
            &format!(
                "SELECT {INTAKE_COLUMNS},
                   (SELECT COUNT(*) FROM case_files dup
                     WHERE dup.blob_sha256 = f.blob_sha256 AND dup.deleted_at IS NULL
                       AND f.blob_sha256 IS NOT NULL) AS same_blob_instances
                 FROM dossier_intake i
                 JOIN case_files f ON f.id = i.file_id
                 LEFT JOIN dossier_roots r ON r.id = f.root_id
                 WHERE i.id = ?1"
            ),
            params![intake_id],
            row_to_intake,
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("triage 记录不存在: {intake_id}"))?;
    log::info!("dossier intake resolved: id={intake_id} resolution={resolution}");
    Ok(item)
}

/// 「先放着」：显式把 resolution 置回 `unclassified`，不设期限（不变量 13）。
///
/// 与"什么都不做"的区别只是留痕：界面需要知道用户看过并决定暂缓。
pub fn defer_intake(conn: &Connection, intake_id: &str) -> anyhow::Result<DossierIntakeItem> {
    resolve_intake(conn, intake_id, "unclassified", Some("deferred".to_string()), None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::run_migrations;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn, 0).unwrap();
        conn
    }

    fn insert_file(conn: &Connection, root_id: &str, relative: &str, blob: Option<&str>) -> String {
        if let Some(blob) = blob {
            conn.execute(
                "INSERT OR IGNORE INTO dossier_blobs (sha256, size, first_seen_at) VALUES (?1, 10, ?2)",
                params![blob, db::now_local()],
            )
            .unwrap();
        }
        let id = db::new_id();
        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category, source_type,
               management_mode, root_id, relative_path, blob_sha256, path_state, scan_size,
               scan_mtime_ms, scan_checked_at)
             VALUES (?1, ?2, ?3, 'other', 'scan', 'registered', ?4, ?5, ?6, 'unknown', 10, 100, ?7)",
            params![
                id,
                relative.rsplit('/').next().unwrap(),
                format!("/root/{relative}"),
                root_id,
                relative,
                blob,
                db::now_local()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_intake (id, file_id, source_kind, source_uri, observed_at)
             VALUES (?1, ?2, 'registered_dir', ?3, ?4)",
            params![db::new_id(), id, format!("/root/{relative}"), db::now_local()],
        )
        .unwrap();
        id
    }

    fn intake_id_of(conn: &Connection, file_id: &str) -> String {
        conn.query_row(
            "SELECT id FROM dossier_intake WHERE file_id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .unwrap()
    }

    #[test]
    fn triage_leaves_everything_unclassified_without_evidence() {
        let conn = conn();
        let root = tempfile::tempdir().unwrap();
        let root_id = {
            let row = super::super::roots::register_root(
                &conn,
                &root.path().to_string_lossy(),
                "registered",
                "readonly",
            )
            .unwrap();
            row.id
        };
        let file_id = insert_file(&conn, &root_id, "甲案/001.pdf", None);
        let report = triage_intake(&conn, Some(root_id.clone()), None).unwrap();
        assert_eq!(report.scanned, 1);
        assert_eq!(report.resolved, 0, "没有证据不得自动落定");
        assert_eq!(report.no_evidence, 1);
        assert_eq!(report.ai_calls, 0);

        let items = list_intake(&conn, None, None).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].confidence.as_deref(), Some("no_evidence"));
        // 跑过 triage 但没有任何证据 → unclassified（默认且永远合法），不是 NULL。
        assert_eq!(items[0].resolution.as_deref(), Some("unclassified"));
        assert!(items[0].resolved_at.is_none(), "规则不得冒充用户裁决");
        assert!(items[0].candidates.is_none());
        let _ = file_id;
    }

    #[test]
    fn triage_marks_duplicate_without_creating_any_new_object() {
        let conn = conn();
        let root = tempfile::tempdir().unwrap();
        let root_id = super::super::roots::register_root(
            &conn,
            &root.path().to_string_lossy(),
            "registered",
            "readonly",
        )
        .unwrap()
        .id;
        let blob = "a".repeat(64);
        insert_file(&conn, &root_id, "甲案/原件.pdf", Some(&blob));
        let second = insert_file(&conn, &root_id, "备份/副本.pdf", Some(&blob));

        let before_files: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files", [], |row| row.get(0))
            .unwrap();
        let report = triage_intake(&conn, None, None).unwrap();
        assert_eq!(report.duplicates, 2, "两条同字节记录都应判 duplicate");

        let after_files: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files", [], |row| row.get(0))
            .unwrap();
        assert_eq!(before_files, after_files, "duplicate 只登记位置，不新建对象");
        let _ = second;
    }

    #[test]
    fn multiple_candidates_are_all_kept_side_by_side() {
        let conn = conn();
        let root = tempfile::tempdir().unwrap();
        let root_id = super::super::roots::register_root(
            &conn,
            &root.path().to_string_lossy(),
            "registered",
            "readonly",
        )
        .unwrap()
        .id;
        // 两个同目录的兄弟节点已归属两个不同案件 → 必须出现两个候选，不得自动挑一个。
        conn.execute_batch(
            "INSERT INTO cases (id, case_name, client_name, track) VALUES
               ('case-a', '甲案', '甲公司', 'other'),
               ('case-b', '甲案', '乙公司', 'other');",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category, case_id, root_id,
               relative_path, path_state)
             VALUES ('sib-a', 'a.pdf', '/root/甲案/a.pdf', 'evidence', 'case-a', ?1, '甲案/a.pdf', 'stable')",
            params![root_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category, case_id, root_id,
               relative_path, path_state)
             VALUES ('sib-b', 'b.pdf', '/root/甲案/b.pdf', 'evidence', 'case-b', ?1, '甲案/b.pdf', 'stable')",
            params![root_id],
        )
        .unwrap();
        insert_file(&conn, &root_id, "甲案/新文件.pdf", None);

        let report = triage_intake(&conn, None, None).unwrap();
        assert_eq!(report.multiple_candidates, 1);
        assert_eq!(report.resolved, 0, "多候选不得自动落定");

        let items = list_intake(&conn, None, None).unwrap();
        let item = items
            .iter()
            .find(|item| item.relative_path.as_deref() == Some("甲案/新文件.pdf"))
            .expect("新文件必须出现在待归类列表");
        assert_eq!(item.confidence.as_deref(), Some("multiple_candidates"));
        let candidates = item.candidates.as_ref().expect("候选必须入库").as_array().unwrap().clone();
        assert!(candidates.len() >= 2, "候选必须全部并存，实际 {}", candidates.len());
        let targets: Vec<String> = candidates
            .iter()
            .filter_map(|value| value.get("targetId").and_then(|value| value.as_str()).map(String::from))
            .collect();
        assert!(targets.contains(&"case-a".to_string()));
        assert!(targets.contains(&"case-b".to_string()));
    }

    #[test]
    fn resolve_intake_keeps_the_physical_path_untouched() {
        let conn = conn();
        let root = tempfile::tempdir().unwrap();
        let root_id = super::super::roots::register_root(
            &conn,
            &root.path().to_string_lossy(),
            "registered",
            "readonly",
        )
        .unwrap()
        .id;
        let file_id = insert_file(&conn, &root_id, "甲案/001.pdf", None);
        let intake_id = intake_id_of(&conn, &file_id);

        let before_path: String = conn
            .query_row(
                "SELECT relative_path FROM case_files WHERE id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .unwrap();
        let resolved =
            resolve_intake(&conn, &intake_id, "case_stage", Some("tester".to_string()), None).unwrap();
        assert_eq!(resolved.resolution.as_deref(), Some("case_stage"));
        assert_eq!(resolved.resolved_by.as_deref(), Some("tester"));
        assert!(resolved.resolved_at.is_some());

        let after_path: String = conn
            .query_row(
                "SELECT relative_path FROM case_files WHERE id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(before_path, after_path, "归属裁决不得改动物理路径");
        let root_id_after: Option<String> = conn
            .query_row(
                "SELECT root_id FROM case_files WHERE id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(root_id_after.as_deref(), Some(root_id.as_str()));

        assert!(resolve_intake(&conn, &intake_id, "nope", None, None).is_err());
        assert!(resolve_intake(&conn, "missing", "unclassified", None, None).is_err());
    }

    #[test]
    fn defer_intake_returns_to_unclassified_without_a_deadline() {
        let conn = conn();
        let root = tempfile::tempdir().unwrap();
        let root_id = super::super::roots::register_root(
            &conn,
            &root.path().to_string_lossy(),
            "registered",
            "readonly",
        )
        .unwrap()
        .id;
        let file_id = insert_file(&conn, &root_id, "甲案/001.pdf", None);
        let intake_id = intake_id_of(&conn, &file_id);
        let deferred = defer_intake(&conn, &intake_id).unwrap();
        assert_eq!(deferred.resolution.as_deref(), Some("unclassified"));
        assert_eq!(deferred.resolved_by.as_deref(), Some("deferred"));
        // 仍留在待归类默认视图里（unclassified 是默认视图的一部分）。
        let items = list_intake(&conn, None, None).unwrap();
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn list_intake_rejects_unknown_resolution_filter() {
        let conn = conn();
        assert!(list_intake(&conn, Some("nope".to_string()), None).is_err());
        assert!(list_intake(&conn, Some("unclassified".to_string()), None).is_ok());
    }
}
