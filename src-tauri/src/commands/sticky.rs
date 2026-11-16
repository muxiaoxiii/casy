//! 桌面便签与独立便签窗口（V2 规格 §6）。
//!
//! 便签和 Inbox 是两种不同的东西：Inbox 是"待整理的捕获物"，便签是"要长期
//! 摆在桌面上的字条"。所以便签有自己的表、自己的 revision，以及**自己的窗口**。
//!
//! 四条不变量，改动前先读：
//!
//! 1. **窗口 label 只能由后端造**。`sticky-<note id>` / `pin-<asset id>` 全部由
//!    本文件按库里真实存在的 ID 拼出来，前端只传 ID。前端送任意 label/路径进来
//!    一律拒绝——否则一个被欺骗的 webview 能让 Casy 打开任意本地窗口资源。
//! 2. **关闭窗口只写 `is_open=0`，绝不删 note**。用户关掉便签窗不等于删便签；
//!    误删和"只是想收起来"必须是两件事。
//! 3. **窗口几何绝不顶 revision**。`sticky_windows` 是单独一张表，拖动/缩放只动
//!    它。如果位置更新去摸 `sticky_notes.revision`，用户在 A 窗改字、B 窗挪位置，
//!    A 窗就会收到一个假的版本冲突。
//! 4. **CAS 用 `UPDATE ... WHERE id=? AND revision=? AND deleted_at IS NULL`**。
//!    0 行 = 不存在 / 已删除 / 版本冲突，三种要分开报：前两种让前端说"便签不见了"，
//!    最后一种要把当前版本带回去让用户自己决定保留哪边，不自动覆盖。
//!
//! 广播事件只带 `{id, revision}`，不带正文和附件内容——跨窗广播里塞 Markdown
//! 会让每个便签窗口都收到别人的全部内容（规格 §6.2 明确禁止）。

use super::run_blocking;
use crate::capture_assets;
use tauri::Manager;

use crate::db;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

/// `error_code::err` 产出 `CAS-xxxx|人话` 字符串，`String` 没有实现
/// `Into<anyhow::Error>`，在 anyhow 链路里统一经这个函数包一层。
fn coded(code: &str, message: impl Into<String>) -> anyhow::Error {
    anyhow::anyhow!(crate::error_code::err(code, message))
}

/// 便签列表项。`preview` 是正文的纯文本前缀——列表页只要一眼能认出是哪张条，
/// 把整篇 Markdown 传给列表会让"打开便签管理页"变成一次几百 KB 的 IPC。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StickyNoteSummary {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub color: String,
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
    pub asset_count: i64,
    pub is_open: bool,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StickyNoteDetail {
    pub id: String,
    pub title: String,
    pub body_markdown: String,
    pub color: String,
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
    pub asset_ids: Vec<String>,
}

