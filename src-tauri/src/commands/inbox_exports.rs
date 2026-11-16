//! 多目标非终结「另存」（V2 规格 §5.3）。
//!
//! 一条收件项可以同时产出很多个目标：同一张截图进案件卷宗、进知识库、挂到一个
//! 任务上。而 `inbox_action_results` 的主键是 `inbox_item_id`——一张收据，
//! 第一次终结之后另一个动作就被拒。把它塞进去只有两条路：改主键（破坏既有命令
//! 与重试语义，规格明令禁止），或者悄悄覆盖旧收据（用户看不到之前那个目标）。
//! 所以另建 `inbox_exports`，**并且永远不写 `inbox_items.status`**。
//!
//! 三条不变量，改动前先读：
//!
//! 1. **非终态**。本文件任何路径都不得 UPDATE inbox_items.status。用户明确点
//!    「完成整理」才走 `confirm_inbox_action` / `file_inbox_item` 那条老路；
//!    已处理项照样可以再另存。
//! 2. **不可提交半个目标**。需要写文件的（知识资产、案件副本）先把 durable
//!    操作记录和受控副本做扎实，再在单事务里写业务数据 + 把回执推到
//!    `committed`。事务失败就补偿：删掉刚复制的文件、把 manifest 还原成
//!    改动前。绝不留一个"正文引用了一张不存在的图"的知识条目。
//! 3. **重试语义**。同一 operationId + 同一参数 → 原样返回已提交的回执；
//!    同一 operationId + 不同参数 → 明确冲突错误；失败（`failed`）→ 允许用
//!    同一 operationId 重跑。想再创建一个目标就换新 ID。

use super::run_blocking;
use crate::capture_assets::{self, CaptureAssetRecord};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

/// `error_code::err` 产出的是给前端的 `CAS-xxxx|人话` 字符串。anyhow 的
/// `From<String>` 没实现（`String` 不是 `StdError`），所以在 anyhow 链路里统一
/// 经这个函数包一层——既保住错误码前缀，又能 `?`。
fn coded(code: &str, message: impl Into<String>) -> anyhow::Error {
    anyhow::anyhow!(crate::error_code::err(code, message))
}

/// 另存目标。扁平结构而不是嵌套 enum：前端一个表单供四种目标共用，
/// Rust 侧用「哪些字段是 None」判断这个目标需要什么，比反序列化嵌套 enum
/// 之后的逐变体 match 更好校验，也不会因为前端多传一个字段就整份失败。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportTarget {
    /// knowledge / case / task / event
    pub kind: String,
    /// ── knowledge ──
    pub title: Option<String>,
    pub category: Option<String>,
    pub tags: Option<String>,
    /// ── case ──
    pub case_id: Option<String>,
    pub file_category: Option<String>,
    /// ── task ──
    pub task_name: Option<String>,
    pub due_date: Option<String>,
    pub due_time: Option<String>,
    /// ── event ──
    pub event_date: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub all_day: Option<bool>,
    pub location: Option<String>,
    pub notes: Option<String>,
    /// task / event 共用的关联案件（与 case 目标同一字段，省得前端记两个名字）
    pub related_case_id: Option<String>,
}

/// 一次另存的结果。`replayed=true` 表示这是同一 operationId 的重复调用，
/// 后端没有创建第二个目标——UI 应当显示"已保存过"而不是又弹一个成功。
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub receipt_id: String,
    pub target_kind: String,
    pub target_id: String,
    pub target_asset_id: Option<String>,
    /// 目标的人类可读名字（笔记标题 / 文件名 / 任务名 / 日程标题）。
    /// 从各自表里现取，不冗余存一份——存了就会和真实数据漂移。
    pub target_label: String,
    pub replayed: bool,
}

/// 一条另存回执。`list_inbox_exports` 让界面说清"这条收件项已经送到过哪里"。
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct InboxExportReceipt {
    pub receipt_id: String,
    pub inbox_item_id: String,
    pub target_kind: String,
    pub target_id: Option<String>,
    pub target_asset_id: Option<String>,
    pub target_label: Option<String>,
    /// 案件目标的落盘路径，供「打开」按钮用；其余目标为 None。
    pub target_path: Option<String>,
    pub state: String,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 收件项上我们要用的那一小列。不读整个 DTO：另存只需要知道它存在、
/// 叫什么、有没有资产。
struct SourceItem {
    title: String,
    content_text: String,
    source_path: Option<String>,
    asset_id: Option<String>,
}

/// 把 Inbox 收件项另存到一个目标。幂等键是 `operation_id`。
#[tauri::command]
pub async fn export_inbox_item(
    operation_id: String,
    inbox_item_id: String,
    target: ExportTarget,
) -> Result<ExportResult, String> {
    run_blocking(move || export_inner(&operation_id, &inbox_item_id, &target)).await
}

/// 列出某条收件项的所有另存回执（新的在前）。
#[tauri::command]
pub async fn list_inbox_exports(inbox_item_id: String) -> Result<Vec<InboxExportReceipt>, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        list_receipts(&conn, &inbox_item_id)
    })
    .await
}

