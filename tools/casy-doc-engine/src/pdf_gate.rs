// 默认（无 models 特性）构建不调用本模块，但仍编译它以便闸门测试不依赖
// ONNX Runtime 预编译产物的下载；models 构建才是唯一消费方。
#![allow(dead_code)]
//! PDF 前置分类闸门：渲染之后、识别之前，决定哪些页可以跳过 OCR。
//!
//! 分类用 [pdf-inspector](https://crates.io/crates/pdf-inspector)（Firecrawl，
//! MIT，纯 Rust，无模型、无外部服务）：`ScanStrategy::Full` 逐页给出
//! `pages_needing_ocr`。闸门放行的页改用 PDF 文本层构建区域（harumi
//! `extract_text_runs`），与 `enhance_regions_with_native_stream` 共用同一套
//! 反篡改检查——国内卷宗大量扫描件嵌乱码/隐形垃圾文本层，文本层不可信时
//! 一律回退 OCR。
//!
//! 失败语义是 fail-open：检测报错、文本层质量不足、页面旋转、朝向不一致，
//! 全部回退到 OCR。闸门只能跳过识别，不能改变产物形态（页照常渲染，
//! 版面检测/来源映射/可搜索 PDF/区域校订链路不变）。

use std::collections::HashSet;
use std::path::Path;

use harumi::TextFragment;

use crate::{Region, log_line};

/// 文本层区域的最小字符数：低于此值视为质量不足（标题页、水印页等），回退 OCR。
const MIN_NATIVE_CHARS: usize = 8;

/// 闸门模式：`auto`（默认）开启，`off` 关闭（全部走 OCR）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum GateMode {
    #[default]
    Auto,
    Off,
}