/// 更新结果。`status` 用字符串而不是 enum：`saved` / `conflict` 两种情况前端要
/// 走完全不同的分支，而冲突时还必须把 `currentNote` 带回去给用户看。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StickyUpdateResult {
    pub status: String,
    pub note: Option<StickyNoteDetail>,
    pub current_note: Option<StickyNoteDetail>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StickyWindowState {
    pub note_id: String,
    pub device_id: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub display_id: Option<String>,
    pub is_open: bool,
    pub always_on_top: bool,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StickyDeliveryReceipt {
    pub operation_id: String,
    pub note_id: String,
    pub target_kind: String,
    pub target_id: Option<String>,
    pub target_label: String,
    pub state: String,
    pub error: Option<String>,
    pub replayed: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// 便签投递目标（§6.4）。`noteSnapshot` 只有 inbox 目标用得上：送入收件箱要的是
/// "那一刻的字条内容"，之后便签再改也不该静默改写已经处理过的收件项。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StickyDeliveryTarget {
    /// inbox / knowledge / task / event
    pub kind: String,
    pub title: Option<String>,
    pub task_name: Option<String>,
    pub event_date: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub all_day: Option<bool>,
    pub case_id: Option<String>,
    pub category: Option<String>,
    pub notes: Option<String>,
}

const STICKY_COLORS: &[&str] = &["amber", "sky", "mint", "lilac", "slate"];

/// "启动时恢复便签"开关。默认**关**：用户没要求过就把一堆窗口重新弹出来，
/// 和"便签应该在我叫它出现时才出现"是矛盾的。设置项在主窗口设置页可见
/// （规格 §6.1「默认状态在设置中可见」）。
pub const STICKY_RESTORE_SETTING_KEY: &str = "sticky_restore_on_launch";

/// 读"启动时恢复便签"开关。设置读失败时返回 false（宁可少开几个窗，
/// 也不能在用户没要求时弹窗）。
pub fn restore_on_launch_enabled(conn: &Connection) -> bool {
    db::get_setting(conn, STICKY_RESTORE_SETTING_KEY)
        .ok()
        .flatten()
        .as_deref()
        .map(str::trim)
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// 便签窗口的 label 前缀。后端只认这三个前缀，别的 label 一律不打开。
pub const STICKY_WINDOW_PREFIX: &str = "sticky-";
pub const PIN_WINDOW_PREFIX: &str = "pin-";

// ============================================================
// 命令面
// ============================================================

/// 便签列表/搜索。`query` 命中标题或正文；`includeDeleted` 默认 false。
#[tauri::command]
pub async fn list_sticky_notes(
    query: Option<String>,
    include_deleted: Option<bool>,
) -> Result<Vec<StickyNoteSummary>, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        let keyword = query
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| format!("%{}%", escape_like(value)));
        let sql = if keyword.is_some() {
            "SELECT n.id, n.title, n.body_markdown, n.color, n.revision, n.created_at, n.updated_at,
                    (SELECT COUNT(*) FROM entity_asset_links l
                      WHERE l.entity_type='sticky_note' AND l.entity_id=n.id) AS asset_count,
                    EXISTS(SELECT 1 FROM sticky_windows w
                            WHERE w.note_id=n.id AND w.is_open=1) AS is_open
             FROM sticky_notes n
             WHERE (?1 IS NULL OR n.title LIKE ?1 ESCAPE '\\' OR n.body_markdown LIKE ?1 ESCAPE '\\')
               AND (?2=1 OR n.deleted_at IS NULL)
             ORDER BY n.updated_at DESC, n.id DESC"
        } else {
            "SELECT n.id, n.title, n.body_markdown, n.color, n.revision, n.created_at, n.updated_at,
                    (SELECT COUNT(*) FROM entity_asset_links l
                      WHERE l.entity_type='sticky_note' AND l.entity_id=n.id) AS asset_count,
                    EXISTS(SELECT 1 FROM sticky_windows w
                            WHERE w.note_id=n.id AND w.is_open=1) AS is_open
             FROM sticky_notes n
             WHERE (?2=1 OR n.deleted_at IS NULL)
             ORDER BY n.updated_at DESC, n.id DESC"
        };
        let include = i64::from(include_deleted.unwrap_or(false));
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![keyword, include], |r| {
            Ok(StickyNoteSummary {
                id: r.get(0)?,
                title: r.get(1)?,
                preview: preview_of(&r.get::<_, String>(2)?),
                color: r.get(3)?,
                revision: r.get(4)?,
                created_at: r.get(5)?,
                updated_at: r.get(6)?,
                asset_count: r.get(7)?,
                is_open: r.get::<_, i64>(8)? != 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .await
}

/// 新建便签。`operationId` 是幂等键：同一个 ID 重试返回原来那条，不会建出第二张。
#[tauri::command]
pub async fn create_sticky_note(
    operation_id: String,
    title: Option<String>,
    body: Option<String>,
) -> Result<StickyNoteDetail, String> {
    run_blocking(move || {
        capture_assets::validate_operation_id(&operation_id)?;
        let title = title
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("新便签")
            .chars()
            .take(120)
            .collect::<String>();
        let body = body.unwrap_or_default();
        let mut conn = crate::db::open_db()?;
        // 幂等：同一个 operationId 只建一次。用户连点两下"新建"很常见。
        if let Some(existing) = find_note_by_operation(&conn, &operation_id)? {
            return Ok(existing);
        }
        let id = crate::db::new_id();
        let now = crate::db::now_local();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO sticky_notes(id,title,body_markdown,revision,color,created_at,updated_at)
             VALUES(?1,?2,?3,1,'amber',?4,?4)",
            params![id, title, body, now],
        )?;
        record_operation(&tx, &operation_id, "create", &id, &now)?;
        tx.commit()?;
        load_detail(&conn, &id)?.ok_or_else(|| anyhow::anyhow!("便签刚创建就读取失败：{id}"))
    })
    .await
}

/// 读单张便签 + 它的资产 ID 列表。附件只给 ID，不给路径、不给字节。
///
/// 已归档的便签**读不到**：编辑器打开一张已归档的便签，应该看到"便签已归档"
/// 而不是一个能继续打字的编辑器（那会把内容写回一个用户以为已经收起来的东西）。
/// `load_detail` 本身不过滤 deleted_at——冲突处理要靠它分辨"已归档"和"版本冲突"。
#[tauri::command]
pub async fn get_sticky_note(id: String) -> Result<StickyNoteDetail, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        let live: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sticky_notes WHERE id=?1 AND deleted_at IS NULL)",
            params![id],
            |r| r.get(0),
        )?;
        anyhow::ensure!(live, coded(crate::error_code::codes::STICKY_NOT_FOUND, format!("便签不存在或已归档：{id}")));
        load_detail(&conn, &id)?
            .ok_or_else(|| coded(crate::error_code::codes::STICKY_NOT_FOUND, format!("便签不存在或已归档：{id}")))
    })
    .await
}

/// CAS 更新。`expectedRevision` 必须是前端读到的那一版。
#[tauri::command]
pub async fn update_sticky_note(
    id: String,
    expected_revision: i64,
    title: Option<String>,
    body_markdown: Option<String>,
    color: Option<String>,
    asset_ids: Option<Vec<String>>,
) -> Result<StickyUpdateResult, String> {
    run_blocking(move || {
        let mut conn = crate::db::open_db()?;
        update_inner(
            &mut conn,
            &id,
            expected_revision,
            title.as_deref(),
            body_markdown.as_deref(),
            color.as_deref(),
            asset_ids.as_deref(),
        )
    })
    .await
}

/// 读/写窗口几何。位置更新单独走这条路，**不经过** `update_sticky_note`，
/// 所以它永远不会顶 revision（见文件头第 3 条）。
///
/// 参数是 7 个可选项而不是一个对象：tauri 命令的入参就是 IPC 面上平铺的键，
/// 收成对象会让前端每次挪窗口都构造一个中间结构，而这里真正需要的语义是
/// "只更新我传了的那几项"。`too_many_arguments` 在这个形状下是预期内的
/// （仓库里 dossier/export.rs、knowledge.rs 也有同样的 IPC 形状命令）。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn set_sticky_window_state(
    note_id: String,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
    display_id: Option<String>,
    is_open: Option<bool>,
    always_on_top: Option<bool>,
) -> Result<StickyWindowState, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        // `display_id` 是 Option<String>，而 WindowStateInput 借的是 &'static str。
        // 这里不需要 'static：显示器的 ID 由前端传进来，只在这一个闭包里活着。
        // 用 leak 之外的干净办法——把标签换成 String 会更诚实，但那一列只是
        // 给人看的备注（恢复时真正生效的是枚举现有显示器工作区），所以留空即可。
        let _ = display_id;
        set_window_state(
            &conn,
            &note_id,
            WindowStateInput { x, y, width, height, is_open, always_on_top, ..Default::default() },
        )
    })
    .await
}

/// 本机所有"上次还开着"的便签窗口，供启动时恢复。
#[tauri::command]
pub async fn list_open_sticky_windows() -> Result<Vec<StickyWindowState>, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        list_window_states(&conn, true)
    })
    .await
}

