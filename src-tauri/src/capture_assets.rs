//! 统一捕获资产：把"落盘"与"写库"之间那段无法单事务提交的间隙变成可恢复状态机。
//!
//! V2 规格 §4.1 的五步协议在这里落地：
//!   1. 客户端 `operation_id`，后端校验长度和格式；durable 操作记录（`preparing`）；
//!      资产 ID 随机生成，**不把用户原文件名当路径**。
//!   2. 在 Casy 管理根内**同盘**临时目录写入/复制；校验内容、字节数、哈希；flush/fsync；
//!      再 rename 到最终路径。
//!   3. 单事务写 `capture_assets` + `inbox_items` + `inbox_capture_meta` + 操作回执，
//!      提交后返回 inbox ID + asset ID。重复同一 operation ID 返回同一结果，
//!      参数冲突返回明确错误。
//!   4. 启动恢复（`recover_interrupted_captures`）：未提交的安全残留清理/标记；
//!      已提交但文件缺失标 `missing_since`，不返回成功、不删别的引用。
//!   5. 源文件变化/复制失败/磁盘不足/DB 提交失败 → 界面拿到失败，不修改源文件，
//!      不产生一条不可打开的成功收件项。
//!
//! 路径口径：资产放在 `documents_root()/capture-assets/<asset_id>/<asset_id>.<ext>`。
//! `documents_root()` 已被 `portable_backup::collect_roots` 收集，因此天然进完整备份；
//! 库里只存**相对** `documents_root()` 的路径，恢复到别的根目录时天然成立，
//! 不需要（也不应该）让 `relocate_database` 去改写它。

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

/// 资产根目录名（相对 documents_root）。
pub const CAPTURE_ASSET_DIR: &str = "capture-assets";
/// 受控 staging 目录名（相对资产根）。同盘 → rename 是原子的。
pub const STAGING_DIR: &str = ".staging";

/// 单资产字节上限。与 `tools/casy-doc-engine/src/assets.rs` 的 `MAX_ASSET_BYTES` 对齐：
/// 两处不一致会让"知识另存"在导入侧放行、在知识侧被拒。
pub const MAX_CAPTURE_BYTES: u64 = 32 * 1024 * 1024;

/// operation ID 长度区间。够长以抗碰撞，够短以拒绝把整段正文塞进来的误用。
pub const MIN_OPERATION_ID_LEN: usize = 8;
pub const MAX_OPERATION_ID_LEN: usize = 128;

/// 允许的图片 MIME 白名单。**必须与真实魔数一致**——扩展名不算证据。
pub const SUPPORTED_MEDIA_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/heic",
    "image/heif",
];

/// 资产来源。写进 `capture_assets.origin`，也用于 GC 与备份核对。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum CaptureOrigin {
    /// 用户主动触发的屏幕截图。
    Screenshot,
    /// 用户主动从剪贴板导入的图片。
    ClipboardImage,
    /// 用户主动导入的文件。
    ImportedFile,
    /// 便签里的图片。
    StickyImage,
    /// 标注派生物（箭头/矩形/画笔/文字叠在原图上）。
    Annotation,
}

impl CaptureOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            CaptureOrigin::Screenshot => "captured",
            CaptureOrigin::ClipboardImage => "clipboard_image",
            CaptureOrigin::ImportedFile => "imported_file",
            CaptureOrigin::StickyImage => "sticky_image",
            CaptureOrigin::Annotation => "annotation",
        }
    }
}

/// 捕获种类。写进 `inbox_capture_meta.capture_kind`，前端"截图/图片"筛选的依据。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum CaptureKind {
    Screenshot,
    ClipboardImage,
    ImportedFile,
}

impl CaptureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CaptureKind::Screenshot => "screenshot",
            CaptureKind::ClipboardImage => "clipboard_image",
            CaptureKind::ImportedFile => "imported_file",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "screenshot" => Some(CaptureKind::Screenshot),
            "clipboard_image" => Some(CaptureKind::ClipboardImage),
            "imported_file" => Some(CaptureKind::ImportedFile),
            _ => None,
        }
    }
}

/// 一次成功导入的结果。前端只需要这两个 ID，不需要任何路径。
#[derive(Debug, Clone)]
pub struct CaptureOutcome {
    pub inbox_item_id: String,
    pub asset_id: String,
    /// 是否重复了同一 operation ID（前端据此显示"已保存过，不重复创建"）。
    pub replayed: bool,
}

#[derive(Debug, Clone)]
pub struct CaptureAssetRecord {
    pub id: String,
    pub relative_path: String,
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
}

/// 校验客户端 operation ID：非空、长度有界、只含安全字符。
/// 拒绝带路径分隔符或控制字符的值——它最终会成为 staging 目录名的一部分。
pub fn validate_operation_id(operation_id: &str) -> Result<()> {
    if operation_id.is_empty() {
        bail!("缺少操作标识（operationId）：请为每次捕获生成一个唯一 ID");
    }
    if operation_id.len() < MIN_OPERATION_ID_LEN {
        bail!("操作标识过短：至少 {MIN_OPERATION_ID_LEN} 个字符");
    }
    if operation_id.len() > MAX_OPERATION_ID_LEN {
        bail!("操作标识过长：最多 {MAX_OPERATION_ID_LEN} 个字符");
    }
    if !operation_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("操作标识含有非法字符：只允许字母、数字、- 和 _");
    }
    Ok(())
}

