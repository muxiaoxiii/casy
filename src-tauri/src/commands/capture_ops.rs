//! 截图标注、贴屏、暂存架与本机 OCR（V2 规格 §7）。
//!
//! 和 `commands/inbox.rs` 里那条"截图直接进 Inbox"的老路是两件事：那里是
//! **捕获**（把屏幕内容变成一条收件项），这里是**加工**（对已经持久化的资产
//! 做标注、贴到屏幕上、摆进暂存架、识别文字）。四条不变量：
//!
//! 1. **绝不覆盖原始字节。** 标注产出的是**新资产**，`original_asset_id` 指向
//!    被标注的那张。用户在标注窗里画满箭头之后仍然能调出没画箭头的原图。
//! 2. **坐标相对原图，不相对显示。** 标注数据按原图像素坐标存；缩放只影响
//!    显示层。按屏幕坐标存的话，换个窗口大小所有箭头全部错位，而且错得
//!    看不出来——只是"箭头不在该在的地方"。
//! 3. **窗口 label 只由后端造。** `pin-<asset id>` / `capture-shelf` 全部由
//!    本文件拼；前端只传 asset ID。任意 label 都不可信。
//! 4. **OCR 不把截图伪装成 case file。** 识别走 `run_standalone_engine`
//!    （专为"没有 document_processing_jobs 行"的场景留的口子），
//!    不建 `case_files` 行、不写 `ocr_status`。截图是一条 `capture_assets`，
//!    不是一个案件文件——混在一起的后果是案件文件列表里出现一堆没有案卷归属的图。

use super::run_blocking;
use crate::capture_assets;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::Manager;

fn coded(code: &str, message: impl Into<String>) -> anyhow::Error {
    anyhow::anyhow!(crate::error_code::err(code, message))
}

/// 一次标注的结果。`assetId` 是新资产（派生 PNG），`originalAssetId` 是被标注的那张。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationOutcome {
    pub asset_id: String,
    pub original_asset_id: String,
    pub width: u32,
    pub height: u32,
    pub byte_size: i64,
}

/// 一次 OCR 的结果。三个字段都是给界面做**知情决策**用的：
/// `engine` 说用什么识的，`networked` 说有没有把图发出去，`text` 才是结果。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CaptureTextRecognition {
    pub asset_id: String,
    pub text: String,
    /// local / api：本机引擎还是外部 provider。
    pub engine: String,
    /// 是否联网。true 时界面必须先说明"这张图会发到 <endpoint>"再让用户确认。
    pub networked: bool,
    pub endpoint: Option<String>,
    pub model_version: Option<String>,
    /// 引擎可用但什么都没认出来（空白图/纯图形）。与"引擎不可用"是两回事。
    pub empty: bool,
}

/// 暂存架里的一项。只回元数据，不回字节——暂存架可能躺着几十张图。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShelfItem {
    pub asset_id: String,
    pub media_type: String,
    pub original_name: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub byte_size: i64,
    pub ordinal: i64,
    pub missing_since: Option<String>,
    pub original_asset_id: Option<String>,
}

pub const SHELF_WINDOW_LABEL: &str = "capture-shelf";

/// 暂存架上限。暂存架是"待处理"而不是"图库"：堆几百张会让角落堆栈失去意义，
/// 而且每次打开都把全部缩略图读一遍。超限时明确拒绝，不静默丢最早那张。
pub const MAX_SHELF_ITEMS: usize = 60;

// ============================================================
// 标注
// ============================================================

/// 保存一份标注派生图。
///
/// `png` 必须是真的 PNG 字节（前端 canvas 导出即为 PNG）。后端不解析标注数据，
/// 只做资产该做的事：按魔数判类型、算 SHA-256、同盘落盘后 rename、写库。
/// **不覆盖** `originalAssetId` 指向的那个文件。
#[tauri::command]
pub async fn save_capture_annotation(
    operation_id: String,
    original_asset_id: String,
    png: Vec<u8>,
) -> Result<AnnotationOutcome, String> {
    run_blocking(move || {
        capture_assets::validate_operation_id(&operation_id)?;
        let mut conn = crate::db::open_db()?;
        save_annotation_inner(&mut conn, &operation_id, &original_asset_id, &png)
    })
    .await
}