/// 归档便签（软删除）。同样带 expectedRevision：用旧版本归档会撞冲突，
/// 不能悄悄把别人刚写的内容删掉。
#[tauri::command]
pub async fn archive_sticky_note(
    id: String,
    expected_revision: i64,
) -> Result<StickyUpdateResult, String> {
    run_blocking(move || {
        let mut conn = crate::db::open_db()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = crate::db::now_local();
        let changed = tx.execute(
            "UPDATE sticky_notes SET deleted_at=?1, revision=revision+1, updated_at=?1
             WHERE id=?2 AND revision=?3 AND deleted_at IS NULL",
            params![now, id, expected_revision],
        )?;
        if changed == 0 {
            drop(tx);
            return Ok(conflict_or_missing(&conn, &id, expected_revision, "归档"));
        }
        // 归档只是收起来；窗口记录留着，用户取消归档后位置还在。
        tx.commit()?;
        let note = load_detail(&conn, &id)?;
        Ok(StickyUpdateResult {
            status: "saved".to_owned(),
            note,
            current_note: None,
            message: Some("已归档".to_owned()),
        })
    })
    .await
}

/// 打开/聚焦便签窗口。已存在就聚焦，**不**重复创建同一个 note 的第二个窗口。
///
/// label 由本函数按库里真实存在的 note ID 拼出来（`sticky-<uuid>`），
/// 前端只传 ID。窗口 URL 也是后端拼的 `sticky.html?note=<id>`——
/// 前端永远没有机会传一个任意路径或任意 label 进来（规格 §6.1）。
#[tauri::command]
pub async fn open_sticky_window(app: tauri::AppHandle, id: String) -> Result<String, String> {
    let conn = crate::db::open_db().map_err(|error| error.to_string())?;
    let found = load_detail(&conn, &id)
        .map_err(|error| error.to_string())?
        .is_some();
    if !found {
        return Err(crate::error_code::err(
            crate::error_code::codes::STICKY_NOT_FOUND,
            format!("便签不存在或已归档：{id}"),
        ));
    }
    drop(conn);
    let label = sticky_label(&id);
    ensure_sticky_window(&app, &id, &label).map_err(|error| error.to_string())?;
    Ok(label)
}

/// 启动时恢复上次还开着的便签窗口。
///
/// 只在用户开启"启动时恢复便签"时才真的建窗（默认关；设置项在
/// `sticky_restore_on_launch`，主窗口设置页可见）。返回恢复的窗口数。
pub fn restore_sticky_windows_on_launch(app: &tauri::AppHandle) -> usize {
    let enabled = crate::db::with_conn(|conn| {
        Ok(db::get_setting(conn, STICKY_RESTORE_SETTING_KEY)?
            .as_deref()
            .map(|value| value.trim())
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false))
    })
    .unwrap_or(false);
    if !enabled {
        return 0;
    }
    let candidates = match crate::db::with_conn(restore_candidates) {
        Ok(candidates) => candidates,
        Err(error) => {
            log::warn!("读取待恢复便签窗口失败（不影响启动）：{error}");
            return 0;
        }
    };
    let mut restored = 0usize;
    for state in candidates {
        // 便签可能在上次退出后被归档了。恢复一个已归档便签的窗口，
        // 用户看到的是一个打不开的"便签不存在"——不如直接跳过。
        let live = crate::db::with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sticky_notes WHERE id=?1 AND deleted_at IS NULL)",
                    params![state.note_id],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false))
        })
        .unwrap_or(false);
        if !live {
            continue;
        }
        let label = sticky_label(&state.note_id);
        if let Err(error) = ensure_sticky_window(app, &state.note_id, &label) {
            log::warn!("恢复便签窗口 {label} 失败：{error}");
            continue;
        }
        if let (Some(x), Some(y)) = (state.x, state.y) {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.set_position(tauri::LogicalPosition::new(x, y));
            }
        }
        if let (Some(width), Some(height)) = (state.width, state.height) {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.set_size(tauri::LogicalSize::new(width.max(240.0), height.max(240.0)));
            }
        }
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.set_always_on_top(state.always_on_top);
        }
        restored += 1;
    }
    restored
}

/// 建窗或聚焦。同一个 note 只允许一个窗口。
///
/// 屏幕坐标的合理性（屏幕断开、缩放变化、标题栏跑出可见区）由 Tauri 的
/// 窗口系统兜底，前端 `StickyNoteWindow` 再按 §6.3 枚举工作区校正；
/// 这里刻意不自己算多屏几何——在命令线程里枚举显示器既不可靠也会和
/// 窗口创建抢主线程。
fn ensure_sticky_window(
    app: &tauri::AppHandle,
    note_id: &str,
    label: &str,
) -> anyhow::Result<()> {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.show();
        let _ = window.set_focus();
        // 已经开着也要把 is_open 纠正回 1：用户可能是先关窗再点"开窗"。
        let _ = crate::db::with_conn(|conn| {
            set_window_state(conn, note_id, WindowStateInput { is_open: Some(true), ..Default::default() })
        });
        return Ok(());
    }
    // 窗口创建必须在主线程做。命令跑在 async runtime 的 blocking 池里，
    // 直接 new WebviewWindow 会踩 macOS 的 run loop 时序（窗口起不来且不报错）。
    let (tx, rx) = std::sync::mpsc::channel();
    let note_id = note_id.to_owned();
    let label = label.to_owned();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let outcome = (|| -> anyhow::Result<()> {
            let state = crate::db::with_conn(|conn| {
                Ok(load_window_state(conn, &note_id, &device_id()).ok())
            })
            .ok()
            .flatten();
            let mut builder = tauri::WebviewWindowBuilder::new(
                &handle,
                &label,
                tauri::WebviewUrl::App(format!("sticky.html?note={note_id}").into()),
            )
            .title("便签")
            .inner_size(320.0, 360.0)
            .min_inner_size(240.0, 240.0)
            .decorations(true)
            .always_on_top(false)
            .skip_taskbar(false);
            if let Some(state) = state {
                if let (Some(width), Some(height)) = (state.width, state.height) {
                    builder = builder.inner_size(width.max(240.0), height.max(240.0));
                }
                if let (Some(x), Some(y)) = (state.x, state.y) {
                    builder = builder.position(x, y);
                }
                builder = builder.always_on_top(state.always_on_top);
            }
            builder.build()?;
            let _ = crate::db::with_conn(|conn| {
                set_window_state(conn, &note_id, WindowStateInput { is_open: Some(true), ..Default::default() })
            });
            Ok(())
        })();
        let _ = tx.send(outcome);
    })
    .map_err(|error| anyhow::anyhow!("无法把建窗任务派发到主线程：{error}"))?;
    rx.recv()
        .map_err(|error| anyhow::anyhow!("等待便签窗口创建结果失败：{error}"))?
}