/// 资产根目录（绝对路径）。不创建——见 [`asset_root_created`]。
pub fn asset_root() -> PathBuf {
    crate::runtime_paths::documents_root().join(CAPTURE_ASSET_DIR)
}

fn asset_root_created() -> Result<PathBuf> {
    let root = asset_root();
    std::fs::create_dir_all(&root)
        .with_context(|| format!("无法创建捕获资产目录 {}", root.display()))?;
    Ok(root)
}

/// 某个资产的绝对路径。调用方必须先确认资产存在（`asset_exists`）。
pub fn asset_absolute_path(relative_path: &str) -> PathBuf {
    asset_root().join(relative_path)
}

fn staging_root() -> PathBuf {
    asset_root().join(STAGING_DIR)
}

/// 由魔数推断 MIME。**扩展名、用户提供的类型一律不作为证据**：
/// 把 JPEG 改名成 .png 是规格明令禁止的"伪装"。
pub fn sniff_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 {
        return None;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    // ISO-BMFF：ftyp 后面四个字符是品牌。heic/heif/mif1/msf1 都算 HEIF 家族。
    if &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"heic" || brand == b"heix" || brand == b"hevc" || brand == b"heim"
            || brand == b"heis" || brand == b"mif1" || brand == b"msf1" || brand == b"mif2"
        {
            return Some("image/heic");
        }
    }
    None
}

/// MIME → 落盘扩展名。HEIC 家族统一 `.heic`，由后续派生步骤再转真正的 PNG。
pub fn extension_for(media_type: &str) -> &'static str {
    match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/heic" | "image/heif" => "heic",
        _ => "bin",
    }
}

/// 校验内容并返回 (media_type, width, height)。
/// 尺寸用最小解析器就地取，不引入重依赖；取不到尺寸不阻断（标注/预览按原图比例缩放）。
pub fn inspect_image(bytes: &[u8]) -> Result<(&'static str, Option<u32>, Option<u32>)> {
    if bytes.is_empty() {
        bail!("内容为空：没有可保存的图像数据");
    }
    if bytes.len() as u64 > MAX_CAPTURE_BYTES {
        bail!(
            "文件超过 {} MiB 上限：无法作为捕获资产保存",
            MAX_CAPTURE_BYTES / 1024 / 1024
        );
    }
    let media_type = sniff_media_type(bytes)
        .ok_or_else(|| anyhow!("无法识别的图像格式：只接受 PNG/JPEG/GIF/WebP/BMP/HEIC"))?;
    let dimensions = match media_type {
        "image/png" => png_dimensions(bytes),
        "image/jpeg" => jpeg_dimensions(bytes),
        // GIF / WebP / BMP / HEIC 的尺寸留给预览层按原图比例处理，
        // 不为它们在协议里再加四个解析器。
        _ => None,
    };
    Ok((media_type, dimensions.map(|(w, _)| w), dimensions.map(|(_, h)| h)))
}

/// 从原始文件名取扩展名：只留 `[A-Za-z0-9]`、限长 8、转小写，取不到给 `bin`。
///
/// 用户文件名不可信——`..`、超长串、控制字符、全角点都可能出现，而这个值会
/// 被拼进落盘路径。洗干净之后它只是"给人看的后缀"，不参与任何安全判断
/// （真正的类型永远由 `sniff_media_type` 的魔数决定）。
fn extension_from_name(original_name: &str) -> String {
    let raw = std::path::Path::new(original_name)
        .extension()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    let cleaned: String = raw
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    if cleaned.is_empty() { "bin".to_owned() } else { cleaned }
}

/// 导入文件的校验，返回 (media_type, width, height, extension)。
///
/// **为什么导入文件要放宽到非图像**：收件箱的文件入口本来就是给传票、代理词、
/// 证据目录这些 PDF 用的——`add_inbox_item('file', path)` 从来不问内容类型。
/// 如果 `import_capture_file` 只收图片，用户把一个 PDF 拖到收件箱拖放区只会拿到
/// "无法识别的图像格式"，而同一个文件从托盘"添加文件"却能进库：同一条产品路径
/// 两种能力，用户会以为是拖放坏了。
///
/// 截图与剪贴板仍必须是图像（`inspect_image`）——那是用户预期里的"图"。
pub fn inspect_import(
    bytes: &[u8],
    original_name: &str,
) -> Result<(&'static str, Option<u32>, Option<u32>, String)> {
    if bytes.is_empty() {
        bail!("内容为空：没有可保存的文件数据");
    }
    if bytes.len() as u64 > MAX_CAPTURE_BYTES {
        bail!(
            "文件超过 {} MiB 上限：无法作为捕获资产保存",
            MAX_CAPTURE_BYTES / 1024 / 1024
        );
    }
    if let Some(media_type) = sniff_media_type(bytes) {
        let dimensions = match media_type {
            "image/png" => png_dimensions(bytes),
            "image/jpeg" => jpeg_dimensions(bytes),
            _ => None,
        };
        return Ok((
            media_type,
            dimensions.map(|(w, _)| w),
            dimensions.map(|(_, h)| h),
            extension_for(media_type).to_owned(),
        ));
    }
    Ok((
        "application/octet-stream",
        None,
        None,
        extension_from_name(original_name),
    ))
}

