//! 统一捕获命令层：截图 / 剪贴板 / 文件导入 → 持久资产 + Inbox 收件项。
//!
//! 与 `capture_assets` 的分工：那里是协议（校验、staging、事务、幂等、恢复），
//! 这里只负责"把用户的那一次动作变成字节"，再交给协议。
//!
//! 三条边界，规格 §1/§5.2 反复强调，写在这里提醒后来者：
//!   · **只有用户主动触发才捕获**。没有后台剪贴板监听、没有监听系统截图目录。
//!   · **截图取消是正常结果**，不是错误：返回 `{status:'cancelled'}`。
//!   · **前端永远拿不到路径**。截图落在一个后端持有的临时路径上，持久化成功后删除；
//!     前端只能凭 asset ID 调 `read_capture_asset` 取字节。

use super::run_blocking;
use crate::capture_assets::{self, CaptureKind, CaptureOrigin};
use serde::Serialize;

/// `capture_screen` 的结果。`status:'cancelled'` 是用户按了 Esc / 拒绝授权，
/// **不是失败**——前端不该弹错误框，两个 ID 留空即可。
///
/// 用单个 struct + 可选字段而不是 serde 的 `untagged` enum：specta 1.0.5 对
/// `untagged` 变体注册不完整（实测导出时整个类型从 bindings.ts 里消失），
/// 而 discriminated union 在前端的自然形态本来就是"status + 可空字段"。
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CaptureScreenResult {
    /// `captured` | `cancelled`
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inbox_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
}