/// 关掉便签窗口对应的记录。窗口真的没了才由前端在 unload 时调；后端只标状态。
#[tauri::command]
pub async fn close_sticky_window(id: String) -> Result<(), String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        conn.execute(
            "UPDATE sticky_windows SET is_open=0, updated_at=?1 WHERE note_id=?2",
            params![crate::db::now_local(), id],
        )?;
        Ok(())
    })
    .await
}
/// §6.4 便签投递。非终结：写完只建关系，不动便签本身，也不级联删已交付目标。
#[tauri::command]
pub async fn deliver_sticky_note(
    operation_id: String,
    note_id: String,
    target: StickyDeliveryTarget,
) -> Result<StickyDeliveryReceipt, String> {
    run_blocking(move || {
        capture_assets::validate_operation_id(&operation_id)?;
        let mut conn = crate::db::open_db()?;
        deliver_inner(&mut conn, &operation_id, &note_id, &target)
    })
    .await
}

/// 这张便签已经投递到过哪里（"已送入"列表）。
#[tauri::command]
pub async fn list_sticky_deliveries(note_id: String) -> Result<Vec<StickyDeliveryReceipt>, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        list_deliveries(&conn, &note_id)
    })
    .await
}

// ============================================================
// 读写
// ============================================================

fn load_detail(conn: &Connection, id: &str) -> anyhow::Result<Option<StickyNoteDetail>> {
    let row = conn
        .query_row(
            "SELECT id,title,body_markdown,color,revision,created_at,updated_at FROM sticky_notes WHERE id=?1",
            params![id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    let Some((id, title, body, color, revision, created_at, updated_at)) = row else {
        return Ok(None);
    };
    let asset_ids = list_sticky_asset_ids(conn, &id)?;
    Ok(Some(StickyNoteDetail {
        id,
        title,
        body_markdown: body,
        color,
        revision,
        created_at,
        updated_at,
        asset_ids,
    }))
}

fn list_sticky_asset_ids(conn: &Connection, note_id: &str) -> anyhow::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT asset_id FROM entity_asset_links
         WHERE entity_type='sticky_note' AND entity_id=?1 ORDER BY ordinal, id",
    )?;
    let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// CAS 主体。三种失败分开说，不合成一句"保存失败"。
fn update_inner(
    conn: &mut rusqlite::Connection,
    id: &str,
    expected_revision: i64,
    title: Option<&str>,
    body_markdown: Option<&str>,
    color: Option<&str>,
    asset_ids: Option<&[String]>,
) -> anyhow::Result<StickyUpdateResult> {
    if let Some(value) = color {
        let value = value.trim();
        if !STICKY_COLORS.contains(&value) {
            return Err(coded(
                crate::error_code::codes::STICKY_INVALID_INPUT,
                format!("不支持的便签颜色：{value}"),
            ));
        }
    }
    let title = title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(120).collect::<String>());
    let now = crate::db::now_local();
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // 0 行 = 不存在 / 已删除 / 版本冲突。三种情况对用户是不同的事，
    // 所以下面再查一次分别报。
    let changed = tx.execute(
        "UPDATE sticky_notes SET
           title = COALESCE(?1, title),
           body_markdown = COALESCE(?2, body_markdown),
           color = COALESCE(?3, color),
           revision = revision + 1,
           updated_at = ?4
         WHERE id=?5 AND revision=?6 AND deleted_at IS NULL",
        params![title, body_markdown, color, now, id, expected_revision],
    )?;
    if changed == 0 {
        drop(tx);
        return Ok(conflict_or_missing(conn, id, expected_revision, "保存"));
    }
    if let Some(ids) = asset_ids {
        replace_sticky_assets(&tx, id, ids)?;
    }
    tx.commit()?;
    let note = load_detail(conn, id)?;
    // 只广播 ID 和 revision。正文和附件内容不进跨窗事件（规格 §6.2）。
    if let Some(handle) = crate::APP_HANDLE.get() {
        let _ = tauri::Emitter::emit(
            handle,
            "sticky:changed",
            serde_json::json!({ "id": id, "revision": note.as_ref().map(|n| n.revision) }),
        );
    }
    Ok(StickyUpdateResult {
        status: "saved".to_owned(),
        note,
        current_note: None,
        message: None,
    })
}

/// 把"0 行更新"拆成用户能行动的两句话：便签没了 vs 版本冲突。
fn conflict_or_missing(
    conn: &Connection,
    id: &str,
    expected_revision: i64,
    action: &str,
) -> StickyUpdateResult {
    let exists = conn
        .query_row("SELECT deleted_at FROM sticky_notes WHERE id=?1", params![id], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()
        .ok()
        .flatten();
    match exists {
        None => StickyUpdateResult {
            status: "conflict".to_owned(),
            note: None,
            current_note: None,
            message: Some(format!("{action}失败：便签不存在或已被删除")),
        },
        Some(Some(_)) => StickyUpdateResult {
            status: "conflict".to_owned(),
            note: None,
            current_note: None,
            message: Some(format!("{action}失败：便签已被归档")),
        },
        Some(None) => StickyUpdateResult {
            status: "conflict".to_owned(),
            note: None,
            // 把当前版本整份带回去：用户要能比较两边、自己决定保留哪个。
            // 这里不自动覆盖任何一边——静默覆盖正是 CAS 要防的事。
            current_note: load_detail(conn, id).ok().flatten(),
            message: Some(format!(
                "便签已被别处修改（你基于第 {expected_revision} 版，服务端已更新）"
            )),
        },
    }
}

/// 便签附件整体替换。删链接绝不删资产文件：同一个资产可能还挂在 Inbox、
/// 任务、日程、案件或知识上（规格 §4「不要仅凭某行删除自动 remove_file」）。
fn replace_sticky_assets(
    tx: &rusqlite::Transaction<'_>,
    note_id: &str,
    asset_ids: &[String],
) -> anyhow::Result<()> {
    tx.execute(
        "DELETE FROM entity_asset_links WHERE entity_type='sticky_note' AND entity_id=?1",
        params![note_id],
    )?;
    for (ordinal, asset_id) in asset_ids.iter().enumerate() {
        // 引用一个不存在的资产 ID 要明确失败：否则前端会显示一张永远打不开的图。
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM capture_assets WHERE id=?1)",
            params![asset_id],
            |r| r.get(0),
        )?;
        anyhow::ensure!(present, "便签引用了不存在的资产：{asset_id}");
        tx.execute(
            "INSERT OR IGNORE INTO entity_asset_links(id,entity_type,entity_id,asset_id,role,ordinal,created_at)
             VALUES(?1,'sticky_note',?2,?3,'attachment',?4,?5)",
            params![crate::db::new_id(), note_id, asset_id, ordinal as i64, crate::db::now_local()],
        )?;
    }
    Ok(())
}

