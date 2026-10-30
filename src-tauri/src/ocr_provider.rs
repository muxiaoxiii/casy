//! OCR Provider 抽象：内置引擎（casy-doc-engine 子进程）与可配置的远端兼容 API。
//!
//! API 模式通过 `OcrApiAdapter` 接入任意兼容服务（首个实现：MinerU 4.0 兼容
//! 协议，Myna 即该协议的本地部署），并把识别结果翻译成与内置引擎完全一致的
//! 落盘产物：页 IR（`source.document.json`）、Markdown（`source.md`）、来源映射
//! （`source.map.json`）与可搜索 PDF（`source.searchable.pdf`），因此下游
//! （流式校验、数据库落库、区域校订、知识索引、来源高亮）零改动。
//!
//! 远端返回的几何是 0–1 归一化坐标，这里按页面像素尺寸缩放；图片字节随
//! `include_images=true` 返回，按内容哈希外置为 casy 的资产布局。
//!
//! 失败语义：配置错误/服务不可达显式失败，绝不静默回退到内置引擎。

use anyhow::{Context, Result};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::background_jobs::ClaimedJob;
use crate::document_pipeline::{self, DocumentPage, DocumentRegion, ProcessResult};

/// 预览渲染尺度（与 `get_document_page` 的 `-scale-to 1600` 一致），
/// 远端几何按此缩放后与界面高亮对齐。
const PREVIEW_SCALE: f32 = 1600.0;

#[derive(Debug, Clone)]
pub enum OcrProvider {
    Builtin,
    /// 远端兼容 API：`ocr.api_protocol` 选出的适配器实例。
    Api(Arc<dyn OcrApiAdapter>),
}
impl OcrProvider {
    /// 是否走远端 API（调用方据此分流）。
    pub fn is_api(&self) -> bool {
        matches!(self, OcrProvider::Api(_))
    }
}

/// 旧 `myna` 别名的默认 endpoint（本地部署默认地址）；显式 `api` 模式不提供默认值。
const LEGACY_MYNA_DEFAULT_ENDPOINT: &str = "http://127.0.0.1:18600";

fn read_setting(key: &str) -> Option<String> {
    crate::db::open_db()
        .ok()
        .and_then(|conn| crate::db::get_setting(&conn, key).ok().flatten())
        .filter(|value| !value.trim().is_empty())
}

/// provider 原始配置值：env `CASY_OCR_PROVIDER` > settings `ocr.provider`。
fn raw_provider_setting() -> Option<String> {
    std::env::var("CASY_OCR_PROVIDER")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| read_setting("ocr.provider"))
        .map(|value| value.trim().to_ascii_lowercase())
}

/// 当前配置的 OCR provider：
/// - `api`：走 `ocr.api_protocol` 选出的适配器；endpoint 必须显式配置；
/// - `myna`：`api` + mineru-compatible 的历史别名（保留旧默认 endpoint，旧设置继续可用）；
/// - 其余（含未配置）：内置引擎。
///
/// 配置错误显式返回 Err——调用方不得静默回退到内置引擎。
pub fn configured_provider() -> Result<OcrProvider> {
    match raw_provider_setting().as_deref() {
        Some("api") => Ok(OcrProvider::Api(build_adapter(&api_protocol(), false)?)),
        Some("myna") => Ok(OcrProvider::Api(build_adapter("mineru-compatible", true)?)),
        _ => Ok(OcrProvider::Builtin),
    }
}

/// provider 展示名（状态界面用，不实例化适配器）：builtin / api / myna。
pub fn configured_provider_name() -> String {
    match raw_provider_setting().as_deref() {
        Some("api") | Some("myna") => raw_provider_setting().unwrap_or_default(),
        _ => "builtin".to_string(),
    }
}

/// 协议族注册表：`ocr.api_protocol` → 适配器实例。新增协议族只加一个分支。
/// 未知协议族、未配置 endpoint 都是显式错误。
pub fn build_adapter(protocol: &str, allow_legacy_default_endpoint: bool) -> Result<Arc<dyn OcrApiAdapter>> {
    match protocol.trim().to_ascii_lowercase().as_str() {
        "" | "mineru-compatible" | "myna" => {
            let base_url = api_base_url().or_else(|| {
                allow_legacy_default_endpoint.then(|| LEGACY_MYNA_DEFAULT_ENDPOINT.to_string())
            });
            let base_url = base_url.ok_or_else(|| {
                anyhow::anyhow!("OCR_API_NOT_CONFIGURED: 未配置 OCR API 地址（ocr.api_base_url / CASY_OCR_API_BASE_URL）")
            })?;
            Ok(Arc::new(MinerUCompatibleAdapter::new(base_url, api_timeout_ms())?))
        }
        other => Err(anyhow::anyhow!("OCR_API_PROTOCOL_UNKNOWN: 不支持的 OCR API 协议族「{other}」")),
    }
}