/// PNG 尺寸：IHDR 在偏移 16，宽高各 4 字节大端。
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((width, height))
}

/// JPEG 尺寸：遍历 SOFn 标记。只认基线/渐进两类，取不到就返回 None。
pub fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
    }
    let mut index = 2usize;
    while index + 9 < bytes.len() {
        if bytes[index] != 0xFF {
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        // 独立填充字节
        if marker == 0xFF {
            index += 1;
            continue;
        }
        // SOS 之后就是熵编码数据，没有更多头可读
        if marker == 0xDA {
            return None;
        }
        let segment_len = u16::from_be_bytes([bytes[index + 2], bytes[index + 3]]) as usize;
        if segment_len < 2 {
            return None;
        }
        // SOF0/SOF1/SOF2 带尺寸
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            if index + 9 > bytes.len() {
                return None;
            }
            let height = u16::from_be_bytes([bytes[index + 5], bytes[index + 6]]) as u32;
            let width = u16::from_be_bytes([bytes[index + 7], bytes[index + 8]]) as u32;
            return Some((width, height));
        }
        index += 2 + segment_len;
    }
    None
}

/// 字节内容的 SHA-256（小写十六进制）。`pub(crate)`：多目标另存要把"复制进案卷的
/// 结果"和"登记过的资产哈希"对一次，不能各自再实现一遍摘要。
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// 已落盘文件的 SHA-256。复用 `document_pipeline` 那份流式实现（1 MiB 缓冲），
/// 不在第二个地方再写一遍哈希循环。
pub use crate::document_pipeline::sha256_file;

/// 同盘 staging：写文件、flush、fsync。目录建在资产根下面，与最终路径同一卷。
fn stage_bytes(operation_id: &str, bytes: &[u8], extension: &str) -> Result<PathBuf> {
    asset_root_created()?;
    let staging = staging_root();
    std::fs::create_dir_all(&staging)?;
    let operation_staging = staging.join(operation_id);
    // 上一次同 ID 的残留先清掉：宁可重来，不要把旧字节当成这次的成果。
    if operation_staging.exists() {
        std::fs::remove_dir_all(&operation_staging).ok();
    }
    std::fs::create_dir_all(&operation_staging)?;
    let staged = operation_staging.join(format!("payload.{extension}"));
    write_and_sync(&staged, bytes)?;
    Ok(staged)
}