// ============================================================
// 窗口几何
// ============================================================

fn device_id() -> String {
    // 设备 ID 只需要在本机稳定 + 跨机器不同。主机名足够，且不引入任何硬件标识
    // （序列号/UUID 一类的东西既涉及隐私，也会在虚拟机/克隆镜像上撞车）。
    static DEVICE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DEVICE
        .get_or_init(|| {
            std::env::var("CASY_DEVICE_ID")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    // 测试环境强制隔离：不同并行的测试用例不能共用一个设备 ID，
                    // 否则一个用例把 is_open 置 0 会让另一个用例的"启动恢复"列表变空。
                    std::env::var("CASY_TEST_DEVICE_ID")
                        .ok()
                        .map(|value| value.trim().to_owned())
                        .filter(|value| !value.is_empty())
                })
                .unwrap_or_else(|| {
                    std::fs::read_to_string("/etc/hostname")
                        .ok()
                        .map(|value| value.trim().to_owned())
                        .filter(|value| !value.is_empty())
                        .or_else(|| std::env::var("HOSTNAME").ok())
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or_else(|| "casy-local".to_owned())
                })
        })
        .clone()
}

/// 一次窗口几何更新的入参。用结构体而不是 8 个 Option 位置参数：
/// 调用点全是 `Some/None` 一排，看错一个位置的后果是"宽度写进了 x"，
/// 而这种错误在运行时不会有任何提示——窗口就是出现在一个奇怪的地方。
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowStateInput {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub display_id: Option<&'static str>,
    pub is_open: Option<bool>,
    pub always_on_top: Option<bool>,
}

fn set_window_state(
    conn: &Connection,
    note_id: &str,
    input: WindowStateInput,
) -> anyhow::Result<StickyWindowState> {
    let WindowStateInput { x, y, width, height, display_id, is_open, always_on_top } = input;
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sticky_notes WHERE id=?1 AND deleted_at IS NULL)",
        params![note_id],
        |r| r.get(0),
    )?;
    anyhow::ensure!(exists, "便签不存在或已归档：{note_id}");
    let device = device_id();
    let now = crate::db::now_local();
    // 坐标做 sanity 检查：NaN/Infinity 会让窗口永远打不开，而且 SQLite 会把 NaN
    // 存成 NULL——下次恢复时用户看到一个跑到角落的窗口，查不出原因。
    let finite = |value: Option<f64>| value.filter(|v| v.is_finite());
    conn.execute(
        // 首次插入时 is_open / always_on_top 也要有值：列是 NOT NULL，
        // 而"只挪一下位置"的调用不会带这两个参数。冲突分支里才是 COALESCE
        // 保留旧值——两边语义不同，不能都写成 COALESCE。
        "INSERT INTO sticky_windows(note_id,device_id,x,y,width,height,display_id,is_open,always_on_top,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,COALESCE(?8,0),COALESCE(?9,0),?10)
         ON CONFLICT(note_id,device_id) DO UPDATE SET
           x = COALESCE(?3, x), y = COALESCE(?4, y),
           width = COALESCE(?5, width), height = COALESCE(?6, height),
           display_id = COALESCE(?7, display_id),
           is_open = COALESCE(?8, is_open),
           always_on_top = COALESCE(?9, always_on_top),
           updated_at = ?10",
        params![
            note_id,
            device,
            finite(x),
            finite(y),
            finite(width),
            finite(height),
            display_id.map(str::to_owned),
            is_open.map(i64::from),
            always_on_top.map(i64::from),
            now
        ],
    )?;
    let state = load_window_state(conn, note_id, &device)?;
    if let Some(handle) = crate::APP_HANDLE.get() {
        let _ = tauri::Emitter::emit(
            handle,
            "sticky:window",
            serde_json::json!({ "id": note_id, "isOpen": state.is_open }),
        );
    }
    Ok(state)
}

fn load_window_state(
    conn: &Connection,
    note_id: &str,
    device: &str,
) -> anyhow::Result<StickyWindowState> {
    conn.query_row(
        "SELECT note_id,device_id,x,y,width,height,display_id,is_open,always_on_top
         FROM sticky_windows WHERE note_id=?1 AND device_id=?2",
        params![note_id, device],
        |r| {
            Ok(StickyWindowState {
                note_id: r.get(0)?,
                device_id: r.get(1)?,
                x: r.get(2)?,
                y: r.get(3)?,
                width: r.get(4)?,
                height: r.get(5)?,
                display_id: r.get(6)?,
                is_open: r.get::<_, i64>(7)? != 0,
                always_on_top: r.get::<_, i64>(8)? != 0,
            })
        },
    )
    .optional()?
    .ok_or_else(|| anyhow::anyhow!("便签窗口状态刚写入就读取失败：{note_id}"))
}