/// API endpoint：env `CASY_OCR_API_BASE_URL` > settings `ocr.api_base_url`
/// > 旧键 `ocr.myna_url`（兼容）。None = 未配置。
pub fn api_base_url() -> Option<String> {
    std::env::var("CASY_OCR_API_BASE_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| read_setting("ocr.api_base_url"))
        .or_else(|| read_setting("ocr.myna_url"))
        .map(|value| value.trim().trim_end_matches('/').to_string())
}

/// 协议族：env `CASY_OCR_API_PROTOCOL` > settings `ocr.api_protocol` > mineru-compatible。
pub fn api_protocol() -> String {
    std::env::var("CASY_OCR_API_PROTOCOL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| read_setting("ocr.api_protocol"))
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "mineru-compatible".to_string())
}

/// API 超时（毫秒）：env `CASY_OCR_API_TIMEOUT_MS` > settings `ocr.api_timeout_ms` > 600_000。
pub fn api_timeout_ms() -> u64 {
    std::env::var("CASY_OCR_API_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .or_else(|| read_setting("ocr.api_timeout_ms").and_then(|value| value.trim().parse::<u64>().ok()))
        .filter(|value| *value >= 1_000)
        .unwrap_or(600_000)
}

/// API key：env `CASY_OCR_API_KEY` > settings `ocr.api_key`（keychain 引用自动解析）。
/// 只在本模块内使用：不回传界面、不进日志。
pub fn api_key() -> Option<String> {
    if let Some(value) = std::env::var("CASY_OCR_API_KEY").ok().filter(|v| !v.trim().is_empty()) {
        return Some(value.trim().to_string());
    }
    let conn = crate::db::open_db().ok()?;
    crate::credentials::resolve_settings_secret(&conn, "ocr.api_key")
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
}

/// 兼容 OCR API 适配器：把远端服务翻译成与内置引擎一致的产物契约
/// （页 IR / Markdown / 来源映射 / 可搜索 PDF）。新增协议族 = 新增一个
/// impl 并在 `build_adapter` 注册，调用方零改动。
#[async_trait::async_trait]
pub trait OcrApiAdapter: Send + Sync + std::fmt::Debug {
    /// 协议族 id（设置项 `ocr.api_protocol` 的取值）。
    fn id(&self) -> &'static str;

    /// 展示名（设置界面用）。
    fn label(&self) -> &'static str;

    /// endpoint（连接自检 / 状态展示用）。
    fn base_url(&self) -> &str;

    /// 探活：配置错误/服务不可达必须显式失败，绝不静默回退到内置引擎。
    async fn healthz(&self) -> Result<()>;

    /// 识别：返回与 MinerU recognize 响应同构的 JSON（页/区域/图片）。
    async fn recognize(&self, path: &Path) -> Result<Value>;

    /// 可搜索 PDF（异步任务 → 轮询进度 → 下载落盘）。
    async fn searchable_pdf(&self, path: &Path, destination: &Path) -> Result<()>;
}

/// MinerU 4.0 兼容协议适配器（Myna 即该协议的本地部署）：原 `MynaClient`
/// 整体迁入，协议与行为不变。
pub struct MinerUCompatibleAdapter {
    base_url: String,
    http: reqwest::Client,
    /// Bearer 凭据（本地部署无鉴权时为 None）。
    api_key: Option<String>,
}

/// 手写 Debug：key 绝不进日志/panic 输出（与 PdfOptions 的 REDACTED 同风）。
impl std::fmt::Debug for MinerUCompatibleAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MinerUCompatibleAdapter")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .finish_non_exhaustive()
    }
}

impl MinerUCompatibleAdapter {
    /// endpoint 由 `build_adapter` 显式解析后传入（API 模式不提供隐式默认值）；
    /// 超时来自 `ocr.api_timeout_ms`（默认 600s，与既有行为一致）。
    pub fn new(base_url: String, timeout_ms: u64) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_millis(timeout_ms))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .context("无法创建 HTTP 客户端")?;
        Ok(Self { base_url, http, api_key: api_key() })
    }

    /// 配置了 key 就带 Bearer 头；本地无鉴权部署不加头（与既有行为一致）。
    fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(key) => request.bearer_auth(key),
            None => request,
        }
    }
}

