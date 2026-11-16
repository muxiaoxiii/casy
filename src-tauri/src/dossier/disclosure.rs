//! M1.5 导出即披露事件：`dossier_process_events` + `dossier_process_event_items`。
//!
//! 设计依据：设计文档 §3.2 / §12.4；实施计划 §6 M1.5。
//!
//! 本模块回答一个问题：**什么时间把哪些文件的哪些版本发给了谁**。
//! 这句话有四个都必须可查的部分，缺一个披露历史就是假的：
//!
//! - **什么时间**：`occurred_at`。导出类事件取导出完成时刻——这是操作事实，
//!   不是对文书落款日期的推测。
//! - **哪些文件**：`dossier_process_event_items.file_id` + `destination`（在导出物里的路径）。
//! - **哪个版本**：`blob_sha256`。同名文件换内容就是另一个 blob，所以只记文件名不够。
//! - **发给谁**：`recipient` / `recipient_kind` / `channel`。
//!
//! 硬边界：
//! 1. **未知留空**。收件方没人说就留空，不写"相关方""客户"占位；`actor` 没人说就留空，
//!    不用当前登录用户猜。
//! 2. **不猜披露类型**。`type` 由规格里显式声明的 `recipient_kind` 决定
//!    （client→export_client / court→export_court / opposing→export_opposing /
//!    internal→export_internal）。没有声明就不建事件，而不是默认塞一个"客户"进去——
//!    那会把一次内部备份记成对外披露，比不记更糟。
//! 3. **manifest 不可清理**。这一条靠 v56 的两条触发器在数据库层保证，
//!    本模块不提供任何清空 manifest 的入口。
//! 4. **只读 NAS**。本模块不碰文件系统，只写库。

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db;

// ── 常量 ─────────────────────────────────────────────────────────────────────

/// 披露事件类型。前四个是导出类（M1.5 只产生这四种），其余为 §3.2 预留。
pub const PROCESS_EVENT_TYPES: [&str; 12] = [
    "draft",
    "review",
    "send",
    "submit",
    "receive",
    "disclose",
    "export_client",
    "export_court",
    "export_opposing",
    "export_internal",
    "note",
    "other",
];

/// 收件方种类 → 事件类型的映射表。**一张表，不散在代码里**：前端据此渲染下拉，
/// 后端据此校验，两边不会漂移。
pub const RECIPIENT_KINDS: [&str; 6] = ["client", "court", "opposing", "internal", "agent", "other"];

/// 收件方种类到导出事件类型的前缀。
const EXPORT_TYPE_PREFIX: &str = "export_";

/// 把收件方种类翻译成导出事件类型。未知种类返回 None——调用方据此拒绝，不猜。
pub fn export_event_type_for(recipient_kind: &str) -> Option<&'static str> {
    if !RECIPIENT_KINDS.contains(&recipient_kind) {
        return None;
    }
    PROCESS_EVENT_TYPES
        .iter()
        .find(|candidate| **candidate == format!("{EXPORT_TYPE_PREFIX}{recipient_kind}"))
        .copied()
}

// ── DTO ─────────────────────────────────────────────────────────────────────

/// 规格里的披露意图（`dossier_export_specs.disclosure_json`）。
///
/// `recipient_kind` 是**唯一必填项**：没有它就无法确定事件类型，而猜一个类型
/// 比不记事件更危险。`recipient`（具体名字）可以为空——空着比编一个名字好。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierDisclosure {
    pub recipient: String,
    pub recipient_kind: String,
    pub channel: String,
    pub note: String,
}

/// 一条披露事件（列表行）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierDisclosureEvent {
    pub id: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub export_id: Option<String>,
    pub spec_id: Option<String>,
    pub spec_name: Option<String>,
    pub recipient: Option<String>,
    pub recipient_kind: Option<String>,
    pub channel: Option<String>,
    pub occurred_at: Option<String>,
    pub actor: Option<String>,
    pub subject: Option<String>,
    pub payload: Option<serde_json::Value>,
    /// 这一条事件交出去的文件数（逐项行数，不是入选数）
    pub item_count: i64,
    /// 逐项（文件名 + blob + 在导出物里的路径）。列表默认不带，详情才带。
    pub items: Vec<DossierDisclosureItem>,
    pub created_at: Option<String>,
}

/// 披露事件的一项：哪个文件的哪个版本，在导出物里的哪个位置。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierDisclosureItem {
    pub file_id: Option<String>,
    pub file_name: Option<String>,
    pub relative_path: Option<String>,
    pub blob_sha256: Option<String>,
    pub destination: Option<String>,
    pub file_size: Option<i64>,
}