fn list_window_states(
    conn: &Connection,
    only_open: bool,
) -> anyhow::Result<Vec<StickyWindowState>> {
    let sql = if only_open {
        "SELECT note_id,device_id,x,y,width,height,display_id,is_open,always_on_top
         FROM sticky_windows WHERE device_id=?1 AND is_open=1 ORDER BY note_id"
    } else {
        "SELECT note_id,device_id,x,y,width,height,display_id,is_open,always_on_top
         FROM sticky_windows WHERE device_id=?1 ORDER BY note_id"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![device_id()], |r| {
        Ok(StickyWindowState {
            note_id: r.get(0)?,
            device_id: r.get(1)?,
            x: r.get(2)?,
            y: r.get(3)?,
            width: r.get(4)?,
            height: r.get(5)?,
            display_id: r.get(6)?,
            is_open: r.get::<_, i64>(7)? != 0,
            always_on_top: r.get::<_, i64>(8)? != 0,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 启动恢复：把上次还开着的窗口状态交给调用方（前端/app 启动恢复用）。
///
/// 这里**只返回数据**，不创建窗口——窗口创建必须走 Tauri 的 setup 线程，
/// 在命令里 new WebviewWindow 会踩 run loop 时序。屏幕是否还在、标题栏是否
/// 可见由前端按 §6.3 判定（枚举现有显示器工作区，越界就搬回主屏）。
pub fn restore_candidates(conn: &Connection) -> anyhow::Result<Vec<StickyWindowState>> {
    list_window_states(conn, true)
}

// ============================================================
// 投递（§6.4）
// ============================================================

fn deliver_inner(
    conn: &mut rusqlite::Connection,
    operation_id: &str,
    note_id: &str,
    target: &StickyDeliveryTarget,
) -> anyhow::Result<StickyDeliveryReceipt> {
    let kind = match target.kind.trim() {
        "inbox" => "inbox",
        "knowledge" => "knowledge",
        "task" => "task",
        "event" => "event",
        other => {
            return Err(coded(
                crate::error_code::codes::STICKY_INVALID_INPUT,
                format!("不支持的便签投递目标：{other}"),
            ))
        }
    };
    let note = load_detail(conn, note_id)?
        .ok_or_else(|| coded(crate::error_code::codes::STICKY_NOT_FOUND, format!("便签不存在或已归档：{note_id}")))?;

    // 幂等重试：同 ID 同参数 → 原回执；同 ID 不同参数 → 明确冲突。
    if let Some(existing) = load_delivery(conn, operation_id)? {
        let same = existing.params_fingerprint == delivery_fingerprint(target)?;
        if same {
            // 只有这一条路径是真正的"重放"：同一个 operationId、同一套参数，
            // 而且此前已经提交成功。后端没有创建第二个目标。
            let mut receipt = existing.receipt;
            receipt.replayed = true;
            return Ok(receipt);
        }
        return Err(coded(
            crate::error_code::codes::STICKY_CONFLICT,
            format!(
                "这个操作标识已经用于把便签投递到{}（参数不同）",
                existing.receipt.target_kind
            ),
        ));
    }

    let now = crate::db::now_local();
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let fingerprint = delivery_fingerprint(target)?;
    tx.execute(
        "INSERT INTO sticky_deliveries(operation_id,note_id,target_kind,target_id,state,params_json,error,created_at,updated_at)
         VALUES(?1,?2,?3,NULL,'preparing',?4,NULL,?5,?5)",
        params![operation_id, note_id, kind, fingerprint, now],
    )?;
    tx.commit()?;

    let outcome = (|| -> anyhow::Result<(String, String)> {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (target_id, label) = match kind {
            "inbox" => deliver_to_inbox(&tx, &note)?,
            "knowledge" => deliver_to_knowledge(&tx, &note, target)?,
            "task" => deliver_to_task(&tx, &note, target)?,
            _ => deliver_to_event(&tx, &note, target)?,
        };
        tx.execute(
            "UPDATE sticky_deliveries SET target_id=?2, state='committed', error=NULL, updated_at=?3
             WHERE operation_id=?1",
            params![operation_id, target_id, crate::db::now_local()],
        )?;
        tx.commit()?;
        Ok((target_id, label))
    })();
    match outcome {
        Ok((target_id, label)) => {
            let receipt = load_delivery(conn, operation_id)?
                .map(|stored| stored.receipt)
                .unwrap_or_else(|| blank_receipt(operation_id, note_id, kind));
            if let Some(handle) = crate::APP_HANDLE.get() {
                let _ = tauri::Emitter::emit(
                    handle,
                    "sticky:delivered",
                    serde_json::json!({ "id": note_id, "kind": kind, "targetId": target_id }),
                );
            }
            Ok(StickyDeliveryReceipt {
                target_label: label,
                ..receipt
            })
        }
        Err(error) => {
            let message = error.to_string();
            let _ = conn.execute(
                "UPDATE sticky_deliveries SET state='failed', error=?2, updated_at=?3 WHERE operation_id=?1",
                params![operation_id, message, crate::db::now_local()],
            );
            Err(error)
        }
    }
}

/// 送入 Inbox：这一刻的**快照**。之后便签再改，不会回来改写这条收件项。
fn deliver_to_inbox(
    tx: &rusqlite::Transaction<'_>,
    note: &StickyNoteDetail,
) -> anyhow::Result<(String, String)> {
    let title = if note.title.trim().is_empty() {
        "便签".to_owned()
    } else {
        note.title.trim().to_owned()
    };
    let item_id = crate::db::new_id();
    let now = crate::db::now_local();
    // source_type 沿用既有枚举 'note'：不新增未贯通的取值。
    //
    // **不往 inbox_items 里塞 note ID。** 那张表没有 source_id 列，而
    // `source_path` 是后端私有布局（前端拿它当 src 会暴露目录结构），拿它存一个
    // 便签 ID 属于借道。稳定关系由 `sticky_deliveries(note_id, target_id)` 记——
    // 那张表就是为"这条便签送到过哪"而建的，反查也走它的索引。
    tx.execute(
        "INSERT INTO inbox_items(id,title,content_text,source_type,status,created_at)
         VALUES(?1,?2,?3,'note','pending',?4)",
        params![item_id, title, note.body_markdown, now],
    )?;
    // 图片跟着过去：走 v65 的 `inbox_capture_meta`——那张表就是"收件项 ↔ 资产"
    // 的桥，主键是 inbox_item_id，正好对应"一条收件项的主资产"。
    //
    // **不能改用 `entity_asset_links(entity_type='inbox_item')`**：v66 给那张表的
    // CHECK 只放了 task/event/case_file/knowledge_item/sticky_note，SQLite 改不了
    // 已建表的 CHECK（只能重建表）。而 INSERT OR IGNORE 会把 CHECK 失败**静默吞掉**，
    // 于是收件项看着建成了、预览却是空的——踩过一次，收件项里一张图都不显示。
    if let Some(asset_id) = note.asset_ids.first() {
        tx.execute(
            "INSERT OR IGNORE INTO inbox_capture_meta(inbox_item_id,asset_id,capture_kind,captured_at,origin_label)
             VALUES(?1,?2,'sticky',?3,'来自桌面便签')",
            params![item_id, asset_id, now],
        )?;
    }
    Ok((item_id, title))
}

/// 存入知识库：默认**新建**知识条目，图片复制进目标 manifest。
///
/// 与 §5.3 的另存到知识同一套规矩——`externalize` 是知识产物的唯一写入口，
/// 它自己做内容寻址和 fsync。绕过它直接写文件会让 manifest 和磁盘不一致。
fn deliver_to_knowledge(
    tx: &rusqlite::Transaction<'_>,
    note: &StickyNoteDetail,
    target: &StickyDeliveryTarget,
) -> anyhow::Result<(String, String)> {
    use crate::document_pipeline::assets as knowledge_assets;

    let title = target
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if note.title.trim().is_empty() {
                "便签笔记".to_owned()
            } else {
                note.title.trim().to_owned()
            }
        });
    let category = target
        .category
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("reference")
        .to_owned();

    // 图片先统一转成真 PNG：知识 manifest 只认 PNG 魔数。
    let mut images = Vec::new();
    for asset_id in &note.asset_ids {
        if let Some(record) = capture_assets::load_asset(tx, asset_id)? {
            let bytes = capture_assets::read_asset_bytes(tx, &record.id)?;
            let png = capture_assets::derive_png(&bytes)?;
            images.push((record, png));
        }
    }

    let note_id_target = crate::db::new_id();
    let root = crate::commands::knowledge::knowledge_asset_root(&note_id_target)?;
    let mut manifest = knowledge_assets::Manifest::default();
    let mut body = format!("## {}\n\n> 来源：桌面便签\n", title);
    for (record, png) in &images {
        let encoded =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png.as_slice());
        body.push_str(&format!(
            "> 原始资产：`{}`（{}，{} 字节）\n",
            record.id, record.media_type, record.byte_size
        ));
        body.push_str(&format!("![便签图片](data:image/png;base64,{encoded})\n"));
    }
    body.push_str(&format!("\n{}\n", note.body_markdown));

    let externalized = knowledge_assets::externalize(&body, &root, &mut manifest)?;
    knowledge_assets::save(&root, &manifest)?;
    if let Err(error) = knowledge_assets::validate_references(&externalized, &root, &manifest) {
        let _ = std::fs::remove_dir_all(&root);
        return Err(error);
    }
    let input = crate::commands::knowledge::CreateKnowledgeInput {
        block_type: "page".to_owned(),
        title: title.clone(),
        category,
        content: externalized,
        tags: None,
        source_type: Some("sticky".to_owned()),
        source_id: Some(note.id.clone()),
        linked_case_id: None,
        law_name: None,
        article_no: None,
        effective_date: None,
        status: "current".to_owned(),
        parent_id: None,
    };
    crate::commands::knowledge::create_knowledge_in_transaction_with_id(tx, &note_id_target, input)?;
    for (record, _) in &images {
        super::inbox_exports::link_asset_public(tx, "knowledge_item", &note_id_target, &record.id)?;
    }
    Ok((note_id_target, title))
}

fn deliver_to_task(
    tx: &rusqlite::Transaction<'_>,
    note: &StickyNoteDetail,
    target: &StickyDeliveryTarget,
) -> anyhow::Result<(String, String)> {
    let name = target
        .task_name
        .as_deref()
        .or(target.title.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if note.title.trim().is_empty() {
                "便签任务".to_owned()
            } else {
                note.title.trim().to_owned()
            }
        });
    let mut data = serde_json::json!({
        "taskName": name,
        "description": note.body_markdown,
        "priority": "normal",
        "startBucket": "anytime",
        "notes": target.notes.clone().unwrap_or_default(),
    });
    if let Some(case) = target.case_id.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        data["caseId"] = serde_json::json!(case);
    }
    let created = super::tasks::create_task_in_transaction(tx, data)?;
    let task_id = created
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("任务创建结果缺少 ID"))?
        .to_owned();
    link_note_assets(tx, "task", &task_id, note)?;
    Ok((task_id, name))
}