/// 一个实体上挂着的资产。`missing_since` 非空时前端要显示"文件缺失"而不是裂图。
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EntityAssetLinkDto {
    pub asset_id: String,
    /// attachment（当前图）/ original（被标注的原图）
    pub role: String,
    pub media_type: String,
    pub original_name: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub byte_size: i64,
    pub missing_since: Option<String>,
    pub original_asset_id: Option<String>,
}

/// 任务/日程/案件文件/知识条目详情里的"附件（N）"。
///
/// 只回元数据，不回字节：前端要预览自己按 asset ID 调 `read_capture_asset`。
/// 把 base64 图像塞进列表响应会让"打开任务详情"这种轻操作变成几兆的 IPC。
#[tauri::command]
pub async fn list_entity_asset_links(
    entity_type: String,
    entity_id: String,
) -> Result<Vec<EntityAssetLinkDto>, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        let entity_type = normalize_entity_type(&entity_type)?;
        let mut stmt = conn.prepare(
            "SELECT a.id, l.role, a.media_type, a.original_name, a.width, a.height, a.byte_size,
                    a.missing_since, a.original_asset_id
             FROM entity_asset_links l JOIN capture_assets a ON a.id = l.asset_id
             WHERE l.entity_type = ?1 AND l.entity_id = ?2
             ORDER BY l.role, l.ordinal, l.id",
        )?;
        let rows = stmt.query_map(params![entity_type, entity_id], |r| {
            Ok(EntityAssetLinkDto {
                asset_id: r.get(0)?,
                role: r.get(1)?,
                media_type: r.get(2)?,
                original_name: r.get(3)?,
                width: r.get(4)?,
                height: r.get(5)?,
                byte_size: r.get(6)?,
                missing_since: r.get(7)?,
                original_asset_id: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .await
}

fn normalize_entity_type(entity_type: &str) -> anyhow::Result<&'static str> {
    match entity_type.trim() {
        "task" => Ok("task"),
        "event" => Ok("event"),
        "case_file" => Ok("case_file"),
        "knowledge_item" => Ok("knowledge_item"),
        "sticky_note" => Ok("sticky_note"),
        other => Err(coded(
            crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
            format!("不支持的实体类型：{other}"),
        )),
    }
}

// ============================================================
// 实现
// ============================================================

fn export_inner(operation_id: &str, inbox_item_id: &str, target: &ExportTarget) -> anyhow::Result<ExportResult> {
    capture_assets::validate_operation_id(operation_id)?;
    let kind = normalize_kind(&target.kind)?;
    validate_target(&kind, target)?;
    let fingerprint = params_fingerprint(target)?;

    let mut conn = crate::db::open_db()?;
    // 上次进程可能留下了未提交的捕获残留。放在最前面：回收逻辑自己会写库，
    // 而我们紧接着要在同一连接上开事务。
    capture_assets::recover_interrupted_captures(&conn)?;

    // ① 已提交 → 原样返回；已提交但参数不同 → 冲突。
    if let Some(existing) = load_committed_receipt(&conn, operation_id)? {
        if existing.1 != fingerprint {
            return Err(coded(
                crate::error_code::codes::INBOX_EXPORT_CONFLICT,
                format!(
                    "这个操作标识已经用于另存到{}（参数不同）。如果要再创建一个目标，请换一个新的操作标识",
                    existing.0
                ),
            ));
        }
        let label = target_label(&conn, &existing.0, existing.2.as_deref())?;
        return Ok(ExportResult {
            receipt_id: operation_id.to_owned(),
            target_kind: existing.0,
            target_id: existing.2.unwrap_or_default(),
            target_asset_id: existing.3,
            target_label: label,
            replayed: true,
        });
    }

    // ② durable 操作记录。此后任何一步失败都会在库里留下 `failed` + 原因，
    //    界面能说"上次没成功，可以重试"，而不是让用户以为从没发生过。
    upsert_preparing(&conn, operation_id, inbox_item_id, &kind, &fingerprint)?;

    let item = load_source_item(&conn, inbox_item_id)?;
    let asset = match item.asset_id.as_deref() {
        Some(asset_id) => Some(load_usable_asset(&conn, asset_id)?),
        None => None,
    };

    let outcome = match kind.as_str() {
        "knowledge" => export_knowledge(&mut conn, operation_id, inbox_item_id, target, &item, asset.as_ref()),
        "case" => export_case(&mut conn, operation_id, inbox_item_id, target, &item, asset.as_ref()),
        "task" => export_task(&mut conn, operation_id, inbox_item_id, target, &item, asset.as_ref()),
        "event" => export_event(&mut conn, operation_id, inbox_item_id, target, &item, asset.as_ref()),
        _ => unreachable!("normalize_kind 已收敛"),
    };

    match outcome {
        Ok(result) => Ok(result),
        Err(error) => {
            // ③ 失败保留可重试状态，并且**不动源项**。
            let _ = mark_failed(&conn, operation_id, &error.to_string());
            Err(error)
        }
    }
}

fn normalize_kind(kind: &str) -> anyhow::Result<String> {
    let normalized = kind.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "knowledge" | "case" | "task" | "event" => Ok(normalized),
        _ => Err(coded(
            crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
            format!("不支持的另存目标：{kind}（可用：knowledge / case / task / event）"),
        )),
    }
}

/// 取一个"非空才算有"的可选文本。
fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|value| !value.is_empty())
}