fn save_annotation_inner(
    conn: &mut rusqlite::Connection,
    operation_id: &str,
    original_asset_id: &str,
    png: &[u8],
) -> anyhow::Result<AnnotationOutcome> {
    let original = capture_assets::load_asset(conn, original_asset_id)?
        .ok_or_else(|| coded(crate::error_code::codes::CAPTURE_ASSET_MISSING, format!("被标注的原图不存在：{original_asset_id}")))?;

    // 幂等：同一个 operationId 重试回到同一个派生资产。用户在标注窗里点了两次
    // "保存标注"（第二次是因为第一次的提示没看清）不该得到两张一模一样的图。
    let existing: Option<(String, i64)> = conn
        .query_row(
            "SELECT a.id, a.byte_size FROM capture_operations o JOIN capture_assets a ON a.id = o.asset_id
             WHERE o.operation_id=?1 AND o.kind='annotation' AND o.state='committed'",
            params![operation_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((asset_id, byte_size)) = existing {
        let dims = capture_assets::png_dimensions(png).unwrap_or((0, 0));
        return Ok(AnnotationOutcome {
            asset_id,
            original_asset_id: original.id.clone(),
            width: dims.0,
            height: dims.1,
            byte_size,
        });
    }

    // 走同一条资产写入协议：同盘 staging → fsync → rename → 单事务。
    // 不在这里手写 fs::write——那条路没有 staging/rename，崩在中间会留下
    // 一个截断的 PNG，而库里已经有指向它的行。
    let name = format!("{}（标注）", original.original_name);
    let outcome = capture_assets::commit_derived_asset(
        conn,
        operation_id,
        "annotation",
        png,
        &name,
        Some(&original.id),
    )?;
    let record = capture_assets::load_asset(conn, &outcome.asset_id)?
        .ok_or_else(|| anyhow::anyhow!("标注资产刚写入就读取失败：{}", outcome.asset_id))?;
    Ok(AnnotationOutcome {
        asset_id: record.id,
        original_asset_id: original.id,
        width: record.width.unwrap_or(0) as u32,
        height: record.height.unwrap_or(0) as u32,
        byte_size: record.byte_size,
    })
}

// ============================================================
// 贴屏
// ============================================================

/// 打开/聚焦贴图窗口。label 由后端按 `pin-<asset id>` 拼。
///
/// 贴图引用的是**资产**而不是便签：同一张图可以同时贴在多个屏幕上，
/// 每处是一个独立的窗口实例，但都从同一个 asset ID 读字节——所以改原图
/// （其实是产生新资产）不会影响已经贴出去的窗口，关闭窗口也只关视图。
#[tauri::command]
pub async fn open_pin_window(
    app: tauri::AppHandle,
    asset_id: String,
    always_on_top: Option<bool>,
) -> Result<String, String> {
    let conn = crate::db::open_db().map_err(|error| error.to_string())?;
    let present: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM capture_assets WHERE id=?1)",
            params![asset_id],
            |r| r.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !present {
        return Err(crate::error_code::err(
            crate::error_code::codes::CAPTURE_ASSET_MISSING,
            format!("要贴屏的资产不存在：{asset_id}"),
        ));
    }
    drop(conn);
    let label = pin_label(&asset_id);
    ensure_pin_window(&app, &asset_id, &label, always_on_top.unwrap_or(true))
        .map_err(|error| error.to_string())?;
    Ok(label)
}

fn ensure_pin_window(
    app: &tauri::AppHandle,
    asset_id: &str,
    label: &str,
    always_on_top: bool,
) -> anyhow::Result<()> {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.set_always_on_top(always_on_top);
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let asset_id = asset_id.to_owned();
    let label = label.to_owned();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let outcome = (|| -> anyhow::Result<()> {
            tauri::WebviewWindowBuilder::new(
                &handle,
                &label,
                tauri::WebviewUrl::App(format!("pin.html?asset={asset_id}").into()),
            )
            .title("贴图")
            .inner_size(420.0, 420.0)
            .min_inner_size(120.0, 120.0)
            .decorations(true)
            .always_on_top(always_on_top)
            .build()?;
            Ok(())
        })();
        let _ = tx.send(outcome);
    })
    .map_err(|error| anyhow::anyhow!("无法把建窗任务派发到主线程：{error}"))?;
    rx.recv()
        .map_err(|error| anyhow::anyhow!("等待贴图窗口创建结果失败：{error}"))?
}

// ============================================================
// 暂存架（角落堆栈）
// ============================================================

/// 把资产摆进暂存架。`ordinal` 由后端按当前最大序号递增——
/// 前端传序号会让两个窗口同时添加时撞出同一个 ordinal。
#[tauri::command]
pub async fn add_to_capture_shelf(asset_id: String) -> Result<Vec<ShelfItem>, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        add_to_shelf(&conn, &asset_id)
    })
    .await
}