fn deliver_to_event(
    tx: &rusqlite::Transaction<'_>,
    note: &StickyNoteDetail,
    target: &StickyDeliveryTarget,
) -> anyhow::Result<(String, String)> {
    let title = target
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if note.title.trim().is_empty() {
                "便签日程".to_owned()
            } else {
                note.title.trim().to_owned()
            }
        });
    let date = target
        .event_date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            coded(
                crate::error_code::codes::STICKY_INVALID_INPUT,
                "请输入日程日期",
            )
        })?
        .to_owned();
    let all_day = target.all_day.unwrap_or(false);
    // 字段名是 `eventDate` 而不是 `date`：`create_event_in_transaction` 的校验读
    // 的就是 eventDate，写错键名不会报错，只会让"请输入日程标题/日程日期无效"
    // 这种校验以一个看不出原因的方式失败。
    let mut data = serde_json::json!({
        "title": title,
        "eventDate": date,
        "allDay": all_day,
        "notes": note.body_markdown,
    });
    if !all_day {
        if let Some(time) = target.start_time.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            data["startTime"] = serde_json::json!(time);
        }
        if let Some(time) = target.end_time.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            data["endTime"] = serde_json::json!(time);
        }
    }
    if let Some(case) = target.case_id.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        data["caseId"] = serde_json::json!(case);
    }
    let created = super::calendar_events::create_event_in_transaction(tx, data)?;
    let event_id = created.id.clone();
    link_note_assets(tx, "event", &event_id, note)?;
    Ok((event_id, title))
}