/// 各目标的必填字段。缺一项就明确报错，不猜默认值：
/// 任务的标题和日期需要表单确认（规格 §5.3 最后一条），缺了不能建。
fn validate_target(kind: &str, target: &ExportTarget) -> anyhow::Result<()> {
    match kind {
        "case" => {
            if present(&target.case_id).is_none() {
                return Err(coded(
                    crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
                    "请选择目标案件",
                ));
            }
        }
        "task" => {
            if present(&target.task_name).is_none() {
                return Err(coded(
                    crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
                    "请输入任务名称",
                ));
            }
        }
        "event" => {
            if present(&target.title).is_none() {
                return Err(coded(
                    crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
                    "请输入日程标题",
                ));
            }
            let date = present(&target.event_date).unwrap_or_default();
            if chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err() {
                return Err(coded(
                    crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
                    "请选择日程日期（YYYY-MM-DD）",
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// 参数指纹：只收有值的字段，键排序后序列化。
///
/// 为什么不能直接 `serde_json::to_string(target)`：结构体的 `Option::None`
/// 会序列化成 `null`，于是 `{"title":null}` 和 `{}` 变成两个不同指纹，
/// 同一次重试被误判成"参数冲突"——用户看到的是一句他无法理解的话。
/// 去掉 null 之后，前端以后给这个结构加可选字段也不会让老回执失效。
fn params_fingerprint(target: &ExportTarget) -> anyhow::Result<String> {
    let stripped = strip_nulls(serde_json::to_value(target)?);
    let map = stripped
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("另存参数不是对象"))?;
    let sorted: std::collections::BTreeMap<&str, &serde_json::Value> =
        map.iter().map(|(key, value)| (key.as_str(), value)).collect();
    Ok(serde_json::to_string(&sorted)?)
}

fn strip_nulls(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, strip_nulls(v)))
                .collect(),
        ),
        other => other,
    }
}

/// 给 `commands/sticky.rs` 复用：便签投递的参数指纹要和另存同一套去 null 口径，
/// 否则两边的"同一参数"判定会因为 null 字段的有无而随机不同。
pub fn strip_nulls_public(value: serde_json::Value) -> serde_json::Value {
    strip_nulls(value)
}

/// 给 `commands/sticky.rs` 复用：把资产挂到知识条目上。
/// sticky 侧不重复实现一遍"写 entity_asset_links"——两处实现必然漂移。
pub fn link_asset_public(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
    asset_id: &str,
) -> anyhow::Result<()> {
    link_asset(conn, entity_type, entity_id, asset_id, "attachment")
}

fn load_source_item(conn: &Connection, inbox_item_id: &str) -> anyhow::Result<SourceItem> {
    let row = conn
        .query_row(
            "SELECT COALESCE(i.title,''), COALESCE(i.content_text,''), i.source_path, m.asset_id
             FROM inbox_items i LEFT JOIN inbox_capture_meta m ON m.inbox_item_id = i.id
             WHERE i.id = ?1",
            params![inbox_item_id],
            |r| {
                Ok(SourceItem {
                    title: r.get(0)?,
                    content_text: r.get(1)?,
                    source_path: r.get(2)?,
                    asset_id: r.get(3)?,
                })
            },
        )
        .optional()?;
    row.ok_or_else(|| {
        coded(
            crate::error_code::codes::INBOX_NOT_FOUND,
            format!("收件项不存在：{inbox_item_id}"),
        )
    })
}

/// 资产缺失要单独说。`missing_since` 非空 = 文件登记过但现在不在盘上，
/// 这时候返回成功就是骗人。
fn load_usable_asset(conn: &Connection, asset_id: &str) -> anyhow::Result<CaptureAssetRecord> {
    let record = capture_assets::load_asset(conn, asset_id)?
        .ok_or_else(|| anyhow::anyhow!("收件项登记的捕获资产不存在：{asset_id}"))?;
    if record.missing_since.is_some() {
        anyhow::bail!("该收件项的资产文件已缺失，无法另存。请重新捕获后再试（原资产 {asset_id}）");
    }
    Ok(record)
}

// ── 回执读写 ────────────────────────────────────────────────

/// 一条已提交的回执：(目标类型, 参数指纹, 目标 ID, 目标资产 ID)。
type CommittedReceipt = (String, String, Option<String>, Option<String>);

fn load_committed_receipt(
    conn: &Connection,
    operation_id: &str,
) -> anyhow::Result<Option<CommittedReceipt>> {
    let row = conn
        .query_row(
            "SELECT target_kind, params_json, target_id, target_asset_id FROM inbox_exports
             WHERE operation_id = ?1 AND state = 'committed'",
            params![operation_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    Ok(row)
}

fn upsert_preparing(
    conn: &Connection,
    operation_id: &str,
    inbox_item_id: &str,
    kind: &str,
    fingerprint: &str,
) -> anyhow::Result<()> {
    let now = crate::db::now_local();
    conn.execute(
        "INSERT INTO inbox_exports(operation_id, inbox_item_id, target_kind, state, params_json, created_at, updated_at)
         VALUES(?1,?2,?3,'preparing',?4,?5,?5)
         ON CONFLICT(operation_id) DO UPDATE SET
           inbox_item_id = excluded.inbox_item_id,
           target_kind   = excluded.target_kind,
           state         = 'preparing',
           params_json   = excluded.params_json,
           error         = NULL,
           updated_at    = excluded.updated_at",
        params![operation_id, inbox_item_id, kind, fingerprint, now],
    )?;
    Ok(())
}

fn mark_committed(
    conn: &Connection,
    operation_id: &str,
    target_id: &str,
    target_asset_id: Option<&str>,
) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE inbox_exports SET state='committed', target_id=?2, target_asset_id=?3, error=NULL,
         updated_at=?4 WHERE operation_id=?1",
        params![operation_id, target_id, target_asset_id, crate::db::now_local()],
    )?;
    Ok(())
}

fn mark_failed(conn: &Connection, operation_id: &str, error: &str) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE inbox_exports SET state='failed', error=?2, updated_at=?3 WHERE operation_id=?1",
        params![operation_id, error, crate::db::now_local()],
    )?;
    Ok(())
}