/// 从暂存架取出。只删这一行，**不删资产**——同一个资产可能已经另存到
/// 知识/案件/任务上，从暂存架拿掉不等于把它从别处收回来。
#[tauri::command]
pub async fn remove_from_capture_shelf(asset_id: String) -> Result<Vec<ShelfItem>, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        conn.execute("DELETE FROM capture_shelf_items WHERE asset_id=?1", params![asset_id])?;
        list_shelf(&conn)
    })
    .await
}

#[tauri::command]
pub async fn list_capture_shelf() -> Result<Vec<ShelfItem>, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        list_shelf(&conn)
    })
    .await
}

fn add_to_shelf(conn: &Connection, asset_id: &str) -> anyhow::Result<Vec<ShelfItem>> {
    let record = capture_assets::load_asset(conn, asset_id)?
        .ok_or_else(|| coded(crate::error_code::codes::CAPTURE_ASSET_MISSING, format!("资产不存在：{asset_id}")))?;
    let current = count_shelf(conn)?;
    anyhow::ensure!(
        (current as usize) < MAX_SHELF_ITEMS,
        "暂存架已满（{} 项上限）。请先处理或取出几张，再添加新的截图",
        MAX_SHELF_ITEMS
    );
    conn.execute(
        "INSERT INTO capture_shelf_items(asset_id,ordinal,added_at)
         VALUES(?1,(SELECT COALESCE(MAX(ordinal)+1,0) FROM capture_shelf_items),?2)
         ON CONFLICT(asset_id) DO UPDATE SET ordinal=excluded.ordinal, added_at=excluded.added_at",
        params![record.id, crate::db::now_local()],
    )?;
    list_shelf(conn)
}

fn count_shelf(conn: &Connection) -> anyhow::Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM capture_shelf_items", [], |r| r.get(0))?)
}

/// 暂存架列表。**限制大小**：超过上限的项不再返回（见 MAX_SHELF_ITEMS 的注释）。
fn list_shelf(conn: &Connection) -> anyhow::Result<Vec<ShelfItem>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.media_type, a.original_name, a.width, a.height, a.byte_size,
                s.ordinal, a.missing_since, a.original_asset_id
         FROM capture_shelf_items s JOIN capture_assets a ON a.id = s.asset_id
         ORDER BY s.ordinal DESC, s.added_at DESC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![MAX_SHELF_ITEMS as i64], |r| {
        Ok(ShelfItem {
            asset_id: r.get(0)?,
            media_type: r.get(1)?,
            original_name: r.get(2)?,
            width: r.get(3)?,
            height: r.get(4)?,
            byte_size: r.get(5)?,
            ordinal: r.get(6)?,
            missing_since: r.get(7)?,
            original_asset_id: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 打开暂存架窗口（角落堆栈）。label 固定为 `capture-shelf`——只有一扇。
#[tauri::command]
pub async fn open_capture_shelf_window(app: tauri::AppHandle) -> Result<String, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let outcome = (|| -> anyhow::Result<()> {
            if let Some(window) = handle.get_webview_window(SHELF_WINDOW_LABEL) {
                let _ = window.show();
                let _ = window.set_focus();
                return Ok(());
            }
            tauri::WebviewWindowBuilder::new(
                &handle,
                SHELF_WINDOW_LABEL,
                tauri::WebviewUrl::App("shelf.html".into()),
            )
            .title("截图暂存架")
            .inner_size(360.0, 480.0)
            .min_inner_size(280.0, 320.0)
            .decorations(true)
            .always_on_top(false)
            .build()?;
            Ok(())
        })();
        let _ = tx.send(outcome);
    })
    .map_err(|error| error.to_string())?;
    // 建窗结果是从主线程经 channel 送回来的：channel 断了说明主线程出了问题，
    // 那时窗口建没建无从判断，只能报错而不是返回一个"成功"的 label。
    match rx.recv() {
        Ok(Ok(())) => Ok(SHELF_WINDOW_LABEL.to_owned()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(error) => Err(format!("等待暂存架窗口创建结果失败：{error}")),
    }
}

// ============================================================
// OCR
// ============================================================

/// 识别一张截图里的文字。
///
/// `engine` 只有两个合法值：
///  · `local` —— 本机引擎（casy-doc-engine 的 `process`，走
///    `run_standalone_engine`：没有 `document_processing_jobs` 行、
///    不建 `case_files` 行）。`networked=false`。
///  · `api`   —— 用户在设置里配好的外部 OCR provider。`networked=true`，
///    `endpoint` 会把服务地址带回给界面，让它在执行**前**说清楚
///    "这张图会发到哪里"。
///
/// 拒绝默认值：不传 engine 就报错。默认走联网 OCR 等于在用户不知情时把
/// 可能含案件材料的截图发到外部服务（规格 §7 明确禁止）。
#[tauri::command]
pub async fn recognize_capture_text(
    asset_id: String,
    engine: String,
) -> Result<CaptureTextRecognition, String> {
    let engine = match engine.trim() {
        "local" => "local",
        "api" => "api",
        other => {
            return Err(crate::error_code::err(
                crate::error_code::codes::CAPTURE_OCR_ENGINE_INVALID,
                format!("不支持的识别引擎：{other}（可选 local / api）"),
            ))
        }
    };
    run_blocking(move || recognize_inner(&asset_id, engine)).await
}

fn recognize_inner(asset_id: &str, engine: &str) -> anyhow::Result<CaptureTextRecognition> {
    let conn = crate::db::open_db()?;
    let record = capture_assets::load_asset(&conn, asset_id)?
        .ok_or_else(|| coded(crate::error_code::codes::CAPTURE_ASSET_MISSING, format!("资产不存在：{asset_id}")))?;
    let path = capture_assets::asset_absolute_path(&record.relative_path);
    anyhow::ensure!(
        path.is_file(),
        coded(crate::error_code::codes::CAPTURE_ASSET_MISSING, "资产文件缺失，无法识别（可重新捕获）")
    );

    if engine == "api" {
        return recognize_via_external_provider(&record.id, &path);
    }

    // 本机引擎。没有 `document_processing_jobs` 行、没有 `case_files` 行——
    // 截图不是案件文件（规格 §7「不要将截图伪装成 case file ID」）。
    anyhow::ensure!(
        crate::document_pipeline::supports_path(&path),
        "本机引擎不支持这个格式（支持 PNG/JPEG/WebP/GIF/BMP/TIFF/PDF 与常见文字文档）"
    );
    let job_id = format!("ocr-capture-{}", crate::db::new_id());
    let output_dir = std::env::temp_dir().join(format!("casy-ocr-{job_id}"));
    let request = crate::document_pipeline::ProcessRequest {
        job_id,
        source_path: path.display().to_string(),
        source_sha256: record.sha256.clone(),
        output_dir: output_dir.display().to_string(),
        coordinate_model_dir: None,
        cjk_font_path: None,
        markdown_only: true,
        resume_from: None,
        layout_model_path: None,
        pdf_gate: Some("off".to_owned()),
    };
    let result = tauri::async_runtime::block_on(crate::document_pipeline::run_standalone_engine(request))?;
    let markdown_path = std::path::Path::new(&result.markdown_path);
    let text = std::fs::read_to_string(markdown_path).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&output_dir);
    let empty = text.trim().is_empty();
    Ok(CaptureTextRecognition {
        asset_id: record.id,
        text,
        engine: result.engine,
        networked: false,
        endpoint: None,
        model_version: result.model_version,
        empty,
    })
}