/// 写入 + fsync。`sync_all` 失败要传播：规格 §4.1.2 明确要求 flush/fsync，
/// 静默丢掉它等于把"已持久"建立在一个未 flush 的页缓存上。
fn write_and_sync(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .with_context(|| format!("无法写入 {}", path.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("写入 {} 失败", path.display()))?;
    file.sync_all()
        .with_context(|| format!("落盘 {} 失败", path.display()))?;
    Ok(())
}

/// 把 staged 文件 rename 到最终路径，并 fsync 父目录（让 rename 本身持久）。
fn promote(staged: &Path, final_path: &Path) -> Result<()> {
    if let Some(parent) = final_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if final_path.exists() {
        // 内容寻址 + 随机 ID：撞名只可能是上一次同 ID 的成功残留。
        // 校验字节一致后当作同一资产，否则报错让人工介入，不静默覆盖。
        let existing = std::fs::read(final_path)?;
        let incoming = std::fs::read(staged)?;
        if existing != incoming {
            bail!("目标资产已存在且内容不同：{}", final_path.display());
        }
    } else {
        std::fs::rename(staged, final_path)
            .with_context(|| format!("无法把暂存文件移至 {}", final_path.display()))?;
        if let Some(parent) = final_path.parent() {
            sync_dir(parent)?;
        }
    }
    Ok(())
}

/// fsync 目录：POSIX 上让 rename 持久化。平台不支持时不算失败（Windows 语义不同）。
fn sync_dir(path: &Path) -> Result<()> {
    match std::fs::File::open(path) {
        Ok(dir) => {
            if let Err(error) = dir.sync_all() {
                log::debug!("目录 fsync 失败（平台可能不支持）：{error}");
            }
        }
        Err(error) => log::debug!("打开目录做 fsync 失败：{error}"),
    }
    Ok(())
}

/// 参数指纹：同一 operation ID 下判断"是不是同一次请求"。
/// 只放语义字段，不放时间戳之类每次都变的东西。
fn params_fingerprint(kind: &str, original_name: &str, origin: CaptureOrigin) -> String {
    serde_json::json!({
        "kind": kind,
        "originalName": original_name,
        "origin": origin.as_str(),
    })
    .to_string()
}

/// 读取一次已提交操作的结果（幂等重试的返回）。
fn committed_outcome(
    conn: &Connection,
    operation_id: &str,
) -> Result<Option<(CaptureOutcome, String)>> {
    let row = conn
        .query_row(
            "SELECT inbox_item_id, asset_id, params_json FROM capture_operations
             WHERE operation_id=?1 AND state='committed'",
            params![operation_id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    match row {
        Some((Some(inbox_item_id), Some(asset_id), params_json)) => Ok(Some((
            CaptureOutcome {
                inbox_item_id,
                asset_id,
                replayed: true,
            },
            params_json,
        ))),
        _ => Ok(None),
    }
}

/// 把 staging 里的字节提交为"一条 Inbox 收件项 + 一个资产"。
///
/// 这是整个协议的核心。调用方负责产出 `bytes`（截图结果、剪贴板图片、文件副本），
/// 这里负责校验、落盘、写库、幂等和失败清理。
///
/// 参数九个，超过 clippy 的 7 个上限——这里选择 `allow` 而不是硬塞一个 options 结构：
/// 这些参数全部是这次捕获的**事实**（谁发起、什么种类、从哪来、原图是谁），
/// 拆成结构体只会让三个调用点各自多一层构造，而规格 §4.1 的五步协议本来就
/// 需要它们同时在作用域里。真正该防的是"部分参数可默认导致的静默错误"，
/// 那由 `validate_operation_id` 和参数指纹负责。
#[allow(clippy::too_many_arguments)]
pub fn commit_capture(
    conn: &mut Connection,
    operation_id: &str,
    kind: CaptureKind,
    origin: CaptureOrigin,
    bytes: &[u8],
    original_name: &str,
    origin_label: Option<&str>,
    title: Option<&str>,
    original_asset_id: Option<&str>,
) -> Result<CaptureOutcome> {
    validate_operation_id(operation_id)?;
    let safe_original_name = sanitize_original_name(original_name);
    // 导入文件允许非图像（PDF/文书/压缩包）；截图与剪贴板必须是图像。
    // 原来这里一律走 inspect_image，结果是一个 PDF 拖进收件箱只会拿到
    // "无法识别的图像格式"——而同一个文件走托盘导入却能进库。
    let (media_type, width, height, extension) = if matches!(kind, CaptureKind::ImportedFile) {
        inspect_import(bytes, &safe_original_name)?
    } else {
        let (media_type, width, height) = inspect_image(bytes)?;
        (media_type, width, height, extension_for(media_type).to_owned())
    };
    let fingerprint = params_fingerprint(kind.as_str(), &safe_original_name, origin);

    // ① 幂等 / 冲突判定在任何写动作之前。
    if let Some((outcome, stored_params)) = committed_outcome(conn, operation_id)? {
        if stored_params != fingerprint {
            bail!(
                "同一操作标识已用于另一次捕获（参数不同）。如需再保存一份，请换新的 operationId"
            );
        }
        // 已提交过：确认资产还在。文件缺失要说清楚，不能返回成功。
        if !asset_present(conn, &outcome.asset_id)? {
            bail!("该捕获此前已保存，但资产文件已缺失：请重新捕获（原 assetId {}）", outcome.asset_id);
        }
        return Ok(outcome);
    }

    // ② durable 操作记录（preparing）。此后任何一步失败都能被恢复流程看见。
    let now = crate::db::now_local();
    conn.execute(
        "INSERT INTO capture_operations(operation_id, kind, state, params_json, error, created_at, updated_at)
         VALUES(?1,?2,'preparing',?3,NULL,?4,?4)
         ON CONFLICT(operation_id) DO UPDATE SET state='preparing', error=NULL, updated_at=?4",
        params![operation_id, kind.as_str(), fingerprint, now],
    )?;

    // ③ staging：同盘临时目录 + fsync。
    let staged = match stage_bytes(operation_id, bytes, &extension) {
        Ok(path) => path,
        Err(error) => {
            mark_operation_failed(conn, operation_id, &error.to_string()).ok();
            return Err(error);
        }
    };

    let asset_id = crate::db::new_id();
    let sha256 = sha256_hex(bytes);
    let relative_path = format!("{CAPTURE_ASSET_DIR}/{asset_id}/{asset_id}.{extension}");
    let final_path = asset_absolute_path(&relative_path);

    if let Err(error) = promote(&staged, &final_path) {
        cleanup_staging(operation_id);
        mark_operation_failed(conn, operation_id, &error.to_string()).ok();
        return Err(error);
    }
    // promote 之后 staging 目录已空；顺手删掉，别让恢复流程反复面对它。
    cleanup_staging(operation_id);

    // ④ 单事务：资产 + 收件项 + 捕获元数据 + 操作回执。
    let inbox_item_id = crate::db::new_id();
    let inbox_title = title
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| derive_title(&safe_original_name, kind));
    let now = crate::db::now_local();
    let write = (|| -> Result<()> {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO capture_assets(id, relative_path, media_type, original_name, sha256,
                                         byte_size, width, height, origin, original_asset_id, created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                asset_id,
                relative_path,
                media_type,
                safe_original_name,
                sha256,
                bytes.len() as i64,
                width.map(i64::from),
                height.map(i64::from),
                origin.as_str(),
                original_asset_id,
                now,
            ],
        )?;
        tx.execute(
            "INSERT INTO inbox_items(id, source_type, title, content_text, source_path, status, created_at)
             VALUES(?1,'file',?2,'',?3,'pending',?4)",
            params![inbox_item_id, inbox_title, final_path.to_string_lossy(), now],
        )?;
        tx.execute(
            "INSERT INTO inbox_capture_meta(inbox_item_id, asset_id, capture_kind, captured_at, origin_label, original_asset_id)
             VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                inbox_item_id,
                asset_id,
                kind.as_str(),
                now,
                origin_label,
                original_asset_id,
            ],
        )?;
        tx.execute(
            "UPDATE capture_operations SET state='committed', asset_id=?2, inbox_item_id=?3, updated_at=?4
             WHERE operation_id=?1",
            params![operation_id, asset_id, inbox_item_id, now],
        )?;
        tx.commit()?;
        Ok(())
    })();

    if let Err(error) = write {
        // DB 提交失败：刚 promote 出去的文件成了孤儿。删掉它，别留一个没人引用的资产；
        // 收件项和资产行都没提交，所以没有"不可打开的成功收件项"。
        let _ = std::fs::remove_file(&final_path);
        mark_operation_failed(conn, operation_id, &error.to_string()).ok();
        return Err(error);
    }

    Ok(CaptureOutcome {
        inbox_item_id,
        asset_id,
        replayed: false,
    })
}