fn list_receipts(conn: &Connection, inbox_item_id: &str) -> anyhow::Result<Vec<InboxExportReceipt>> {
    let mut stmt = conn.prepare(
        "SELECT e.operation_id, e.inbox_item_id, e.target_kind, e.target_id, e.target_asset_id,
                e.state, e.error, e.created_at, e.updated_at
         FROM inbox_exports e WHERE e.inbox_item_id = ?1
         ORDER BY e.created_at DESC, e.operation_id DESC",
    )?;
    let rows = stmt.query_map(params![inbox_item_id], |r| {
        Ok(InboxExportReceipt {
            receipt_id: r.get(0)?,
            inbox_item_id: r.get(1)?,
            target_kind: r.get(2)?,
            target_id: r.get(3)?,
            target_asset_id: r.get(4)?,
            target_label: None,
            target_path: None,
            state: r.get(5)?,
            error: r.get(6)?,
            created_at: r.get(7)?,
            updated_at: r.get(8)?,
        })
    })?;
    let mut receipts = Vec::new();
    for row in rows {
        let mut receipt = row?;
        receipt.target_label = Some(target_label(conn, &receipt.target_kind, receipt.target_id.as_deref())?);
        receipt.target_path = target_path(conn, &receipt.target_kind, receipt.target_id.as_deref())?;
        receipts.push(receipt);
    }
    Ok(receipts)
}