/// 披露历史的筛选条件。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierDisclosureQuery {
    /// 只列某类事件（`export_client` / `export_court` / …）
    pub event_type: Option<String>,
    /// 只列发给某类对象的
    pub recipient_kind: Option<String>,
    /// 只列涉及某个案件的
    pub case_id: Option<String>,
    /// 只列涉及某个文件的（"这个文件的哪个版本发给过谁"）
    pub file_id: Option<String>,
    /// 只列涉及某个 blob 的
    pub blob_sha256: Option<String>,
    pub limit: Option<i64>,
}

// ── 读取 ────────────────────────────────────────────────────────────────────

const EVENT_COLUMNS: &str = "
    e.id, e.type, e.export_id, s.id AS spec_id, s.name AS spec_name,
    e.recipient, e.recipient_kind, e.channel, e.occurred_at, e.actor, e.subject,
    e.payload_json, e.created_at,
    (SELECT COUNT(*) FROM dossier_process_event_items i WHERE i.event_id = e.id) AS item_count
";

const EVENT_FROM: &str = "
    FROM dossier_process_events e
    LEFT JOIN dossier_exports x ON x.id = e.export_id
    LEFT JOIN dossier_export_specs s ON s.id = x.spec_id
";

fn row_to_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierDisclosureEvent> {
    Ok(DossierDisclosureEvent {
        id: row.get("id")?,
        event_type: row.get("type")?,
        export_id: row.get("export_id")?,
        spec_id: row.get("spec_id")?,
        spec_name: row.get("spec_name")?,
        recipient: row.get("recipient")?,
        recipient_kind: row.get("recipient_kind")?,
        channel: row.get("channel")?,
        occurred_at: row.get("occurred_at")?,
        actor: row.get("actor")?,
        subject: row.get("subject")?,
        payload: row
            .get::<_, Option<String>>("payload_json")?
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok()),
        item_count: row.get("item_count")?,
        items: Vec::new(),
        created_at: row.get("created_at")?,
    })
}

/// 披露历史。**纯查询**：不写库、不碰文件系统。
///
/// `limit` 默认 200。披露历史的行数会一直涨，界面要能分页/过滤，
/// 但一次性把几万行推给前端只会让界面卡住（M0.6 的 `list_intake` 同款教训）。
pub fn list_disclosure_events(
    conn: &rusqlite::Connection,
    query: &DossierDisclosureQuery,
) -> anyhow::Result<Vec<DossierDisclosureEvent>> {
    if let Some(event_type) = &query.event_type {
        if !PROCESS_EVENT_TYPES.contains(&event_type.as_str()) {
            anyhow::bail!(
                "未知事件类型 {event_type}；仅支持 {}",
                PROCESS_EVENT_TYPES.join(" / ")
            );
        }
    }
    if let Some(kind) = &query.recipient_kind {
        if !RECIPIENT_KINDS.contains(&kind.as_str()) {
            anyhow::bail!("未知收件方种类 {kind}；仅支持 {}", RECIPIENT_KINDS.join(" / "));
        }
    }
    let mut sql = format!("SELECT {EVENT_COLUMNS} {EVENT_FROM} WHERE 1 = 1");
    let mut binds: Vec<String> = Vec::new();
    if let Some(event_type) = &query.event_type {
        sql.push_str(" AND e.type = ?");
        binds.push(event_type.clone());
    }
    if let Some(kind) = &query.recipient_kind {
        sql.push_str(" AND e.recipient_kind = ?");
        binds.push(kind.clone());
    }
    if let Some(case_id) = &query.case_id {
        // 走逐项反查：事件本身没有案件列，"涉及哪个案件"是逐项的事实。
        sql.push_str(
            " AND e.id IN (SELECT i.event_id FROM dossier_process_event_items i
                            JOIN case_files f ON f.id = i.file_id WHERE f.case_id = ?)",
        );
        binds.push(case_id.clone());
    }
    if let Some(file_id) = &query.file_id {
        sql.push_str(" AND e.id IN (SELECT i.event_id FROM dossier_process_event_items i WHERE i.file_id = ?)");
        binds.push(file_id.clone());
    }
    if let Some(blob) = &query.blob_sha256 {
        sql.push_str(
            " AND e.id IN (SELECT i.event_id FROM dossier_process_event_items i WHERE i.blob_sha256 = ?)",
        );
        binds.push(blob.clone());
    }
    sql.push_str(" ORDER BY COALESCE(e.occurred_at, e.created_at) DESC, e.created_at DESC");
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    sql.push_str(&format!(" LIMIT {limit}"));

    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(binds.iter()), row_to_event)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 一条披露事件的详情（含逐项）。