/// 派生资产（标注图）的写入。
///
/// 与 `commit_capture` 共用同一套 staging → fsync → rename → 单事务协议，
/// 但**不建收件项**：标注图是某个已存在收件项/资产的加工产物，不是新的捕获。
/// `original_asset_id` 一定非空——没有原图的"标注"没有意义（规格 §7
/// 「保留原始及标注版本的关系」）。
///
/// 原图的一个字节都不动：写的是新路径 `capture-assets/<new id>/<new id>.png`。
/// 用户画满箭头之后照样能调出没画箭头的原版。
pub fn commit_derived_asset(
    conn: &mut Connection,
    operation_id: &str,
    kind: &str,
    bytes: &[u8],
    original_name: &str,
    original_asset_id: Option<&str>,
) -> Result<DerivedAssetOutcome> {
    validate_operation_id(operation_id)?;
    anyhow::ensure!(
        original_asset_id.is_some_and(|value| !value.trim().is_empty()),
        "派生资产必须指向原图"
    );
    let safe_original_name = sanitize_original_name(original_name);
    // 派生图一律按图像验：标注导出的是 PNG，走 inspect_image 会按魔数判类型，
    // 一个被改名成 .png 的 JPEG 在这里就会以"无法识别的图像格式"失败，
    // 而不是等到读取时 checksum 对不上。
    let (media_type, width, height) = inspect_image(bytes)?;
    let extension = extension_for(media_type).to_owned();

    // 幂等：同一个 operationId 回到同一个资产，不产生第二张一模一样的图。
    if let Some((asset_id, _)) = committed_derived_outcome(conn, operation_id, kind)? {
        return Ok(DerivedAssetOutcome { asset_id, replayed: true });
    }

    let now = crate::db::now_local();
    conn.execute(
        "INSERT INTO capture_operations(operation_id, kind, state, params_json, error, created_at, updated_at)
         VALUES(?1,?2,'preparing',?3,NULL,?4,?4)
         ON CONFLICT(operation_id) DO UPDATE SET state='preparing', error=NULL, updated_at=?4",
        params![operation_id, kind, format!("{{\"originalAssetId\":{}}}", serde_json::to_string(&original_asset_id)?), now],
    )?;

    let staged = match stage_bytes(operation_id, bytes, &extension) {
        Ok(path) => path,
        Err(error) => {
            mark_operation_failed(conn, operation_id, &error.to_string()).ok();
            return Err(error);
        }
    };
    let asset_id = crate::db::new_id();
    let sha256 = sha256_hex(bytes);
    let relative_path = format!("{CAPTURE_ASSET_DIR}/{asset_id}/{asset_id}.{extension}");
    let final_path = asset_absolute_path(&relative_path);
    if let Err(error) = promote(&staged, &final_path) {
        cleanup_staging(operation_id);
        mark_operation_failed(conn, operation_id, &error.to_string()).ok();
        return Err(error);
    }
    cleanup_staging(operation_id);

    let now = crate::db::now_local();
    let write = (|| -> Result<()> {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO capture_assets(id, relative_path, media_type, original_name, sha256,
                                         byte_size, width, height, origin, original_asset_id, created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'annotation',?9,?10)",
            params![
                asset_id,
                relative_path,
                media_type,
                safe_original_name,
                sha256,
                bytes.len() as i64,
                width.map(i64::from),
                height.map(i64::from),
                original_asset_id,
                now,
            ],
        )?;
        tx.execute(
            "UPDATE capture_operations SET state='committed', asset_id=?2, inbox_item_id=NULL, updated_at=?3
             WHERE operation_id=?1",
            params![operation_id, asset_id, now],
        )?;
        tx.commit()?;
        Ok(())
    })();
    if let Err(error) = write {
        let _ = std::fs::remove_file(&final_path);
        mark_operation_failed(conn, operation_id, &error.to_string()).ok();
        return Err(error);
    }
    Ok(DerivedAssetOutcome { asset_id, replayed: false })
}