/// 目标名字现取，不存冗余列。存了就会漂移：用户在知识库里改了标题，
/// 回执上还写着旧的那一个，然后他按回执上的名字去找，找不到。
fn target_label(conn: &Connection, kind: &str, target_id: Option<&str>) -> anyhow::Result<String> {
    let Some(id) = target_id else {
        return Ok(String::new());
    };
    let label: Option<String> = match kind {
        "knowledge" => conn
            .query_row(
                "SELECT title FROM knowledge_items WHERE id=?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?,
        "case" => conn
            .query_row(
                "SELECT COALESCE(c.case_name,'') || ' · ' || COALESCE(f.file_name,'')
                 FROM case_files f LEFT JOIN cases c ON c.id = f.case_id WHERE f.id=?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?,
        "task" => conn
            .query_row("SELECT task_name FROM tasks WHERE id=?1", params![id], |r| r.get(0))
            .optional()?,
        "event" => conn
            .query_row(
                "SELECT title FROM calendar_events WHERE id=?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?,
        _ => None,
    };
    Ok(label.unwrap_or_default())
}

fn target_path(conn: &Connection, kind: &str, target_id: Option<&str>) -> anyhow::Result<Option<String>> {
    if kind != "case" {
        return Ok(None);
    }
    let Some(id) = target_id else {
        return Ok(None);
    };
    let path: Option<String> = conn
        .query_row(
            "SELECT file_path FROM case_files WHERE id=?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(path)
}

// ── 资产关联 ────────────────────────────────────────────────

/// 把一个资产挂到一个实体上。重复调用是 no-op（唯一索引）。
///
/// 反过来的删除语义刻意不对称：`asset_id` 有 ON DELETE CASCADE（删资产就该断链），
/// 而删实体只删自己那几行链接，**绝不删资产**——同一个资产可能被案件、知识、
/// 任务同时引用，删一个任务不能把别人手里的图一起弄没（规格 §5.3）。
fn link_asset(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
    asset_id: &str,
    role: &str,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO entity_asset_links(id, entity_type, entity_id, asset_id, role, ordinal, created_at)
         VALUES(?1,?2,?3,?4,?5,
           COALESCE((SELECT MAX(ordinal)+1 FROM entity_asset_links WHERE entity_type=?2 AND entity_id=?3), 0),
           ?6)
         ON CONFLICT DO NOTHING",
        params![crate::db::new_id(), entity_type, entity_id, asset_id, role, crate::db::now_local()],
    )?;
    Ok(())
}

/// 删除实体时断开它自己的资产链接。
///
/// 必须由各删除路径显式调用：`entity_asset_links.entity_id` 指向四张不同的表，
/// SQLite 没有多态外键，所以删任务/日程/知识/案件文件不会自动清理这里的行。
/// 不清理的后果不是"报错"而是"慢性不对"：详情页按 entity_id 反查附件，
/// 对着一个已经不在的任务号去查，查到一行悬空引用，UI 显示"附件(1)"，
/// 点开却什么也没有。
///
/// 只删链接，不碰 `capture_assets`——资产可能还被别的目标引用。
///
/// `pub` 而不是 `pub(crate)`：集成测试（tests/inbox_exports_test.rs）要直接验证
/// 删除路径真的断链了。它没有挂 tauri 命令属性，不会因此进 IPC 面——
/// 注意别在注释里写出那个属性的字面形式，`scripts/audit-ipc-contract.mjs`
/// 是按"属性后面 400 字符内的第一个 fn"识别的，会把这里误报成一个未注册命令。
pub fn unlink_entity(conn: &Connection, entity_type: &str, entity_id: &str) -> anyhow::Result<()> {
    conn.execute(
        "DELETE FROM entity_asset_links WHERE entity_type=?1 AND entity_id=?2",
        params![entity_type, entity_id],
    )?;
    Ok(())
}

/// 标注派生项与被标注原图的关系要留下来（规格 §5.3「保留原始及标注版本的关系」）。
/// 只挂当前那张的话，用户以后想看没画箭头的原版就找不到了。
fn link_asset_with_original(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
    asset: Option<&CaptureAssetRecord>,
) -> anyhow::Result<()> {
    let Some(asset) = asset else {
        return Ok(());
    };
    link_asset(conn, entity_type, entity_id, &asset.id, "attachment")?;
    if let Some(original) = asset.original_asset_id.as_deref() {
        if original != asset.id {
            link_asset(conn, entity_type, entity_id, original, "original")?;
        }
    }
    Ok(())
}

fn emit_exported(operation_id: &str, inbox_item_id: &str, kind: &str, target_id: &str) {
    if let Some(handle) = crate::get_app_handle() {
        // 只发 ID（规格 §5.3「事件发出只含 ID」）。数据库/资产是唯一真相，
        // 监听者按 ID 重新读取，不另建第二条记录，也不把图像塞进事件负载。
        let _ = tauri::Emitter::emit(
            handle,
            "inbox:exported",
            serde_json::json!({
                "operationId": operation_id,
                "inboxItemId": inbox_item_id,
                "targetKind": kind,
                "targetId": target_id,
            }),
        );
    }
}

// ── 知识 ───────────────────────────────────────────────────

/// 另存到知识：原始字节 → 真 PNG 派生图 → 该条目自己的 assets/ 与 manifest →
/// 正文插入 `assets/<sha>.png` → 写 `knowledge_items` + 回执。
///
/// 顺序不能换。反过来（先写 knowledge_items 再落图）会在转码失败时留下一条
/// 正文引用不存在图片的知识条目——用户点开看到的是一个裂图，而记录说"已保存"。
fn export_knowledge(
    conn: &mut rusqlite::Connection,
    operation_id: &str,
    inbox_item_id: &str,
    target: &ExportTarget,
    item: &SourceItem,
    asset: Option<&CaptureAssetRecord>,
) -> anyhow::Result<ExportResult> {
    use crate::document_pipeline::assets as knowledge_assets;

    // ① 原始字节 → 真 PNG。JPEG/HEIC 在这里被解码再编码，而不是改个扩展名：
    //    知识的 manifest 与 `assets::read` 只认 PNG 魔数，改名的 JPEG 会在
    //    读取时以 "checksum mismatch" 炸掉，而那时用户已经以为存好了。
    let png_bytes = match asset {
        Some(record) => {
            let bytes = capture_assets::read_asset_bytes(conn, &record.id)?;
            Some(capture_assets::derive_png(&bytes)?)
        }
        None => None,
    };

    let title = target
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let fallback = item.title.trim();
            if fallback.is_empty() {
                "收件项笔记".to_owned()
            } else {
                fallback.to_owned()
            }
        });
    let category = target
        .category
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("other")
        .to_owned();

    // ② 先分配目标 ID 并建产物目录。ID 由后端生成，前端给不了路径。
    let note_id = crate::db::new_id();
    let note_root = crate::commands::knowledge::knowledge_asset_root(&note_id)?;
    let mut manifest = if note_root.join(knowledge_assets::MANIFEST).exists() {
        knowledge_assets::load(&note_root)?
    } else {
        knowledge_assets::Manifest::default()
    };
    let known_before: std::collections::BTreeSet<String> = manifest.assets.keys().cloned().collect();

    // ③ 走 manifest API 落图 + 改写正文引用。externalize 是知识产物的唯一写入口，
    //    它自己做内容寻址、去重和 fsync；绕过它直接写文件会让 manifest 与磁盘不一致。
    let body = build_knowledge_markdown(item, asset, png_bytes.as_deref());
    let externalized = match knowledge_assets::externalize(&body, &note_root, &mut manifest) {
        Ok(markdown) => markdown,
        Err(error) => {
            // 目录刚建、还没有任何业务数据，直接连目录一起收掉，不留空壳。
            let _ = std::fs::remove_dir_all(&note_root);
            return Err(error);
        }
    };
    let added: Vec<String> = manifest
        .assets
        .keys()
        .filter(|id| !known_before.contains(id.as_str()))
        .cloned()
        .collect();
    let inserted_asset_id = added.first().cloned();
    if let Err(error) = knowledge_assets::save(&note_root, &manifest) {
        let _ = rollback_knowledge_assets(&note_root, &added);
        let _ = std::fs::remove_dir_all(&note_root);
        return Err(error);
    }
    // 落盘之后自己核对一遍：正文引用了不存在的图，就不能往下写 knowledge_items。
    if let Err(error) = knowledge_assets::validate_references(&externalized, &note_root, &manifest) {
        let _ = rollback_knowledge_assets(&note_root, &added);
        let _ = std::fs::remove_dir_all(&note_root);
        return Err(error);
    }

    // ④ 单事务：知识条目 + 资产关联 + 回执。
    let write = (|| -> anyhow::Result<()> {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let input = crate::commands::knowledge::CreateKnowledgeInput {
            block_type: "page".to_owned(),
            title: title.clone(),
            category: category.clone(),
            content: externalized.clone(),
            tags: target.tags.clone(),
            source_type: Some("inbox".to_owned()),
            source_id: Some(inbox_item_id.to_owned()),
            linked_case_id: None,
            law_name: None,
            article_no: None,
            effective_date: None,
            status: "current".to_owned(),
            parent_id: None,
        };
        crate::commands::knowledge::create_knowledge_in_transaction_with_id(&tx, &note_id, input)?;
        link_asset_with_original(&tx, "knowledge_item", &note_id, asset)?;
        mark_committed(&tx, operation_id, &note_id, inserted_asset_id.as_deref())?;
        tx.commit()?;
        Ok(())
    })();
    if let Err(error) = write {
        // 补偿：把 manifest 还原成改动前、删掉刚写的资产文件。
        // 做不到就连目录一起不要，并明确告诉用户要人工看一眼——
        // 绝不能留一个"引用了不存在图片"的知识条目，也不能假装成功。
        let _ = rollback_knowledge_assets(&note_root, &added);
        let _ = std::fs::remove_dir_all(&note_root);
        return Err(coded(
            crate::error_code::codes::INBOX_EXPORT_COMPENSATION_FAILED,
            format!("知识条目写入失败，已撤销本次资产副本：{error}"),
        ));
    }

    emit_exported(operation_id, inbox_item_id, "knowledge", &note_id);
    Ok(ExportResult {
        receipt_id: operation_id.to_owned(),
        target_kind: "knowledge".to_owned(),
        target_id: note_id,
        target_asset_id: inserted_asset_id,
        target_label: title,
        replayed: false,
    })
}

/// 笔记正文：来源说明 + 图片。来源说明写成人能看的两行，
/// 因为它就是用户以后在知识库里判断"这图哪来的"的唯一线索。
fn build_knowledge_markdown(
    item: &SourceItem,
    asset: Option<&CaptureAssetRecord>,
    png_bytes: Option<&[u8]>,
) -> String {
    use base64::Engine;
    let mut out = String::new();
    if !item.title.trim().is_empty() {
        out.push_str(&format!("## {}\n\n", item.title.trim()));
    }
    out.push_str("> 来源：Inbox 收件项\n");
    if let Some(record) = asset {
        out.push_str(&format!(
            "> 原始资产：`{}`（{}，{} 字节）\n",
            record.id, record.media_type, record.byte_size
        ));
        if let Some(original) = record.original_asset_id.as_deref() {
            out.push_str(&format!("> 标注原图：`{original}`\n"));
        }
    }
    out.push('\n');
    if let Some(bytes) = png_bytes {
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        out.push_str(&format!("![截图](data:image/png;base64,{encoded})\n"));
    }
    let text = item.content_text.trim();
    if !text.is_empty() {
        out.push_str("\n<details>\n<summary>收件原文</summary>\n\n");
        out.push_str(text);
        out.push_str("\n\n</details>\n");
    }
    out
}

/// 撤销 externalize 新写进来的资产文件。已经存在的同名文件不动——
/// 内容寻址下同名即同内容，删了会影响别的条目。
fn rollback_knowledge_assets(root: &std::path::Path, added: &[String]) -> anyhow::Result<()> {
    for id in added {
        let path = root.join("assets").join(id);
        if path.is_file() {
            std::fs::remove_file(&path).ok();
        }
    }
    Ok(())
}

// ── 案件 ───────────────────────────────────────────────────

/// 另存到案件：确认原件**实际复制**进案卷目录并注册 `case_files`。
///
/// 与 `file_inbox_item` 的差别只有两点，都是规格 §5.3 明确要求的：
///   · 不写 `inbox_items.status`（非终态）；
///   · **不自动排队 OCR**。归卷和"选联网引擎上传"是两件事，简单归卷就上传
///     截图等于在用户不知情时把图像发到外部服务。要 OCR 用户自己去案件文件上点。
fn export_case(
    conn: &mut rusqlite::Connection,
    operation_id: &str,
    inbox_item_id: &str,
    target: &ExportTarget,
    item: &SourceItem,
    asset: Option<&CaptureAssetRecord>,
) -> anyhow::Result<ExportResult> {
    let case_id = target
        .case_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            coded(
                crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
                "请选择目标案件",
            )
        })?
        .to_owned();
    let category =
        crate::commands::inbox::normalize_case_file_category(target.file_category.as_deref().unwrap_or("other"));

    // 有资产就从资产读（它在 Casy 管理根内，只读）；没有资产退回源文件路径。
    let source = match asset {
        Some(record) => capture_assets::asset_absolute_path(&record.relative_path),
        None => {
            let path = item
                .source_path
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!("这条收件项没有可归档的文件（既无捕获资产也无源文件路径）")
                })?;
            let path = std::path::PathBuf::from(path);
            anyhow::ensure!(path.is_file(), "源文件不存在，无法归档：{}", path.display());
            path
        }
    };

    let case = crate::db::cases::get_case(conn, &case_id).map_err(|_| {
        coded(
            crate::error_code::codes::CASE_NOT_FOUND,
            format!("案件不存在：{case_id}"),
        )
    })?;

    // file_to_case 自己做 staging + fsync + 哈希比对 + persist_noclobber，
    // 与既有归卷完全同一条路（同名会自动加序号，不会覆盖已有卷宗文件）。
    let copied = crate::files::file_to_case(&source, &case, category)
        .map_err(|error| anyhow::anyhow!("复制到案卷失败，未登记案件文件：{error}"))?;
    // 复制完再对一次哈希：file_to_case 内部比的是"复制期间原文件有没有变"，
    // 这里比的是"复制结果是不是就是登记过的那个资产"。资产被换掉要能发现。
    if let Some(record) = asset {
        let expected = capture_assets::sha256_hex(&std::fs::read(&copied)?);
        anyhow::ensure!(
            expected == record.sha256,
            "复制结果与资产登记哈希不一致，已撤销并拒绝登记（原资产 {}）",
            record.id
        );
    }

    let write = (|| -> anyhow::Result<String> {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let file_id =
            crate::commands::inbox::register_inbox_case_file(&tx, &case_id, &copied, category, inbox_item_id)?;
        link_asset_with_original(&tx, "case_file", &file_id, asset)?;
        mark_committed(&tx, operation_id, &file_id, asset.map(|record| record.id.as_str()))?;
        tx.commit()?;
        Ok(file_id)
    })();
    let file_id = match write {
        Ok(file_id) => file_id,
        Err(error) => {
            // DB 没写成，但文件已经落进案卷目录了。留着就是一个没人引用的孤儿文件，
            // 用户下次整理案卷时会看到一个说不清来源的图。删掉。
            let _ = std::fs::remove_file(&copied);
            return Err(error);
        }
    };

    emit_exported(operation_id, inbox_item_id, "case", &file_id);
    let label = target_label(conn, "case", Some(&file_id))?;
    Ok(ExportResult {
        receipt_id: operation_id.to_owned(),
        target_kind: "case".to_owned(),
        target_id: file_id,
        target_asset_id: asset.map(|record| record.id.clone()),
        target_label: label,
        replayed: false,
    })
}