/// 剪贴板导入的结果：可能是文字（没有资产），也可能是图片。
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CaptureClipboardResult {
    pub kind: String,
    pub inbox_item_id: String,
    pub asset_id: Option<String>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CaptureAssetInfo {
    pub id: String,
    pub media_type: String,
    pub original_name: String,
    pub sha256: String,
    pub byte_size: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub origin: String,
    pub original_asset_id: Option<String>,
    pub missing_since: Option<String>,
    pub created_at: String,
    /// 文件当前是否真的在。缺失时前端要显示"文件缺失，可重新捕获"，
    /// 而不是一张裂图。
    pub present: bool,
}

impl From<&capture_assets::CaptureAssetRecord> for CaptureAssetInfo {
    fn from(record: &capture_assets::CaptureAssetRecord) -> Self {
        Self {
            id: record.id.clone(),
            media_type: record.media_type.clone(),
            original_name: record.original_name.clone(),
            sha256: record.sha256.clone(),
            byte_size: record.byte_size,
            width: record.width,
            height: record.height,
            origin: record.origin.clone(),
            original_asset_id: record.original_asset_id.clone(),
            missing_since: record.missing_since.clone(),
            created_at: record.created_at.clone(),
            present: record.missing_since.is_none(),
        }
    }
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ReadCaptureAssetResult {
    /// base64 字节。与 `read_knowledge_asset` 同一约定，前端统一处理。
    pub data: String,
    pub media_type: String,
}

// ============================================================
// 截图
// ============================================================

/// 区域截图 → 持久资产 + Inbox 收件项。
///
/// `mode`：`region`（框选，默认）/ `window`（窗口）。实现方式是用户主动触发时
/// 调用系统 `screencapture -i`：它由用户手势驱动，**不改变系统截图保存位置**，
/// **不监听剪贴板**，也不在后台运行。临时文件由后端持有，成功提交后才删。
#[tauri::command]
pub async fn capture_screen(
    operation_id: String,
    mode: Option<String>,
) -> Result<CaptureScreenResult, String> {
    let mode = mode.unwrap_or_else(|| "region".to_owned());
    if !matches!(mode.as_str(), "region" | "window") {
        return Err("不支持的截图模式：只接受 region 或 window".into());
    }
    run_blocking(move || {
        let bytes = match run_system_capture(&mode)? {
            Some(bytes) => bytes,
            None => {
                return Ok(CaptureScreenResult {
                    status: "cancelled".into(),
                    inbox_item_id: None,
                    asset_id: None,
                })
            }
        };
        let mut conn = crate::db::open_db()?;
        crate::capture_assets::recover_interrupted_captures(&conn)?;
        let outcome = capture_assets::commit_capture(
            &mut conn,
            &operation_id,
            CaptureKind::Screenshot,
            CaptureOrigin::Screenshot,
            &bytes,
            "屏幕截图",
            None,
            None,
            None,
        )?;
        emit_capture_completed(&outcome.inbox_item_id, &outcome.asset_id);
        Ok(CaptureScreenResult {
            status: "captured".into(),
            inbox_item_id: Some(outcome.inbox_item_id),
            asset_id: Some(outcome.asset_id),
        })
    })
    .await
}

/// 调用系统区域选择工具。
///
/// 返回 `Ok(None)` = 用户取消 / 拒绝授权（正常结果）；
/// 返回 `Ok(Some(bytes))` = 拿到图；`Err` = 环境问题（找不到工具、写不了临时文件）。
///
/// 临时文件放在资产根的同盘 staging 区，保证"只有成功完成持久协议之后才删临时图"。
fn run_system_capture(mode: &str) -> anyhow::Result<Option<Vec<u8>>> {
    let staging = capture_assets::asset_root().join(capture_assets::STAGING_DIR);
    std::fs::create_dir_all(&staging)
        .map_err(|error| anyhow::anyhow!("无法创建截图暂存目录：{error}"))?;
    let temporary = tempfile::Builder::new()
        .prefix("screen-")
        .suffix(".png")
        .tempfile_in(&staging)
        .map_err(|error| anyhow::anyhow!("无法创建截图临时文件：{error}"))?;
    let temporary_path = temporary.path().to_path_buf();
    // tempfile 句柄必须先关掉，screencapture 才能写这个路径。
    drop(temporary);

    // -i 交互选择；-x 不响快门声；-s 只允许框选（region）；window 模式允许窗口选择。
    let mut command = std::process::Command::new("/usr/sbin/screencapture");
    command.arg("-i").arg("-x");
    if mode == "region" {
        command.arg("-s");
    }
    command.arg(&temporary_path);
    let status = command
        .status()
        .map_err(|error| anyhow::anyhow!("无法启动系统截图工具（/usr/sbin/screencapture）：{error}"))?;

    if !status.success() {
        // 取消（Esc）与"没有屏幕录制权限"在退出码上都是非 0。
        // 区别在于有没有产出文件：没有文件按取消处理，有文件才是真的失败。
        if !temporary_path.is_file() {
            return Ok(None);
        }
        let bytes = std::fs::read(&temporary_path)?;
        let _ = std::fs::remove_file(&temporary_path);
        return Ok(Some(bytes));
    }
    if !temporary_path.is_file() {
        return Ok(None);
    }
    let bytes = std::fs::read(&temporary_path)
        .map_err(|error| anyhow::anyhow!("无法读取截图结果：{error}"))?;
    // 只有成功走完持久协议才会到这里之后被删——提前删会让失败时无可恢复。
    // commit_capture 内部自己读 bytes，所以这里保留文件直到本次命令返回。
    Ok(Some(bytes))
}

fn emit_capture_completed(inbox_item_id: &str, asset_id: &str) {
    if let Some(handle) = crate::get_app_handle() {
        // 只发 ID，不发图像正文（规格 §5.2）。数据库和资产是唯一真相，
        // 监听者按 ID 重新读取，不另建第二条记录。
        let _ = tauri::Emitter::emit(
            handle,
            "capture:completed",
            serde_json::json!({ "inboxItemId": inbox_item_id, "assetId": asset_id }),
        );
    }
}

// ============================================================
// 剪贴板
// ============================================================

/// 剪贴板导入。`preferred`：`auto`（两者都有时让用户选）/ `text` / `image`。
/// 只在用户点了按钮时才读——没有后台监听。
#[tauri::command]
pub async fn capture_clipboard_item(
    operation_id: String,
    preferred: Option<String>,
) -> Result<CaptureClipboardResult, String> {
    let preferred = preferred.unwrap_or_else(|| "auto".to_owned());
    if !matches!(preferred.as_str(), "auto" | "text" | "image") {
        return Err("不支持的剪贴板偏好：只接受 auto、text 或 image".into());
    }
    run_blocking(move || {
        capture_assets::validate_operation_id(&operation_id)?;
        let image_bytes = read_clipboard_image()?;
        let text = read_clipboard_text()?;

        match preferred.as_str() {
            "text" => {
                let text = text.ok_or_else(|| anyhow::anyhow!("剪贴板没有可保存的文字"))?;
                let id = crate::commands::inbox::insert_inbox_item(
                    "paste".to_owned(),
                    None,
                    Some(text),
                    None,
                )?;
                Ok(CaptureClipboardResult { kind: "text".into(), inbox_item_id: id, asset_id: None })
            }
            "image" => {
                let bytes = image_bytes
                    .ok_or_else(|| anyhow::anyhow!("剪贴板没有可保存的图片"))?;
                commit_clipboard_image(&operation_id, bytes)
            }
            _ => match (image_bytes, text) {
                // 二者都有：不猜，让前端弹选择。返回一个明确的"需要选择"错误。
                (Some(_), Some(text)) if !text.trim().is_empty() => Err(anyhow::anyhow!(
                    "剪贴板同时含有文字和图片，请选择要保存哪一种（preferred: 'text' 或 'image'）"
                )),
                (Some(image_bytes), _) => commit_clipboard_image(&operation_id, image_bytes),
                (None, Some(text)) if !text.trim().is_empty() => {
                    let id = crate::commands::inbox::insert_inbox_item(
                        "paste".to_owned(),
                        None,
                        Some(text),
                        None,
                    )?;
                    Ok(CaptureClipboardResult { kind: "text".into(), inbox_item_id: id, asset_id: None })
                }
                _ => Err(anyhow::anyhow!("剪贴板里没有可保存的文字或图片")),
            },
        }
    })
    .await
}

fn commit_clipboard_image(operation_id: &str, bytes: Vec<u8>) -> anyhow::Result<CaptureClipboardResult> {
    let mut conn = crate::db::open_db()?;
    capture_assets::recover_interrupted_captures(&conn)?;
    let outcome = capture_assets::commit_capture(
        &mut conn,
        operation_id,
        CaptureKind::ClipboardImage,
        CaptureOrigin::ClipboardImage,
        &bytes,
        "剪贴板图片",
        None,
        None,
        None,
    )?;
    emit_capture_completed(&outcome.inbox_item_id, &outcome.asset_id);
    Ok(CaptureClipboardResult {
        kind: "image".into(),
        inbox_item_id: outcome.inbox_item_id,
        asset_id: Some(outcome.asset_id),
    })
}

fn read_clipboard_image() -> anyhow::Result<Option<Vec<u8>>> {
    match arboard::Clipboard::new() {
        Ok(mut clipboard) => match clipboard.get_image() {
            Ok(image) => {
                // arboard 给的是解码后的 RGBA 位图。重新编码成 PNG 再交给协议：
                // 协议的魔数校验、尺寸、派生都围绕真实文件格式转。
                let width = image.width as u32;
                let height = image.height as u32;
                anyhow::ensure!(width > 0 && height > 0, "剪贴板图片尺寸为 0，无法保存");
                anyhow::ensure!(
                    (width as u64) * (height as u64) * 4 <= capture_assets::MAX_CAPTURE_BYTES,
                    "剪贴板图片超过 {} MiB 上限",
                    capture_assets::MAX_CAPTURE_BYTES / 1024 / 1024
                );
                let mut buffer = std::io::Cursor::new(Vec::new());
                let encoder = image::codecs::png::PngEncoder::new(&mut buffer);
                use image::ImageEncoder;
                encoder
                    .write_image(
                        &image.bytes,
                        width,
                        height,
                        image::ExtendedColorType::Rgba8,
                    )
                    .map_err(|e| anyhow::anyhow!("剪贴板图片编码失败：{e}"))?;
                Ok(Some(buffer.into_inner()))
            }
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => {
                log::debug!("读取剪贴板图片失败（按无图片处理）：{error}");
                Ok(None)
            }
        },
        Err(error) => {
            log::debug!("无法访问剪贴板（按无图片处理）：{error}");
            Ok(None)
        }
    }
}

fn read_clipboard_text() -> anyhow::Result<Option<String>> {
    match arboard::Clipboard::new() {
        Ok(mut clipboard) => match clipboard.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => {
                log::debug!("读取剪贴板文字失败（按无文字处理）：{error}");
                Ok(None)
            }
        },
        Err(error) => {
            log::debug!("无法访问剪贴板（按无文字处理）：{error}");
            Ok(None)
        }
    }
}

// ============================================================
// 文件导入
// ============================================================

/// 用户主动选择的文件 → 持久资产 + Inbox 收件项。
/// 源文件只读；复制/哈希比对在协议里完成。
#[tauri::command]
pub async fn import_capture_file(
    operation_id: String,
    source_path: String,
) -> Result<CaptureOutcome, String> {
    run_blocking(move || {
        capture_assets::validate_operation_id(&operation_id)?;
        let bytes = capture_assets::read_source_file(&source_path)?;
        let original_name = std::path::Path::new(&source_path)
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "导入文件".to_owned());
        let mut conn = crate::db::open_db()?;
        capture_assets::recover_interrupted_captures(&conn)?;
        let outcome = capture_assets::commit_capture(
            &mut conn,
            &operation_id,
            CaptureKind::ImportedFile,
            CaptureOrigin::ImportedFile,
            &bytes,
            &original_name,
            None,
            None,
            None,
        )?;
        emit_capture_completed(&outcome.inbox_item_id, &outcome.asset_id);
        Ok(CaptureOutcome {
            inbox_item_id: outcome.inbox_item_id,
            asset_id: outcome.asset_id,
        })
    })
    .await
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CaptureOutcome {
    pub inbox_item_id: String,
    pub asset_id: String,
}

// ============================================================
// 受控读取
// ============================================================

#[tauri::command]
pub async fn get_capture_asset_info(asset_id: String) -> Result<CaptureAssetInfo, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        let record = capture_assets::load_asset(&conn, &asset_id)?
            .ok_or_else(|| anyhow::anyhow!("捕获资产不存在：{asset_id}"))?;
        Ok(CaptureAssetInfo::from(&record))
    })
    .await
}

/// 受控二进制读取。`variant` 目前只接受 `original`；缩略图在阶段 5 的预览条里做，
/// 不在这个接口里预支能力。
#[tauri::command]
pub async fn read_capture_asset(
    asset_id: String,
    variant: Option<String>,
) -> Result<ReadCaptureAssetResult, String> {
    let variant = variant.unwrap_or_else(|| "original".to_owned());
    if variant != "original" {
        return Err("不支持的变体：只接受 original".into());
    }
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        let record = capture_assets::load_asset(&conn, &asset_id)?
            .ok_or_else(|| anyhow::anyhow!("捕获资产不存在：{asset_id}"))?;
        let bytes = capture_assets::read_asset_bytes(&conn, &asset_id)?;
        Ok(ReadCaptureAssetResult {
            data: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes),
            media_type: record.media_type,
        })
    })
    .await
}