pub fn load_disclosure_event(
    conn: &rusqlite::Connection,
    event_id: &str,
) -> anyhow::Result<DossierDisclosureEvent> {
    let mut event = conn
        .prepare(&format!("SELECT {EVENT_COLUMNS} {EVENT_FROM} WHERE e.id = ?1"))?
        .query_row(params![event_id], row_to_event)
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("披露事件不存在: {event_id}"))?;
    event.items = conn
        .prepare(
            "SELECT i.file_id, f.file_name, f.relative_path, i.blob_sha256, i.destination, f.file_size
             FROM dossier_process_event_items i
             LEFT JOIN case_files f ON f.id = i.file_id
             WHERE i.event_id = ?1 ORDER BY i.destination, i.blob_sha256",
        )?
        .query_map(params![event_id], |row| {
            Ok(DossierDisclosureItem {
                file_id: row.get("file_id")?,
                file_name: row.get("file_name")?,
                relative_path: row.get("relative_path")?,
                blob_sha256: row.get("blob_sha256")?,
                destination: row.get("destination")?,
                file_size: row.get("file_size")?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(event)
}

/// 某个文件实例发出过哪些版本、发给过谁。
///
/// 这是 §12.4「分发集合」的数据源之一，也是"这个文件改过之后有没有重新发过"的答案。
pub fn list_disclosures_for_file(
    conn: &rusqlite::Connection,
    file_id: &str,
) -> anyhow::Result<Vec<DossierDisclosureEvent>> {
    list_disclosure_events(
        conn,
        &DossierDisclosureQuery {
            file_id: Some(file_id.to_string()),
            ..Default::default()
        },
    )
}

// ── 写入 ────────────────────────────────────────────────────────────────────

/// 一次导出完成时，把这次导出登记成一条披露事件。
///
/// 前置条件：导出批次已 `completed`。没完成就不该建事件——**没有交付就没有披露**，
/// 半新半旧的目录不等于"发出去了"。
///
/// `disclosure.recipient_kind` 为空时返回 None（不建事件）：猜一个收件方种类
/// 比不记更糟。调用方（导出引擎）据此在返回里说明"本次未登记披露事件，原因：未声明收件方"。
pub fn record_export_disclosure(
    conn: &rusqlite::Connection,
    export_id: &str,
    disclosure: &DossierDisclosure,
    actor: Option<&str>,
) -> anyhow::Result<Option<String>> {
    let kind = disclosure.recipient_kind.trim();
    let Some(event_type) = export_event_type_for(kind) else {
        return Ok(None);
    };
    let export = super::export::load_export(conn, export_id)?;
    let occurred_at = db::now_local();
    let event_id = db::new_id();

    let recipient = empty_to_none(&disclosure.recipient);
    let channel = empty_to_none(&disclosure.channel);
    let note = empty_to_none(&disclosure.note);
    let subject = match (&recipient, &note) {
        (Some(name), Some(note)) => format!("{name}｜{note}"),
        (Some(name), None) => name.clone(),
        (None, Some(note)) => note.clone(),
        (None, None) => format!("导出批次 {export_id}"),
    };

    let payload = serde_json::json!({
        "exportId": export_id,
        "specId": export.spec_id,
        "targetPath": export.target_path,
        "blobSetFingerprint": export.blob_set_fingerprint,
        "coverage": export.coverage_json,
    });

    conn.execute(
        "INSERT INTO dossier_process_events
           (id, type, export_id, recipient, recipient_kind, channel, occurred_at, actor,
            subject, payload_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            event_id,
            event_type,
            export_id,
            recipient,
            kind,
            channel,
            occurred_at,
            empty_to_none(actor.unwrap_or_default()),
            subject,
            payload.to_string(),
            db::now_local(),
        ],
    )?;

    // 逐项：只记**真的交付出去**的那些。排除项留在 manifest_json 里
    // （"当时主动排掉了什么"是导出批次的事实，不是披露事实）。
    // file_id 允许 NULL：清理文件实例后，"当时发出去的是这个哈希"仍然成立。
    let plan: Option<super::export::DossierExportPlan> =
        serde_json::from_value(export.manifest_json.clone()).ok();
    if let Some(plan) = plan {
        let mut statement = conn.prepare(
            "INSERT OR IGNORE INTO dossier_process_event_items
               (event_id, file_id, blob_sha256, destination, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for item in plan.items.iter().filter(|item| item.excluded_because.is_none()) {
            statement.execute(params![
                event_id,
                item.file_id,
                item.expected_sha256,
                item.destination,
                db::now_local(),
            ])?;
        }
    }
    Ok(Some(event_id))
}

/// 把"只有空白的字符串"归一成 None。空串在 SQL 里不等于 NULL，
/// 而界面要把"没人说过"和"说过是空的"区分开。
fn empty_to_none(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}