// ── 任务 ───────────────────────────────────────────────────

/// 另存到任务：真实创建任务 + 真实附件关联。
///
/// "只保存 inboxSourceId 或文字不算完成"（规格 §5.3）：用户要能在任务详情里
/// 点开那张图。所以附件走 `entity_asset_links`，不是塞一行文本。
fn export_task(
    conn: &mut rusqlite::Connection,
    operation_id: &str,
    inbox_item_id: &str,
    target: &ExportTarget,
    item: &SourceItem,
    asset: Option<&CaptureAssetRecord>,
) -> anyhow::Result<ExportResult> {
    let task_name = target
        .task_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            coded(
                crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
                "请输入任务名称",
            )
        })?
        .to_owned();
    let case_id = target
        .case_id
        .as_deref()
        .or(target.related_case_id.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);

    let mut data = serde_json::json!({
        "taskName": task_name,
        // 没有显式备注时把收件原文带进任务描述：用户在任务详情里能看到
        // 这条任务是"因为看到什么"才建的，不用回 Inbox 翻。
        "description": target
            .notes
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| item.content_text.trim().to_owned()),
        "priority": "normal",
        "startBucket": "anytime",
        "inboxSourceId": inbox_item_id,
    });
    if let Some(due) = target.due_date.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        data["dueDate"] = serde_json::json!(due);
    }
    if let Some(time) = target.due_time.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        data["dueTime"] = serde_json::json!(time);
    }
    if let Some(case) = &case_id {
        data["caseId"] = serde_json::json!(case);
    }

    let write = (|| -> anyhow::Result<String> {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let created = super::tasks::create_task_in_transaction(&tx, data)?;
        let task_id = created
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("任务创建结果缺少 ID"))?
            .to_owned();
        link_asset_with_original(&tx, "task", &task_id, asset)?;
        mark_committed(&tx, operation_id, &task_id, asset.map(|record| record.id.as_str()))?;
        tx.commit()?;
        Ok(task_id)
    })();
    let task_id = write?;

    emit_exported(operation_id, inbox_item_id, "task", &task_id);
    let label = target_label(conn, "task", Some(&task_id))?;
    Ok(ExportResult {
        receipt_id: operation_id.to_owned(),
        target_kind: "task".to_owned(),
        target_id: task_id,
        target_asset_id: asset.map(|record| record.id.clone()),
        target_label: label,
        replayed: false,
    })
}