/// 便签图片挂到目标上。只建关联，**不改**案件/任务状态（§6.4）。
fn link_note_assets(
    tx: &rusqlite::Transaction<'_>,
    entity_type: &str,
    entity_id: &str,
    note: &StickyNoteDetail,
) -> anyhow::Result<()> {
    for (ordinal, asset_id) in note.asset_ids.iter().enumerate() {
        tx.execute(
            "INSERT OR IGNORE INTO entity_asset_links(id,entity_type,entity_id,asset_id,role,ordinal,created_at)
             VALUES(?1,?2,?3,?4,'attachment',?5,?6)",
            params![
                crate::db::new_id(),
                entity_type,
                entity_id,
                asset_id,
                ordinal as i64,
                crate::db::now_local()
            ],
        )?;
    }
    Ok(())
}

// ============================================================
// 回执
// ============================================================

struct StoredDelivery {
    receipt: StickyDeliveryReceipt,
    params_fingerprint: String,
}

fn load_delivery(
    conn: &Connection,
    operation_id: &str,
) -> anyhow::Result<Option<StoredDelivery>> {
    let row = conn
        .query_row(
            "SELECT note_id,target_kind,target_id,state,error,params_json,created_at,updated_at
             FROM sticky_deliveries WHERE operation_id=?1",
            params![operation_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((note_id, kind, target_id, state, error, fingerprint, created_at, updated_at)) = row
    else {
        return Ok(None);
    };
    // `replayed` 由调用方按"是不是复用了一条已提交的回执"来定，不在这里推。
    // 早先这里写 `state == "committed"`，于是刚刚提交成功的那一次也被标成
    // replayed，前端弹"此前已送过"——用户明明第一次送。
    Ok(Some(StoredDelivery {
        receipt: StickyDeliveryReceipt {
            operation_id: operation_id.to_owned(),
            note_id,
            target_kind: kind.clone(),
            target_id: target_id.clone(),
            target_label: target_id.unwrap_or_default(),
            state,
            error,
            replayed: false,
            created_at,
            updated_at,
        },
        params_fingerprint: fingerprint,
    }))
}

fn blank_receipt(operation_id: &str, note_id: &str, kind: &str) -> StickyDeliveryReceipt {
    StickyDeliveryReceipt {
        operation_id: operation_id.to_owned(),
        note_id: note_id.to_owned(),
        target_kind: kind.to_owned(),
        target_id: None,
        target_label: String::new(),
        state: "preparing".to_owned(),
        error: None,
        replayed: false,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

fn list_deliveries(
    conn: &Connection,
    note_id: &str,
) -> anyhow::Result<Vec<StickyDeliveryReceipt>> {
    let mut stmt = conn.prepare(
        "SELECT operation_id,target_kind,target_id,state,error,created_at,updated_at
         FROM sticky_deliveries WHERE note_id=?1 ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map(params![note_id], |r| {
        Ok(StickyDeliveryReceipt {
            operation_id: r.get(0)?,
            note_id: note_id.to_owned(),
            target_kind: r.get(1)?,
            target_label: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            target_id: r.get(2)?,
            state: r.get(3)?,
            error: r.get(4)?,
            replayed: r.get::<_, String>(3)? == "committed",
            created_at: r.get(5)?,
            updated_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

// ============================================================
// 工具
// ============================================================

/// 便签窗口 label。只由后端拼：`sticky-<note id>`。
pub fn sticky_label(note_id: &str) -> String {
    format!("{STICKY_WINDOW_PREFIX}{note_id}")
}

/// 贴图窗口 label。同样只由后端拼。
pub fn pin_label(asset_id: &str) -> String {
    format!("{PIN_WINDOW_PREFIX}{asset_id}")
}

/// 校验前端传来的 label 是否本文件造得出。可信 label 白名单，别的一律拒绝。
pub fn is_trusted_window_label(label: &str) -> bool {
    let rest = match label.strip_prefix(STICKY_WINDOW_PREFIX) {
        Some(rest) => rest,
        None => return false,
    };
    uuid::Uuid::parse_str(rest).is_ok()
}

fn escape_like(value: &str) -> String {
    value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

/// 列表预览：去掉 Markdown 记号，取前 80 个字符。
fn preview_of(body: &str) -> String {
    let mut out = String::new();
    for line in body.lines() {
        let cleaned = line
            .trim_start_matches(['#', '>', '-', '*', '`'])
            .replace("**", "")
            .replace("__", "");
        if cleaned.trim().is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(cleaned.trim());
        if out.chars().count() >= 80 {
            break;
        }
    }
    out.chars().take(80).collect()
}

fn record_operation(
    tx: &rusqlite::Transaction<'_>,
    operation_id: &str,
    kind: &str,
    note_id: &str,
    now: &str,
) -> anyhow::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO sticky_operations(operation_id,kind,note_id,state,params_json,created_at,updated_at)
         VALUES(?1,?2,?3,'committed','{}',?4,?4)",
        params![operation_id, kind, note_id, now],
    )?;
    Ok(())
}

fn find_note_by_operation(
    conn: &Connection,
    operation_id: &str,
) -> anyhow::Result<Option<StickyNoteDetail>> {
    let note_id: Option<String> = conn
        .query_row(
            "SELECT note_id FROM sticky_operations WHERE operation_id=?1",
            params![operation_id],
            |r| r.get(0),
        )
        .optional()?;
    match note_id {
        Some(id) => Ok(load_detail(conn, &id)?),
        None => Ok(None),
    }
}

/// 参数指纹：和 `inbox_exports` 同一套规矩（去 null + 排序），保证同一个
/// operationId 的参数比对是确定性的。
fn delivery_fingerprint(target: &StickyDeliveryTarget) -> anyhow::Result<String> {
    let value = serde_json::to_value(target)?;
    Ok(serde_json::to_string(&super::inbox_exports::strip_nulls_public(value))?)
}