/// 派生资产的幂等查询。与 `committed_outcome` 的区别是它**不要** inbox_item_id
/// ——派生资产没有收件项。
fn committed_derived_outcome(
    conn: &Connection,
    operation_id: &str,
    kind: &str,
) -> Result<Option<(String, String)>> {
    let row = conn
        .query_row(
            "SELECT o.asset_id, o.params_json FROM capture_operations o
             WHERE o.operation_id=?1 AND o.kind=?2 AND o.state='committed' AND o.asset_id IS NOT NULL",
            params![operation_id, kind],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    Ok(row)
}

/// 派生资产的写入结果。
#[derive(Debug, Clone)]
pub struct DerivedAssetOutcome {
    pub asset_id: String,
    pub replayed: bool,
}

/// 收件项标题：有证据用证据，没有就明说这是截图/导入文件。
fn derive_title(original_name: &str, kind: CaptureKind) -> String {
    let trimmed = original_name.trim();
    if !trimmed.is_empty() && trimmed != "未命名" {
        return truncate_title(trimmed);
    }
    match kind {
        CaptureKind::Screenshot => "屏幕截图".to_owned(),
        CaptureKind::ClipboardImage => "剪贴板图片".to_owned(),
        CaptureKind::ImportedFile => "导入文件".to_owned(),
    }
}

fn truncate_title(value: &str) -> String {
    let mut out = String::new();
    for (index, character) in value.chars().enumerate() {
        if index >= 120 {
            break;
        }
        out.push(character);
    }
    out
}

/// 原名清洗：去掉路径分隔符与控制字符。它只用于**展示和标签**，
/// 从不参与路径拼接（路径一律用随机 asset ID）。
pub fn sanitize_original_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| name.to_owned());
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '/' | '\\' | ':') { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "未命名".to_owned()
    } else {
        truncate_title(trimmed)
    }
}

fn mark_operation_failed(conn: &Connection, operation_id: &str, error: &str) -> Result<()> {
    conn.execute(
        "UPDATE capture_operations SET state='failed', error=?2, updated_at=?3 WHERE operation_id=?1",
        params![operation_id, error, crate::db::now_local()],
    )?;
    Ok(())
}

fn cleanup_staging(operation_id: &str) {
    let path = staging_root().join(operation_id);
    if path.exists() {
        std::fs::remove_dir_all(&path).ok();
    }
}

/// 把任意受支持的图像字节**真正解码再编码**成 PNG。
///
/// 规格 §5.3 对「另存到知识」的要求是"保留原始字节并安全解码为真正的 PNG 派生图，
/// 不得把 JPEG/HEIC 直接改扩展名或标为 PNG"。原因很实在：知识的 manifest 与
/// `assets::read` 都只认 PNG 魔数，一个被改名成 `.png` 的 JPEG 会在读取时
/// 以 "checksum mismatch / not a bounded PNG" 炸掉，而那时用户已经以为存好了。
///
/// 已经是 PNG 时原样返回（不重编码——重编码会改变字节，白白多一次有损往返）。
/// 其余格式走"解码 → 重新编码为 PNG"，所以产物一定是真 PNG 魔数。
///
/// `image` crate 的开启特性是 png/jpeg/gif/webp：**BMP 与 HEIC/HEIF 没有解码器**。
/// 对这两种明确报错，让用户先转存为 PNG/JPEG；塞一个打不开的 `.png` 进知识库
/// 比直接失败更糟——那时用户已经以为存好了。
pub fn derive_png(bytes: &[u8]) -> Result<Vec<u8>> {
    let media_type = sniff_media_type(bytes)
        .ok_or_else(|| anyhow!("无法识别的图像格式：只接受 PNG/JPEG/GIF/WebP/BMP/HEIC"))?;
    if media_type == "image/png" {
        return Ok(bytes.to_vec());
    }
    if matches!(media_type, "image/bmp" | "image/heic" | "image/heif") {
        let name = if media_type == "image/bmp" { "BMP" } else { "HEIC/HEIF" };
        bail!(
            "{name} 图像当前无法转换为 PNG（未内置解码器）。请先另存为 PNG、JPEG、GIF 或 WebP 再导入知识库"
        );
    }
    let image = image::load_from_memory(bytes)
        .map_err(|error| anyhow!("图像解码失败（{media_type}）：{error}"))?;
    let mut buffer = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut buffer), image::ImageFormat::Png)
        .map_err(|error| anyhow!("图像转码为 PNG 失败：{error}"))?;
    anyhow::ensure!(!buffer.is_empty(), "PNG 转码结果为空");
    anyhow::ensure!(
        buffer.len() as u64 <= MAX_CAPTURE_BYTES,
        "转码后的 PNG 超过 {} MiB 上限",
        MAX_CAPTURE_BYTES / 1024 / 1024
    );
    Ok(buffer)
}

/// 资产文件是否真的在（按库里的相对路径解析，随根目录变化）。
pub fn asset_present(conn: &Connection, asset_id: &str) -> Result<bool> {
    let relative: Option<String> = conn
        .query_row(
            "SELECT relative_path FROM capture_assets WHERE id=?1",
            params![asset_id],
            |r| r.get(0),
        )
        .optional()?;
    match relative {
        Some(relative) => Ok(asset_absolute_path(&relative).is_file()),
        None => Ok(false),
    }
}

/// 读资产字节（受控读取）。前端只给 asset ID，从不给路径。
pub fn read_asset_bytes(conn: &Connection, asset_id: &str) -> Result<Vec<u8>> {
    let record = load_asset(conn, asset_id)?
        .ok_or_else(|| anyhow!("捕获资产不存在或已清理：{asset_id}"))?;
    let path = asset_absolute_path(&record.relative_path);
    let bytes = std::fs::read(&path)
        .with_context(|| format!("无法读取捕获资产文件 {}", path.display()))?;
    // 读之前存的哈希，读之后再对一次：磁盘上的东西被换掉要能发现。
    if sha256_hex(&bytes) != record.sha256 {
        bail!("捕获资产内容与登记哈希不一致，已拒绝读取：{asset_id}");
    }
    if bytes.len() as i64 != record.byte_size {
        bail!("捕获资产字节数与登记不一致，已拒绝读取：{asset_id}");
    }
    Ok(bytes)
}