#[async_trait::async_trait]
impl OcrApiAdapter for MinerUCompatibleAdapter {
    fn id(&self) -> &'static str {
        "mineru-compatible"
    }

    fn label(&self) -> &'static str {
        "MinerU 兼容 API"
    }

    fn base_url(&self) -> &str {
        &self.base_url
    }

    async fn healthz(&self) -> Result<()> {
        let response = self
            .authorize(self.http.get(format!("{}/api/healthz", self.base_url)))
            .send()
            .await
            .with_context(|| format!("无法连接 OCR API 服务（{}）：请确认端点可达", self.base_url))?;
        anyhow::ensure!(response.status().is_success(), "OCR API 健康检查失败: HTTP {}", response.status());
        Ok(())
    }

    /// 识别（multipart 上传，`include_images=true` 取回图片字节）。
    async fn recognize(&self, path: &Path) -> Result<Value> {
        let bytes = std::fs::read(path).with_context(|| format!("无法读取源文件: {}", path.display()))?;
        let file_part = reqwest::multipart::Part::bytes(bytes).file_name(
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "upload.bin".into()),
        );
        let form = reqwest::multipart::Form::new()
            .text("mode", "markdown")
            .text("auto_load", "true")
            .text("page", "all")
            .text("include_images", "true")
            .part("file", file_part);
        let response = self
            .authorize(self.http.post(format!("{}/api/ocr/recognize", self.base_url)))
            .multipart(form)
            .send()
            .await
            .with_context(|| format!("OCR API 识别请求失败（{}）", self.base_url))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        anyhow::ensure!(status.is_success(), "Myna 识别失败: HTTP {status} {text}");
        serde_json::from_str(&text).context("Myna 返回了无法解析的结果")
    }

    /// 可搜索 PDF：异步任务 → 轮询进度 → 下载结果。
    async fn searchable_pdf(&self, path: &Path, destination: &Path) -> Result<()> {
        let bytes = std::fs::read(path).with_context(|| format!("无法读取源文件: {}", path.display()))?;
        let file_part = reqwest::multipart::Part::bytes(bytes).file_name(
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "upload.bin".into()),
        );
        let form = reqwest::multipart::Form::new()
            .text("pages", "all")
            .text("tier", "standard")
            .text("ocr_mode", "auto")
            .part("file", file_part);
        let response = self
            .authorize(self.http.post(format!("{}/api/ocr/pdf", self.base_url)))
            .multipart(form)
            .send()
            .await
            .context("OCR API 可搜索 PDF 任务提交失败")?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        anyhow::ensure!(status.is_success(), "OCR API 可搜索 PDF 任务提交失败: HTTP {status} {text}");
        let _job_id = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.get("job_id").and_then(Value::as_str).map(str::to_string))
            .ok_or_else(|| anyhow::anyhow!("OCR API 未返回任务 ID"))?;

        let started = Instant::now();
        loop {
            if started.elapsed() > Duration::from_secs(3600) {
                anyhow::bail!("Myna 可搜索 PDF 任务超时（1 小时）");
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            let progress: Value = self
                .authorize(self.http.get(format!("{}/api/ocr/pdf/progress", self.base_url)))
                .send()
                .await
                .context("无法查询 OCR API PDF 任务进度")?
                .json()
                .await
                .unwrap_or(Value::Null);
            if progress.get("active").and_then(Value::as_bool) == Some(false) {
                if let Some(error) = progress.get("error").and_then(Value::as_str) {
                    anyhow::bail!("Myna 可搜索 PDF 任务失败: {error}");
                }
                if progress.get("output_ready").and_then(Value::as_bool) == Some(true) {
                    break;
                }
            }
        }
        let response = self
            .http
            .get(format!("{}/api/ocr/pdf/result", self.base_url))
            .send()
            .await
            .context("无法下载 Myna 可搜索 PDF")?;
        anyhow::ensure!(response.status().is_success(), "Myna 可搜索 PDF 下载失败: HTTP {}", response.status());
        let bytes = response.bytes().await.context("无法读取 Myna 可搜索 PDF")?;
        anyhow::ensure!(bytes.starts_with(b"%PDF-"), "Myna 返回的可搜索 PDF 不是有效 PDF");
        std::fs::write(destination, &bytes).with_context(|| format!("无法写入 {}", destination.display()))?;
        log::info!("Myna 可搜索 PDF 已下载: {}", destination.display());
        Ok(())
    }
}

fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// 页面像素尺寸（预览尺度）：PDF 读 MediaBox，图片读文件头。
fn page_dimensions(path: &Path) -> Result<Vec<(f32, f32)>> {
    let is_pdf = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
    if !is_pdf {
        let (w, h) = image::image_dimensions(path).context("无法读取图片尺寸")?;
        return Ok(vec![scale_dimensions(w as f32, h as f32)]);
    }
    let document = lopdf::Document::load(path).context("无法打开 PDF")?;
    let mut dimensions = Vec::new();
    for (_, page_id) in document.get_pages() {
        let media_box = document
            .get_dictionary(page_id)
            .ok()
            .and_then(|dict| dict.get(b"MediaBox").ok().cloned())
            .and_then(|object| match object {
                lopdf::Object::Array(values) if values.len() >= 4 => Some(values),
                _ => None,
            })
            .map(|values| {
                let number = |index: usize| match &values[index] {
                    lopdf::Object::Real(value) => Some(*value),
                    lopdf::Object::Integer(value) => Some(*value as f32),
                    _ => None,
                };
                (
                    number(0).unwrap_or(0.0),
                    number(1).unwrap_or(0.0),
                    number(2).unwrap_or(612.0),
                    number(3).unwrap_or(792.0),
                )
            })
            .unwrap_or((0.0, 0.0, 612.0, 792.0));
        let width = (media_box.2 - media_box.0).abs().max(1.0);
        let height = (media_box.3 - media_box.1).abs().max(1.0);
        dimensions.push(scale_dimensions(width, height));
    }
    anyhow::ensure!(!dimensions.is_empty(), "PDF 没有页面");
    Ok(dimensions)
}

fn scale_dimensions(width: f32, height: f32) -> (f32, f32) {
    let (width, height) = (width.max(1.0), height.max(1.0));
    if width >= height {
        (PREVIEW_SCALE, (height * PREVIEW_SCALE / width).max(1.0))
    } else {
        ((width * PREVIEW_SCALE / height).max(1.0), PREVIEW_SCALE)
    }
}

/// 归一化四边形 → 像素轴对齐 bbox。
fn quad_to_pixel_bbox(quad: &Value, width: f32, height: f32) -> Option<[f32; 4]> {
    let points = quad.as_array()?;
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for point in points {
        let pair = point.as_array()?;
        if pair.len() < 2 {
            return None;
        }
        xs.push(pair[0].as_f64()? as f32 * width);
        ys.push(pair[1].as_f64()? as f32 * height);
    }
    if xs.is_empty() || ys.is_empty() {
        return None;
    }
    Some([
        xs.iter().copied().fold(f32::INFINITY, f32::min).clamp(0.0, width),
        ys.iter().copied().fold(f32::INFINITY, f32::min).clamp(0.0, height),
        xs.iter().copied().fold(f32::NEG_INFINITY, f32::max).clamp(0.0, width),
        ys.iter().copied().fold(f32::NEG_INFINITY, f32::max).clamp(0.0, height),
    ])
}

/// 把 Myna 的 `images[]` 落成内容哈希资产，返回 `image_id → 相对路径`。
fn materialize_images(output_dir: &Path, payload: &Value) -> Result<std::collections::HashMap<String, String>> {
    let mut map = std::collections::HashMap::new();
    let Some(images) = payload.get("images").and_then(Value::as_array) else {
        return Ok(map);
    };
    let asset_root = output_dir.join("casy-images");
    for image in images {
        let Some(id) = image.get("id").and_then(Value::as_str) else { continue };
        let Some(data) = image.get("data_base64").and_then(Value::as_str).filter(|value| !value.is_empty()) else {
            continue;
        };
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
            .context("Myna 图片 base64 解码失败")?;
        let sha = sha256_bytes(&bytes);
        let extension = image
            .get("media_type")
            .and_then(Value::as_str)
            .and_then(|value| value.split('/').nth(1))
            .filter(|value| !value.is_empty())
            .unwrap_or("png")
            .to_string();
        let name = format!("{sha}.{extension}");
        let target = asset_root.join(&name);
        if !target.exists() {
            std::fs::create_dir_all(&asset_root).with_context(|| format!("无法创建 {}", asset_root.display()))?;
            std::fs::write(&target, &bytes).with_context(|| format!("无法写入 {}", target.display()))?;
        }
        map.insert(id.to_string(), format!("casy-images/{name}"));
    }
    Ok(map)
}