impl GateMode {
    /// 请求字段 > env `CASY_PDF_GATE` > auto。无法识别的值按 auto 处理；
    /// “检测失败/质量不足”的回退由运行路径保证，与模式取值无关。
    pub fn resolve(request_value: Option<&str>) -> Self {
        let raw = request_value
            .map(str::to_string)
            .or_else(|| std::env::var("CASY_PDF_GATE").ok())
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty());
        match raw.as_deref() {
            Some("off") | Some("disabled") => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// 文档级分类结果 + 运行统计。
pub(crate) struct DocumentGate {
    /// 需要 OCR 的页（1-indexed，来自 pdf-inspector 逐页路由）。
    needs_ocr: HashSet<u32>,
    pdf_type: String,
    confidence: f32,
    detection_ms: u64,
    /// 闸门放行且文本层建区域成功的页数。
    native_pages: u32,
    /// 闸门放行但文本层质量不足、回退 OCR 的页数。
    fallback_pages: u32,
}

impl DocumentGate {
    /// 文档级检测（每次任务一次）。`None` = 分类不可用，调用方全量走 OCR。
    pub fn detect(source: &Path) -> Option<Self> {
        let started = std::time::Instant::now();
        // Full 逐页扫描：混合件（数字排版 + 扫描附件）要按页路由，
        // Sample 抽样会把整份文档拖慢或整份放弃文字通道。
        let options = pdf_inspector::PdfOptions::new()
            .mode(pdf_inspector::ProcessMode::DetectOnly)
            .detection(pdf_inspector::DetectionConfig {
                strategy: pdf_inspector::ScanStrategy::Full,
                ..Default::default()
            });
        let result = match pdf_inspector::process_pdf_with_options(source, options) {
            Ok(result) => result,
            Err(error) => {
                log_line(&format!("pdf gate: 分类失败，全部页面走 OCR: {error}"));
                return None;
            }
        };
        let detection_ms = started.elapsed().as_millis() as u64;
        let gate = Self {
            needs_ocr: result.pages_needing_ocr.iter().copied().collect(),
            pdf_type: format!("{:?}", result.pdf_type),
            confidence: result.confidence,
            detection_ms,
            native_pages: 0,
            fallback_pages: 0,
        };
        log_line(&format!(
            "pdf gate: {}（confidence {:.2}，{} ms），{} 页需 OCR",
            gate.pdf_type,
            gate.confidence,
            gate.detection_ms,
            gate.needs_ocr.len()
        ));
        Some(gate)
    }

    /// 该页是否可以跳过 OCR（1-indexed）。
    pub fn skip_ocr(&self, page_number: u32) -> bool {
        !self.needs_ocr.contains(&page_number)
    }

    pub fn record_native(&mut self) {
        self.native_pages += 1;
    }

    pub fn record_fallback(&mut self) {
        self.fallback_pages += 1;
    }

    /// 落盘 `gate.json` 的摘要（与 timings.json 同级，供验收/排障）。
    pub fn summary(&self, total_pages: u32) -> serde_json::Value {
        serde_json::json!({
            "engine": "pdf-inspector",
            "pdfType": self.pdf_type,
            "confidence": self.confidence,
            "detectionMs": self.detection_ms,
            "totalPages": total_pages,
            "nativePages": self.native_pages,
            "ocrFallbackPages": self.fallback_pages,
        })
    }
}

/// 文本层反篡改检查（与 `enhance_regions_with_native_stream` 同源）：
/// NUL、U+FFFD 比例、PUA 比例任一项超标即判脏。
pub(crate) fn native_text_is_trustworthy(raw_text: &str) -> bool {
    if raw_text.contains('\0') {
        return false;
    }
    let total = raw_text.chars().count().max(1);
    let replacement = raw_text.chars().filter(|c| *c == '\u{fffd}').count();
    if replacement as f32 / total as f32 > 0.01 {
        return false;
    }
    let pua = raw_text
        .chars()
        .filter(|c| ('\u{e000}'..='\u{f8ff}').contains(c))
        .count();
    pua as f32 / total as f32 <= 0.02
}

/// 朝向一致性：pdftoppm 会应用 `/Rotate`，渲染图与 MediaBox 横竖朝向不一致时
/// 文本层坐标不能直接映射到图像（旋转页不放行，回退 OCR）。
pub(crate) fn orientation_consistent(image_w: f32, image_h: f32, pdf_w: f32, pdf_h: f32) -> bool {
    (image_w >= image_h) == (pdf_w >= pdf_h)
}

/// 文本层片段的最小视图（从 harumi `TextFragment` 转换；该结构体是
/// `#[non_exhaustive]`，测试无法直接构造，故在此立一份自有视图）。
#[derive(Debug, Clone)]
pub(crate) struct NativeFragment {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
}

impl From<&TextFragment> for NativeFragment {
    fn from(fragment: &TextFragment) -> Self {
        Self {
            text: fragment.text.clone(),
            x: fragment.x,
            y: fragment.y,
            width: fragment.width,
            height: fragment.height,
            font_size: fragment.font_size,
        }
    }
}

/// 从 PDF 文本层构建区域。返回空 = 质量不足，调用方回退 OCR。
///
/// 坐标系：harumi 片段是 PDF 坐标（左下原点，`y` 为基线），区域要落在渲染
/// 图像坐标系（左上原点），与 OCR 路径的 bbox 语义一致。
pub(crate) fn native_page_regions(
    raw_text: &str,
    runs: &[TextFragment],
    page_size: (f32, f32),
    image_w: f32,
    image_h: f32,
) -> Vec<Region> {
    if !native_text_is_trustworthy(raw_text) {
        return Vec::new();
    }
    let (pdf_w, pdf_h) = page_size;
    if pdf_w <= 0.0 || pdf_h <= 0.0 || image_w <= 0.0 || image_h <= 0.0 {
        return Vec::new();
    }
    if !orientation_consistent(image_w, image_h, pdf_w, pdf_h) {
        return Vec::new();
    }
    let fragments: Vec<NativeFragment> = runs
        .iter()
        .filter(|f| !f.invisible && f.font_size >= 1.0 && !f.text.trim().is_empty())
        .map(NativeFragment::from)
        .collect();
    if fragments.is_empty() {
        return Vec::new();
    }
    native_regions_from_fragments(&fragments, page_size, image_w, image_h)
}

/// 行聚合 + PDF→图像坐标换算（纯函数，便于测试）。
fn native_regions_from_fragments(
    fragments: &[NativeFragment],
    page_size: (f32, f32),
    image_w: f32,
    image_h: f32,
) -> Vec<Region> {
    let (pdf_w, pdf_h) = page_size;
    let mut visible: Vec<&NativeFragment> = fragments.iter().collect();
    // 行聚合：基线接近视为同一行（PDF y 向上，页首在前），行内按 x 拼接。
    visible.sort_by(|a, b| b.y.partial_cmp(&a.y).unwrap_or(std::cmp::Ordering::Equal));
    let mut lines: Vec<Vec<&NativeFragment>> = Vec::new();
    for fragment in visible {
        let tolerance = match lines.last() {
            Some(line) => fragment.font_size.max(line[0].font_size).max(1.0) * 0.6,
            None => 0.0,
        };
        match lines.last_mut() {
            Some(line) if (line[0].y - fragment.y).abs() <= tolerance => line.push(fragment),
            _ => lines.push(vec![fragment]),
        }
    }

    // sx/sy 是图像像素→PDF 点的缩放（与 enhance_regions_with_native_stream 同向）；
    // 这里反向用：PDF 点 → 渲染图像像素。
    let sx = pdf_w / image_w;
    let sy = pdf_h / image_h;
    let mut regions = Vec::new();
    for line in lines {
        let mut sorted = line;
        sorted.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        let mut text = String::new();
        let mut last_end = 0.0_f32;
        let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
        let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for (index, fragment) in sorted.iter().enumerate() {
            if index > 0 {
                let gap = fragment.x - last_end;
                if gap > fragment.font_size * 0.25 && !text.ends_with(' ') && !fragment.text.starts_with(' ') {
                    text.push(' ');
                }
            }
            text.push_str(&fragment.text);
            last_end = fragment.x + fragment.width;
            min_x = min_x.min(fragment.x);
            max_x = max_x.max(fragment.x + fragment.width);
            min_y = min_y.min(fragment.y);
            max_y = max_y.max(fragment.y + fragment.height);
        }
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        let top = (pdf_h - max_y) / sy;
        let bottom = (pdf_h - min_y) / sy;
        regions.push(Region {
            text,
            bbox: [
                (min_x / sx).clamp(0.0, image_w),
                top.clamp(0.0, image_h),
                (max_x / sx).clamp(0.0, image_w),
                bottom.clamp(top.max(0.0), image_h),
            ],
            // 文本层是文档 authentic 内容，置信度按 1.0 记（可搜索 PDF 阈值 0.45 通过）。
            confidence: Some(1.0),
            word_boxes: None,
        });
    }
    let chars: usize = regions.iter().map(|r| r.text.chars().count()).sum();
    if chars < MIN_NATIVE_CHARS {
        return Vec::new();
    }
    regions
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造“杂质字符占比”测试文本：`count` 个 `marker` + 其余 `filler`，共 `total` 字符。
    fn mixed(marker: char, count: usize, filler: char, total: usize) -> String {
        let mut text: String = std::iter::repeat_n(marker, count).collect();
        text.extend(std::iter::repeat_n(filler, total - count));
        text
    }

    fn fragment(text: &str, x: f32, y: f32, width: f32) -> NativeFragment {
        NativeFragment {
            text: text.to_string(),
            x,
            y,
            width,
            height: 12.0,
            font_size: 12.0,
        }
    }

    #[test]
    fn trustworthy_text_passes_and_dirty_text_fails() {
        assert!(native_text_is_trustworthy("原告张三诉被告李四买卖合同纠纷一案"));
        // NUL：扫描件嵌垃圾文本层的常见形态
        assert!(!native_text_is_trustworthy("原告\0张三\0诉\0被告"));
        // U+FFFD 超 1%：CMap 断裂
        let broken = mixed('\u{fffd}', 5, '甲', 100);
        assert!(!native_text_is_trustworthy(&broken));
        // PUA 超 2%：自定义编码区乱码
        let pua = mixed('\u{e001}', 5, '甲', 100);
        assert!(!native_text_is_trustworthy(&pua));
        // 少量 FFFD/PUA 仍放行（占比低于阈值）
        let mostly_clean = mixed('\u{fffd}', 1, '甲', 200);
        assert!(native_text_is_trustworthy(&mostly_clean));
    }

    #[test]
    fn orientation_mismatch_blocks_mapping() {
        assert!(orientation_consistent(1700.0, 2200.0, 612.0, 792.0));
        assert!(orientation_consistent(2200.0, 1700.0, 792.0, 612.0));
        assert!(orientation_consistent(1000.0, 1000.0, 612.0, 612.0));
        // 渲染图竖、MediaBox 横（/Rotate 生效）→ 坐标不可直接映射
        assert!(!orientation_consistent(1700.0, 2200.0, 792.0, 612.0));
        // 渲染图方、MediaBox 竖：pdftoppm 不会把竖版页渲染成方图，同样判不一致
        assert!(!orientation_consistent(1000.0, 1000.0, 612.0, 792.0));
    }

    #[test]
    fn fragments_group_into_lines_and_map_to_image_coordinates() {
        let fragments = vec![
            fragment("原告", 10.0, 700.0, 50.0),
            fragment("被告", 70.0, 700.0, 50.0),
            fragment("诉讼请求如下", 10.0, 650.0, 80.0),
        ];
        let regions = native_regions_from_fragments(&fragments, (612.0, 792.0), 612.0, 792.0);
        assert_eq!(regions.len(), 2);
        // 页首在前（PDF y 向上）
        assert_eq!(regions[0].text, "原告 被告");
        assert_eq!(regions[1].text, "诉讼请求如下");
        // PDF 坐标（左下原点）→ 图像坐标（左上原点）
        assert_eq!(regions[0].bbox, [10.0, 80.0, 120.0, 92.0]);
        assert_eq!(regions[1].bbox, [10.0, 130.0, 90.0, 142.0]);
        // 文本层是 authentic 内容，置信度按 1.0
        assert_eq!(regions[0].confidence, Some(1.0));
    }

    #[test]
    fn scaled_page_maps_fragments_into_image_space() {
        let fragments = vec![fragment("编号 000123456", 0.0, 0.0, 100.0)];
        let regions = native_regions_from_fragments(&fragments, (612.0, 792.0), 1224.0, 1584.0);
        assert_eq!(regions.len(), 1);
        // 2 倍渲染：x 翻倍，y 以页底为基准翻倍后落在图像底部
        assert_eq!(regions[0].bbox, [0.0, 1584.0 - 24.0, 200.0, 1584.0]);
    }

    #[test]
    fn too_little_text_is_treated_as_unusable() {
        let fragments = vec![fragment("甲", 10.0, 700.0, 12.0)];
        assert!(native_regions_from_fragments(&fragments, (612.0, 792.0), 612.0, 792.0).is_empty());
    }

    #[test]
    fn gate_mode_resolution_prefers_request_then_defaults_to_auto() {
        assert_eq!(GateMode::resolve(None), GateMode::Auto);
        assert_eq!(GateMode::resolve(Some("auto")), GateMode::Auto);
        assert_eq!(GateMode::resolve(Some("off")), GateMode::Off);
        assert_eq!(GateMode::resolve(Some("OFF")), GateMode::Off);
        assert_eq!(GateMode::resolve(Some("garbage")), GateMode::Auto);
        assert_eq!(GateMode::default(), GateMode::Auto);
    }

    #[test]
    fn skip_ocr_follows_per_page_routing() {
        let mut gate = DocumentGate {
            needs_ocr: [2u32].into_iter().collect(),
            pdf_type: "Mixed".into(),
            confidence: 0.9,
            detection_ms: 12,
            native_pages: 0,
            fallback_pages: 0,
        };
        assert!(gate.skip_ocr(1));
        assert!(!gate.skip_ocr(2));
        gate.record_native();
        gate.record_fallback();
        let summary = gate.summary(3);
        assert_eq!(summary["nativePages"], 1);
        assert_eq!(summary["ocrFallbackPages"], 1);
        assert_eq!(summary["totalPages"], 3);
        assert_eq!(summary["pdfType"], "Mixed");
    }

    #[test]
    fn request_field_defaults_to_none_and_accepts_off() {
        let request: crate::ProcessRequest =
            serde_json::from_str(r#"{"jobId":"j","sourcePath":"/a.pdf","sourceSha256":"h","outputDir":"/tmp/o"}"#).unwrap();
        assert_eq!(request.pdf_gate, None);
        let request: crate::ProcessRequest =
            serde_json::from_str(r#"{"jobId":"j","sourcePath":"/a.pdf","sourceSha256":"h","outputDir":"/tmp/o","pdfGate":"off"}"#).unwrap();
        assert_eq!(request.pdf_gate.as_deref(), Some("off"));
    }
}