pub fn load_asset(conn: &Connection, asset_id: &str) -> Result<Option<CaptureAssetRecord>> {
    conn.query_row(
        "SELECT id, relative_path, media_type, original_name, sha256, byte_size, width, height,
                origin, original_asset_id, missing_since, created_at
         FROM capture_assets WHERE id=?1",
        params![asset_id],
        |r| {
            Ok(CaptureAssetRecord {
                id: r.get(0)?,
                relative_path: r.get(1)?,
                media_type: r.get(2)?,
                original_name: r.get(3)?,
                sha256: r.get(4)?,
                byte_size: r.get(5)?,
                width: r.get(6)?,
                height: r.get(7)?,
                origin: r.get(8)?,
                original_asset_id: r.get(9)?,
                missing_since: r.get(10)?,
                created_at: r.get(11)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// 启动恢复：处理上次进程留下的一半状态。
///
/// 返回 `(清理的 staging 数, 标记缺失的资产数)`。
///
/// 三类残留分开处理：
///  - `preparing` / `staged`：没有任何已提交的收件项指向它 → 清 staging，标 `failed`。
///    用户可以带着同一个 operationId 重试（会重新走完整协议）。
///  - `committed` 但文件不在：标 `missing_since`。**不删行、不动收件项、不返回成功**。
///  - staging 根目录里的孤儿目录（连操作记录都没有）：删掉。它们是失败/崩溃的残留，
///    没有任何数据库行引用，且从不受备份收集（点目录在同名资产根下但独立存在，
///    `collect_roots` 只收目录本身，不会把点目录里的东西算成卷宗原件）。
pub fn recover_interrupted_captures(conn: &Connection) -> Result<(usize, usize)> {
    let now = crate::db::now_local();
    let mut cleaned = 0usize;
    let mut missing = 0usize;

    let interrupted: Vec<String> = {
        let mut statement = conn.prepare(
            "SELECT operation_id FROM capture_operations WHERE state IN ('preparing','staged')",
        )?;
        let rows = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    for operation_id in &interrupted {
        cleanup_staging(operation_id);
        conn.execute(
            "UPDATE capture_operations SET state='failed',
                 error=COALESCE(error, '启动恢复：上次操作未提交，已清理暂存文件'),
                 updated_at=?2
             WHERE operation_id=?1",
            params![operation_id, now],
        )?;
        cleaned += 1;
    }

    // 已提交但文件缺失 → 记 missing_since。只记一次（NULL 才写）。
    let committed_assets: Vec<(String, String)> = {
        let mut statement = conn.prepare(
            "SELECT id, relative_path FROM capture_assets WHERE missing_since IS NULL",
        )?;
        let rows = statement
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    for (asset_id, relative_path) in &committed_assets {
        if !asset_absolute_path(relative_path).is_file() {
            conn.execute(
                "UPDATE capture_assets SET missing_since=?2 WHERE id=?1",
                params![asset_id, now],
            )?;
            missing += 1;
            log::warn!("捕获资产文件缺失，已标记（可重新捕获）：{asset_id} → {relative_path}");
        }
    }

    // 孤儿 staging 目录：没有任何操作记录对应。
    let staging = staging_root();
    if staging.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&staging) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let known: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM capture_operations WHERE operation_id=?1)",
                    params![name],
                    |r| r.get(0),
                )?;
                if !known {
                    std::fs::remove_dir_all(entry.path()).ok();
                    log::info!("清理无主捕获暂存目录：{}", entry.path().display());
                }
            }
        }
    }

    if cleaned > 0 || missing > 0 {
        log::info!("捕获资产启动恢复：清理 {cleaned} 个未提交操作，标记 {missing} 个缺失资产");
    }
    Ok((cleaned, missing))
}

/// 由文件路径导入（用户主动选择的文件）。源文件只读，不改动。
pub fn read_source_file(source_path: &str) -> Result<Vec<u8>> {
    let source = Path::new(source_path);
    anyhow::ensure!(
        source.is_file(),
        "请选择存在的普通文件：{}",
        source.display()
    );
    let bytes = std::fs::read(source)
        .with_context(|| format!("无法读取 {}", source.display()))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1×1 透明 PNG（最小合法 PNG）。
    fn tiny_png() -> Vec<u8> {
        vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // magic
            0x00, 0x00, 0x00, 0x0D, // IHDR length
            0x49, 0x48, 0x44, 0x52, // "IHDR"
            0x00, 0x00, 0x00, 0x01, // width = 1
            0x00, 0x00, 0x00, 0x01, // height = 1
            0x08, 0x06, 0x00, 0x00, 0x00, // bit depth / color type / compression / filter / interlace
            0x1F, 0x15, 0xC4, 0x89, // CRC
            0x00, 0x00, 0x00, 0x00, // IEND length
            0x49, 0x45, 0x4E, 0x44, // "IEND"
            0xAE, 0x42, 0x60, 0x82, // CRC
        ]
    }

    #[test]
    fn png_magic_and_dimensions_are_read_from_the_bytes_not_the_name() {
        let png = tiny_png();
        assert_eq!(sniff_media_type(&png), Some("image/png"));
        assert_eq!(png_dimensions(&png), Some((1, 1)));
    }

    /// 规格明令禁止"把 JPEG 改名成 .png"：内容说了算。
    #[test]
    fn a_jpeg_renamed_to_png_is_still_a_jpeg() {
        // 最小合法 JPEG：SOI + APP0（长度前缀必须真实，否则段长解析会跑飞）+ SOF0 + EOI。
        let mut jpeg = vec![0xFF, 0xD8]; // SOI
        jpeg.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]); // APP0，段长 16（含长度本身）
        jpeg.extend_from_slice(b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00"); // 14 字节载荷
        // SOF0：段长 17、精度 8、高 0x0020=32、宽 0x0040=64
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x20, 0x00, 0x40]);
        jpeg.extend_from_slice(&[0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
        jpeg.extend_from_slice(&[0xFF, 0xD9]); // EOI
        assert_eq!(sniff_media_type(&jpeg), Some("image/jpeg"));
        assert_eq!(extension_for("image/jpeg"), "jpg");
        assert_eq!(jpeg_dimensions(&jpeg), Some((64, 32)));
        assert_eq!(inspect_image(&jpeg).unwrap(), ("image/jpeg", Some(64), Some(32)));
    }

    /// SOS 之后是熵编码数据：解析器必须停手，不能把像素数据当标记乱读。
    #[test]
    fn jpeg_dimensions_stop_at_the_sos_marker() {
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        jpeg.extend_from_slice(b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00");
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
        jpeg.extend_from_slice(&[0xFF; 32]); // 熵编码数据里大量 0xFF 填充字节
        assert_eq!(jpeg_dimensions(&jpeg), None);
    }

    #[test]
    fn unknown_content_is_refused_without_trusting_the_extension() {
        let not_an_image = b"just some text, definitely not an image".to_vec();
        assert_eq!(sniff_media_type(&not_an_image), None);
        assert!(inspect_image(&not_an_image).is_err());
    }

    /// 导入文件必须收 PDF/文书：收件箱的文件入口本来就是给这些用的。
    /// 只走 inspect_image 的话，拖一个 PDF 进收件箱只会拿到"无法识别的图像格式"，
    /// 而同一个文件从托盘导入却能进库。
    #[test]
    fn imported_files_accept_non_images_but_keep_the_size_ceiling() {
        let pdf = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj<</Type/Catalog>>endobj\n".to_vec();
        let (media_type, width, height, extension) = inspect_import(&pdf, "传票.pdf").unwrap();
        assert_eq!(media_type, "application/octet-stream");
        assert_eq!(width, None);
        assert_eq!(height, None);
        assert_eq!(extension, "pdf");

        // 图片文件仍按魔数定类型，不按名字
        let (media_type, _, _, extension) = inspect_import(&tiny_png(), "其实是图.dat").unwrap();
        assert_eq!(media_type, "image/png");
        assert_eq!(extension, "png");

        // 没有扩展名、扩展名不可信时都不能拼出危险路径
        assert_eq!(inspect_import(&pdf, "没有后缀").unwrap().3, "bin");
        assert_eq!(inspect_import(&pdf, "../../etc/passwd").unwrap().3, "bin");
        assert_eq!(inspect_import(&pdf, "x.########").unwrap().3, "bin");
        assert_eq!(inspect_import(&pdf, "x.PNG").unwrap().3, "png");

        // 上限对导入文件一样有效
        assert!(inspect_import(&[], "a.pdf").is_err());
        let oversized = vec![0u8; (MAX_CAPTURE_BYTES + 1) as usize];
        assert!(inspect_import(&oversized, "a.pdf").is_err());
    }

    /// 截图/剪贴板仍然是"必须是图像"：放宽只针对导入文件。
    #[test]
    fn screenshots_and_clipboard_still_require_images() {
        let pdf = b"%PDF-1.7\n".to_vec();
        assert!(inspect_image(&pdf).is_err());
    }

    #[test]
    fn empty_and_oversized_payloads_are_refused() {
        assert!(inspect_image(&[]).is_err());
        let oversized = vec![0u8; (MAX_CAPTURE_BYTES + 1) as usize];
        assert!(inspect_image(&oversized).is_err());
    }

    #[test]
    fn operation_ids_must_be_bounded_and_free_of_path_characters() {
        assert!(validate_operation_id("").is_err());
        assert!(validate_operation_id("short").is_err());
        assert!(validate_operation_id(&"a".repeat(MAX_OPERATION_ID_LEN + 1)).is_err());
        assert!(validate_operation_id("../escape").is_err());
        assert!(validate_operation_id("has space").is_err());
        assert!(validate_operation_id("9f8a7b6c-4d3e-4f2a-8b1c-0d9e8f7a6b5c").is_ok());
    }

    #[test]
    fn original_names_never_become_paths() {
        assert_eq!(sanitize_original_name("/etc/passwd"), "passwd");
        assert_eq!(sanitize_original_name("../../secret.png"), "secret.png");
        assert_eq!(sanitize_original_name("a\nb\tc.png"), "abc.png");
        assert_eq!(sanitize_original_name("   "), "未命名");
    }

    #[test]
    fn titles_fall_back_to_an_honest_label() {
        assert_eq!(derive_title("", CaptureKind::Screenshot), "屏幕截图");
        assert_eq!(derive_title("", CaptureKind::ClipboardImage), "剪贴板图片");
        assert_eq!(derive_title("合同扫描.png", CaptureKind::ImportedFile), "合同扫描.png");
    }
}