// ── 日程 ───────────────────────────────────────────────────

fn export_event(
    conn: &mut rusqlite::Connection,
    operation_id: &str,
    inbox_item_id: &str,
    target: &ExportTarget,
    item: &SourceItem,
    asset: Option<&CaptureAssetRecord>,
) -> anyhow::Result<ExportResult> {
    let title = target
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            coded(
                crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
                "请输入日程标题",
            )
        })?
        .to_owned();
    let event_date = target
        .event_date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            coded(
                crate::error_code::codes::INBOX_EXPORT_TARGET_INVALID,
                "请选择日程日期",
            )
        })?
        .to_owned();
    let case_id = target
        .case_id
        .as_deref()
        .or(target.related_case_id.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);

    let mut data = serde_json::json!({
        "title": title,
        "eventDate": event_date,
        "location": target.location.clone(),
        "notes": target.notes.clone(),
    });
    if let Some(start) = target.start_time.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        data["startTime"] = serde_json::json!(start);
    }
    if let Some(end) = target.end_time.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        data["endTime"] = serde_json::json!(end);
    }
    if let Some(case) = &case_id {
        data["caseId"] = serde_json::json!(case);
    }
    let all_day = target.all_day.unwrap_or(data["startTime"].is_null());
    data["allDay"] = serde_json::json!(all_day);
    if all_day {
        data["startTime"] = serde_json::Value::Null;
        data["endTime"] = serde_json::Value::Null;
    }
    // 描述里带上来源说明，让日程详情里能看出这不是手输的。
    let source_note = format!("（来自 Inbox 收件项 {inbox_item_id}）");
    if let Some(notes) = target.notes.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        data["notes"] = serde_json::json!(format!("{notes} {source_note}"));
    } else if !item.title.trim().is_empty() {
        data["notes"] = serde_json::json!(format!("{} {}", item.title.trim(), source_note));
    }

    let write = (|| -> anyhow::Result<String> {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let event = super::calendar_events::create_event_in_transaction(&tx, data)?;
        link_asset_with_original(&tx, "event", &event.id, asset)?;
        mark_committed(&tx, operation_id, &event.id, asset.map(|record| record.id.as_str()))?;
        tx.commit()?;
        Ok(event.id)
    })();
    let event_id = write?;

    emit_exported(operation_id, inbox_item_id, "event", &event_id);
    let label = target_label(conn, "event", Some(&event_id))?;
    Ok(ExportResult {
        receipt_id: operation_id.to_owned(),
        target_kind: "event".to_owned(),
        target_id: event_id,
        target_asset_id: asset.map(|record| record.id.clone()),
        target_label: label,
        replayed: false,
    })
}