/// 把 Myna markdown 里的图片引用改写成本地资产相对路径：
/// ① base64 data URI（MinerU 内联）→ 落地后替换；② `images/...` 路径 → 按 id 映射替换。
fn rewrite_markdown_images(markdown: &str, image_map: &std::collections::HashMap<String, String>, output_dir: &Path) -> Result<String> {
    let mut result = markdown.to_string();
    // base64 data URI：按内容哈希落地（与独立转换的图片外置同一命名规则）
    let pattern = regex::Regex::new(r"!\[[^\]]*\]\(\s*data:image/([a-zA-Z0-9.+-]+);base64,([A-Za-z0-9+/=]+)\s*\)")
        .context("图片正则编译失败")?;
    let mut replacements: Vec<(String, String)> = Vec::new();
    for capture in pattern.captures_iter(markdown) {
        let whole = capture.get(0).map(|m| m.as_str().to_string()).unwrap_or_default();
        let extension = capture.get(1).map(|m| m.as_str().to_string()).unwrap_or_else(|| "png".into());
        let data = capture.get(2).map(|m| m.as_str().to_string()).unwrap_or_default();
        let Ok(bytes) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data) else {
            continue;
        };
        let sha = sha256_bytes(&bytes);
        let name = format!("{sha}.{extension}");
        let target = output_dir.join("casy-images").join(&name);
        if !target.exists() {
            std::fs::create_dir_all(output_dir.join("casy-images")).ok();
            std::fs::write(&target, &bytes).ok();
        }
        replacements.push((whole, format!("casy-images/{name}")));
    }
    for (from, to) in replacements {
        result = result.replace(&from, &format!("![]({to})"));
    }
    // MinerU 相对路径引用（images/...）→ 本地资产
    for (id, local) in image_map {
        result = result.replace(&format!("({id})"), &format!("({local})"));
    }
    Ok(result)
}

/// 远端 API 识别并落盘（与内置引擎相同的产物布局）。
/// `need_searchable_pdf=false` 时跳过可搜索 PDF 远端任务（markdown-only 转换用）。
/// 后台任务与独立转换入口共用本函数，保证两条入口产物同构。
pub(crate) async fn recognize_via_api(
    adapter: &Arc<dyn OcrApiAdapter>,
    job_id: &str,
    source_path: &str,
    source_sha256: &str,
    output_dir: &Path,
    need_searchable_pdf: bool,
) -> Result<ProcessResult> {
    adapter.healthz().await?;
    let source = Path::new(source_path);
    let dimensions = page_dimensions(source)?;

    document_pipeline::emit_conversion_progress(job_id, source_path, "uploading", 0, 1, 0.0);
    let payload = adapter.recognize(source).await?;
    let pages_payload = payload.get("pages").and_then(Value::as_array).context("OCR API 结果缺少 pages")?;
    anyhow::ensure!(!pages_payload.is_empty(), "OCR API 未识别出任何页面");

    let image_map = materialize_images(output_dir, &payload)?;

    let mut pages: Vec<DocumentPage> = Vec::with_capacity(pages_payload.len());
    for (index, page) in pages_payload.iter().enumerate() {
        let page_number = page.get("page_number").and_then(Value::as_u64).unwrap_or(index as u64 + 1) as u32;
        let (width, height) = dimensions.get(index).copied().unwrap_or((PREVIEW_SCALE, PREVIEW_SCALE));
        let markdown = page.get("markdown").and_then(Value::as_str).unwrap_or("");
        let markdown = rewrite_markdown_images(markdown, &image_map, &output_dir)?;
        let mut regions = Vec::new();
        if let Some(items) = page.get("regions").and_then(Value::as_array) {
            for region in items {
                let Some(bbox) = region.get("quad").and_then(|quad| quad_to_pixel_bbox(quad, width, height)) else {
                    continue;
                };
                regions.push(DocumentRegion {
                    text: region.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
                    bbox,
                    confidence: region.get("score").and_then(Value::as_f64).map(|value| value as f32),
                    word_boxes: None,
                });
            }
        }
        let plain_text = regions.iter().map(|region| region.text.as_str()).collect::<Vec<_>>().join("\n");
        pages.push(DocumentPage {
            page_number,
            width: Some(width),
            height: Some(height),
            plain_text,
            markdown,
            regions,
            confidence: None,
            layout: None,
            timing: None,
            orientation_degrees: None,
        });
    }

    // 页 IR + Markdown + 来源映射一次性写成（与引擎产物同构，validate_result 可流式校验）
    let ir_path = output_dir.join("source.document.json");
    std::fs::write(&ir_path, serde_json::to_vec(&pages)?).with_context(|| format!("无法写入 {}", ir_path.display()))?;
    let md_path = output_dir.join("source.md");
    let mut builder = document_pipeline::source_map::SourceMapBuilder::new(
        source_sha256,
        std::io::BufWriter::new(std::fs::File::create(&md_path)?),
    );
    for page in &pages {
        builder.append_page(page)?;
    }
    let source_map = builder.finish()?;
    let map_path = output_dir.join("source.map.json");
    std::fs::write(&map_path, serde_json::to_vec(&source_map)?)?;

    // 可搜索 PDF（远端异步任务）
    let pdf_path = output_dir.join("source.searchable.pdf");
    let searchable_pdf_path = if need_searchable_pdf {
        adapter.searchable_pdf(source, &pdf_path).await?;
        Some(pdf_path.display().to_string())
    } else {
        None
    };

    Ok(ProcessResult {
        source_sha256: source_sha256.to_string(),
        engine: format!("api-{}", adapter.id()),
        model_version: Some(adapter.id().to_string()),
        searchable_pdf_path,
        page_ir_path: ir_path.display().to_string(),
        markdown_path: md_path.display().to_string(),
        source_map_path: Some(map_path.display().to_string()),
        page_count: pages.len() as u32,
        elapsed_ms: 0,
    })
}