fn recognize_via_external_provider(
    asset_id: &str,
    path: &std::path::Path,
) -> anyhow::Result<CaptureTextRecognition> {
    use crate::ocr_provider;

    let endpoint = ocr_provider::api_base_url();
    let endpoint = endpoint.ok_or_else(|| {
        coded(
            crate::error_code::codes::CAPTURE_OCR_NOT_CONFIGURED,
            "尚未配置外部 OCR 服务。请到设置里填写 provider 地址，或改用本机引擎",
        )
    })?;
    // 只有配了 key 才允许发：没有凭据的请求只会得到一个 401，
    // 而用户以为"Casy 把图发出去了却没识别出来"。
    anyhow::ensure!(
        ocr_provider::api_key().is_some(),
        coded(
            crate::error_code::codes::CAPTURE_OCR_NOT_CONFIGURED,
            "外部 OCR 服务缺少访问密钥，请在设置中补全"
        )
    );
    let adapter = ocr_provider::build_adapter(
        &ocr_provider::api_protocol(),
        false,
    )?;
    let value = tauri::async_runtime::block_on(adapter.recognize(path))?;
    let text = value
        .pointer("/text")
        .or_else(|| value.pointer("/data/text"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let empty = text.trim().is_empty();
    Ok(CaptureTextRecognition {
        asset_id: asset_id.to_owned(),
        text,
        engine: format!("api:{}", ocr_provider::configured_provider_name()),
        networked: true,
        endpoint: Some(endpoint),
        model_version: None,
        empty,
    })
}

// ============================================================
// 工具
// ============================================================

pub fn pin_label(asset_id: &str) -> String {
    format!("pin-{asset_id}")
}

/// 校验前端传来的 label 是否本文件造得出。
pub fn is_trusted_phase5_label(label: &str) -> bool {
    if label == SHELF_WINDOW_LABEL {
        return true;
    }
    match label.strip_prefix("pin-") {
        Some(rest) => uuid::Uuid::parse_str(rest).is_ok(),
        None => false,
    }
}