/// 后台任务入口：解析适配器 → 远端识别落盘 → 统一的 persist_success。
pub(crate) async fn recognize_via_api_job(job: &ClaimedJob) -> Result<()> {
    let adapter: Arc<dyn OcrApiAdapter> = match configured_provider()? {
        OcrProvider::Api(adapter) => adapter,
        OcrProvider::Builtin => anyhow::bail!("OCR_PROVIDER_BUILTIN: 当前配置为内置引擎，不能走远端识别"),
    };
    let output_dir = document_pipeline::artifact_dir(&job.id, &job.source_sha256)?;
    let result = recognize_via_api(&adapter, &job.id, &job.source_path, &job.source_sha256, &output_dir, true).await?;
    crate::background_jobs::persist_success(job, &result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 测试库在进程内共享（db_path 是 once-cell），provider 解析读同一份
    /// settings：全部用例用同一把锁串行，避免相互串台。
    static LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 写入即删守卫：离开作用域时清掉自己写的 ocr.* 行，不污染其他用例。
    struct SettingsGuard {
        keys: Vec<String>,
    }

    impl Drop for SettingsGuard {
        fn drop(&mut self) {
            if let Ok(conn) = crate::db::open_db() {
                for key in &self.keys {
                    let _ = conn.execute("DELETE FROM settings WHERE key = ?1", [key]);
                }
            }
        }
    }

    fn write_ocr_settings(settings: &[(&str, &str)]) -> SettingsGuard {
        crate::db::enable_test_mode();
        let conn = crate::db::open_db().unwrap();
        crate::db::init_db(&conn).unwrap();
        for (key, value) in settings {
            crate::db::set_setting(&conn, key, value).unwrap();
        }
        SettingsGuard { keys: settings.iter().map(|(key, _)| (*key).to_string()).collect() }
    }

    #[test]
    fn unknown_protocol_is_an_explicit_error() {
        let _lock = lock();
        let error = build_adapter("bogus-protocol", false).unwrap_err().to_string();
        assert!(error.contains("OCR_API_PROTOCOL_UNKNOWN"), "{error}");
    }

    #[test]
    fn api_mode_without_endpoint_fails_loudly() {
        let _lock = lock();
        // 无 env、无设置：显式 api 模式不给默认 endpoint（legacy myna 别名才给）。
        let error = build_adapter("mineru-compatible", false).unwrap_err().to_string();
        assert!(error.contains("OCR_API_NOT_CONFIGURED"), "{error}");
    }

    #[test]
    fn legacy_myna_alias_keeps_default_endpoint() {
        let _lock = lock();
        let adapter = build_adapter("mineru-compatible", true).unwrap();
        assert_eq!(adapter.id(), "mineru-compatible");
        assert_eq!(adapter.label(), "MinerU 兼容 API");
        assert_eq!(adapter.base_url(), "http://127.0.0.1:18600");
    }

    #[test]
    fn provider_defaults_to_builtin() {
        let _lock = lock();
        assert_eq!(configured_provider_name(), "builtin");
        assert!(matches!(configured_provider().unwrap(), OcrProvider::Builtin));
    }

    #[test]
    fn timeout_defaults_to_ten_minutes() {
        let _lock = lock();
        assert_eq!(api_timeout_ms(), 600_000);
    }

    #[test]
    fn api_key_is_a_managed_secret_but_endpoint_is_not() {
        let _lock = lock();
        assert!(crate::credentials::settings_secret_type("ocr.api_key").is_some());
        assert!(crate::credentials::settings_secret_type("ocr.api_base_url").is_none());
        assert!(crate::credentials::settings_secret_type("ocr.api_protocol").is_none());
    }

    #[test]
    fn settings_resolution_covers_api_myna_and_missing_endpoint() {
        let _lock = lock();
        // api + endpoint：解析出适配器（尾斜杠被剥掉）
        {
            let _guard = write_ocr_settings(&[
                ("ocr.provider", "api"),
                ("ocr.api_base_url", "https://ocr.example.com/"),
            ]);
            let provider = configured_provider().unwrap();
            match &provider {
                OcrProvider::Api(adapter) => assert_eq!(adapter.base_url(), "https://ocr.example.com"),
                OcrProvider::Builtin => panic!("api 模式应解析出适配器"),
            }
            assert!(provider.is_api());
            assert_eq!(configured_provider_name(), "api");
        }
        // api 但缺 endpoint：显式错误，绝不静默回退
        {
            let _guard = write_ocr_settings(&[("ocr.provider", "api")]);
            let error = configured_provider().unwrap_err().to_string();
            assert!(error.contains("OCR_API_NOT_CONFIGURED"), "{error}");
        }
        // myna 旧值别名：仍走 API 路径，展示名保持 myna（兼容）
        {
            let _guard = write_ocr_settings(&[("ocr.provider", "myna")]);
            assert!(configured_provider().unwrap().is_api());
            assert_eq!(configured_provider_name(), "myna");
        }
    }

    /// 最小 MinerU 兼容 stub：顺序处理连接，响应后关闭。
    struct MinerUStub {
        base_url: String,
        shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    const RECOGNIZE_RESPONSE: &str = r##"{"pages":[{"page_number":1,"markdown":"# 测试标题","regions":[{"quad":[[0.0,0.0],[1.0,0.0],[1.0,1.0],[0.0,1.0]],"text":"原告张三","score":0.93}]}],"images":[]}"##;

    impl MinerUStub {
        fn spawn() -> Self {
            use std::io::{Read, Write};
            use std::sync::atomic::AtomicBool;
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let shutdown = std::sync::Arc::new(AtomicBool::new(false));
            let stop = shutdown.clone();
            let handle = std::thread::spawn(move || {
                listener.set_nonblocking(true).unwrap();
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    let (mut stream, _) = match listener.accept() {
                        Ok(pair) => pair,
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                            continue;
                        }
                        Err(_) => break,
                    };
                    stream.set_nonblocking(false).ok();
                    stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).ok();
                    // 读请求：请求行 + 头 + Content-Length 指定的 body（multipart 上传）
                    let mut received = Vec::new();
                    let mut buf = [0u8; 8192];
                    loop {
                        match stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                received.extend_from_slice(&buf[..n]);
                                if let Some(pos) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                                    let headers = String::from_utf8_lossy(&received[..pos]).to_ascii_lowercase();
                                    let content_length = headers
                                        .lines()
                                        .find_map(|line| line.strip_prefix("content-length:"))
                                        .and_then(|value| value.trim().parse::<usize>().ok())
                                        .unwrap_or(0);
                                    if received.len() >= pos + 4 + content_length {
                                        break;
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let request_line = String::from_utf8_lossy(&received)
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_string();
                    let (status, content_type, body): (&str, &str, Vec<u8>) = if request_line.contains("GET /api/healthz") {
                        ("200 OK", "application/json", b"{}".to_vec())
                    } else if request_line.contains("POST /api/ocr/recognize") {
                        ("200 OK", "application/json", RECOGNIZE_RESPONSE.as_bytes().to_vec())
                    } else if request_line.contains("POST /api/ocr/pdf") {
                        ("200 OK", "application/json", br#"{"job_id":"stub-job"}"#.to_vec())
                    } else if request_line.contains("GET /api/ocr/pdf/progress") {
                        ("200 OK", "application/json", br#"{"active":false,"output_ready":true}"#.to_vec())
                    } else if request_line.contains("GET /api/ocr/pdf/result") {
                        ("200 OK", "application/pdf", b"%PDF-1.4\nstub searchable pdf\n%%EOF".to_vec())
                    } else {
                        ("404 Not Found", "application/json", b"{}".to_vec())
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(response.as_bytes()).ok();
                    stream.write_all(&body).ok();
                    stream.flush().ok();
                }
            });
            Self { base_url: format!("http://127.0.0.1:{port}"), shutdown, handle: Some(handle) }
        }

        fn stop(&mut self) {
            self.shutdown.store(true, std::sync::atomic::Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    /// 契约测试：stub MinerU 兼容服务 → 远端产物与内置引擎同构，
    /// 并通过 `validate_result` 的同一套流式校验门。
    #[tokio::test]
    async fn stub_server_produces_artifacts_that_pass_validation() {
        let _lock = lock();
        let mut stub = MinerUStub::spawn();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("page.png");
        let pixels = vec![255u8; 4 * 4 * 3];
        image::save_buffer(&source, &pixels, 4, 4, image::ColorType::Rgb8).unwrap();
        let sha = crate::document_pipeline::sha256_file(&source).unwrap();
        let output_dir = temp.path().join("out");
        std::fs::create_dir_all(&output_dir).unwrap();

        let _guard = write_ocr_settings(&[
            ("ocr.provider", "api"),
            ("ocr.api_base_url", &stub.base_url),
        ]);
        let adapter = match configured_provider().unwrap() {
            OcrProvider::Api(adapter) => adapter,
            OcrProvider::Builtin => panic!("api 模式应解析出适配器"),
        };
        let result = recognize_via_api(
            &adapter,
            "job-stub",
            source.to_str().unwrap(),
            &sha,
            &output_dir,
            true,
        )
        .await
        .expect("stub 服务应完成识别");
        stub.stop();

        // 产物结构与内置引擎同构（几何按预览尺度缩放）
        assert_eq!(result.page_count, 1);
        assert_eq!(result.engine, "api-mineru-compatible");
        assert!(result.searchable_pdf_path.is_some());
        let pages: Vec<crate::document_pipeline::DocumentPage> =
            serde_json::from_slice(&std::fs::read(&result.page_ir_path).unwrap()).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].page_number, 1);
        assert_eq!(pages[0].plain_text, "原告张三");
        assert_eq!(pages[0].markdown, "# 测试标题");
        assert_eq!(pages[0].regions.len(), 1);
        assert_eq!(pages[0].regions[0].text, "原告张三");
        assert_eq!(pages[0].regions[0].bbox, [0.0, 0.0, 1600.0, 1600.0]);
        assert!((pages[0].regions[0].confidence.unwrap_or(0.0) - 0.93).abs() < 1e-6);
        assert!(pages[0].layout.is_none());

        // 统一校验门（与引擎路径同一套）
        let request = crate::document_pipeline::ProcessRequest {
            job_id: "job-stub".into(),
            source_path: source.display().to_string(),
            source_sha256: sha.clone(),
            output_dir: output_dir.display().to_string(),
            coordinate_model_dir: None,
            cjk_font_path: None,
            markdown_only: false,
            resume_from: None,
            layout_model_path: None,
            pdf_gate: None,
        };
        crate::document_pipeline::validate_result(&request, &result)
            .expect("远端产物应通过统一校验");
    }

    /// markdown-only 转换不触发可搜索 PDF 远端任务（searchable_pdf_path 为 None）。
    #[tokio::test]
    async fn markdown_only_skips_remote_searchable_pdf() {
        let _lock = lock();
        let mut stub = MinerUStub::spawn();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("page.png");
        let pixels = vec![255u8; 4 * 4 * 3];
        image::save_buffer(&source, &pixels, 4, 4, image::ColorType::Rgb8).unwrap();
        let sha = crate::document_pipeline::sha256_file(&source).unwrap();
        let output_dir = temp.path().join("out");
        std::fs::create_dir_all(&output_dir).unwrap();

        let _guard = write_ocr_settings(&[
            ("ocr.provider", "api"),
            ("ocr.api_base_url", &stub.base_url),
        ]);
        let adapter = match configured_provider().unwrap() {
            OcrProvider::Api(adapter) => adapter,
            OcrProvider::Builtin => panic!("api 模式应解析出适配器"),
        };
        let result = recognize_via_api(
            &adapter,
            "job-stub",
            source.to_str().unwrap(),
            &sha,
            &output_dir,
            false,
        )
        .await
        .expect("stub 服务应完成识别");
        stub.stop();

        assert!(result.searchable_pdf_path.is_none());
        assert!(!output_dir.join("source.searchable.pdf").exists());
    }
}
