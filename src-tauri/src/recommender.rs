use crate::config::{resolve_python_bin, AppConfig, EMBEDDED_LEGAL_PLAYBOOKS};
use crate::db::{
    create_event, create_nodes_batch, is_node_closed, list_matters, list_nodes, open_conn,
    today_date, update_matter,
};
use crate::deadlines::{calculate_deadline, HolidayCalendar};
use crate::dossier::{list_dossier_entries, parse_legal_filename_with_matcher, DossierEntry, MatterMatcher};
use crate::models::{
    CreateEventInput, CreateNodeBatchInput, CreateNodeInput, Matter, NodeItem, UpdateMatterInput,
};
use crate::workbench_db::open_workbench_conn;
use anyhow::{anyhow, Result};
use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use reqwest::Client;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookStepTemplate {
    pub step_key: String,
    pub title_template: String,
    pub node_kind: String,
    #[serde(default)]
    pub priority: String,
    pub anchor_mode: String, // "statutory_rule" | "deadline_workdays" | "anchor_plus_workdays" | "anchor_plus_days" | "anchor_exact" | "milestone_tbd"
    #[serde(default)]
    pub offset_value: i64,
    #[serde(default)]
    pub statutory_rule_id: Option<String>,
    #[serde(default)]
    pub foreign_rule_id: Option<String>,
    #[serde(default)]
    pub postal_rule_id: Option<String>,
    #[serde(default)]
    pub default_status: String,
    #[serde(default)]
    pub owner_hint: String,
    #[serde(default)]
    pub source_hint: String,
    #[serde(default)]
    pub notes_template: String,
    #[serde(default)]
    pub dedup_keywords: Vec<String>,
    #[serde(default = "default_true")]
    pub selected_by_default: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegalPlaybook {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub case_types: Vec<String>,
    #[serde(default)]
    pub party_roles: Vec<String>,
    #[serde(default)]
    pub doc_keywords: Vec<String>,
    #[serde(default)]
    pub stage_folders: Vec<String>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub legal_basis: String,
    #[serde(default)]
    pub requires_service_gate: bool,
    #[serde(default)]
    pub allow_foreign_extension: bool,
    #[serde(default)]
    pub allow_postal_grace: bool,
    #[serde(default)]
    pub cross_track_alert: String,
    #[serde(default)]
    pub steps: Vec<PlaybookStepTemplate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegalPlaybookSummary {
    pub id: String,
    pub name: String,
    pub case_types: Vec<String>,
    pub summary: String,
    pub score: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationRequest {
    pub mode: String, // "dossier_entry" | "matter_flow" | "raw_text"
    pub dossier_entry_id: Option<i64>,
    pub file_path: Option<String>,
    pub matter_code: Option<String>,
    pub raw_text: Option<String>,
    pub raw_title: Option<String>,
    pub playbook_id: Option<String>,
    pub anchor_date: Option<String>,
    pub service_mode: Option<String>, // "unconfirmed" | "electronic" | "postal_15d"
    pub party_scope: Option<String>,  // "domestic" | "foreign_no_domicile"
    pub custom_amount: Option<u32>,
    pub extract_text: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiblingCaseSuggestion {
    pub matter_code: String,
    pub title: String,
    pub case_type: String,
    pub reason: String,
    pub selected_by_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedNodeItem {
    pub step_key: String,
    pub title: String,
    pub node_kind: String,
    pub priority: String,
    pub suggested_due_date: String,
    pub suggested_time_hint: String,
    pub date_certainty: String,
    pub review_status: String,
    pub default_status: String,
    pub owner_hint: String,
    pub source_basis: String,
    pub notes: String,
    pub statutory_rule_id: Option<String>,
    pub postal_grace_applied: u32,
    pub foreign_extension_applied: bool,
    pub holiday_verified: bool,
    pub warning: Option<String>,
    pub internal_draft_start: String,
    pub internal_review_date: String,
    pub send_client_date: String,
    pub already_exists: bool,
    pub existing_node_code: Option<String>,
    pub existing_node_title: Option<String>,
    pub existing_due_date: Option<String>,
    pub selected_by_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationBundle {
    pub matched_matter_code: Option<String>,
    pub matched_matter_title: Option<String>,
    pub matched_matter_case_type: Option<String>,
    pub sibling_matters: Vec<SiblingCaseSuggestion>,
    pub detected_doc_kind: String,
    pub detected_party_role: String,
    pub detected_doc_date: Option<String>,
    pub detected_date_source: String,
    pub detected_hearing_time: Option<String>,
    pub anchor_date: String,
    pub service_mode: String,
    pub party_scope: String,
    pub requires_service_gate: bool,
    pub allow_foreign_extension: bool,
    pub allow_postal_grace: bool,
    pub selected_playbook: LegalPlaybook,
    pub alternative_playbooks: Vec<LegalPlaybookSummary>,
    pub coordination_warnings: Vec<String>,
    pub extracted_text_snippet: String,
    pub items: Vec<RecommendedNodeItem>,
    pub ai_used: bool,
    pub ai_summary: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptNodeItemInput {
    pub title: String,
    pub node_kind: String,
    #[serde(default)]
    pub priority: Option<String>,
    pub due_date: String,
    #[serde(default)]
    pub due_time: Option<String>,
    pub date_certainty: String,
    pub review_status: String,
    pub status: String,
    #[serde(default)]
    pub owner: Option<String>,
    pub source_basis: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub internal_draft_start: Option<String>,
    #[serde(default)]
    pub internal_review_date: Option<String>,
    #[serde(default)]
    pub send_client_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptRecommendationInput {
    pub matter_code: String,
    #[serde(default)]
    pub sibling_matter_codes: Vec<String>,
    pub dossier_entry_id: Option<i64>,
    pub document_title: Option<String>,
    pub selected_playbook_name: String,
    pub items: Vec<AdoptNodeItemInput>,
    #[serde(default = "default_true")]
    pub log_process_event: bool,
    pub update_matter_stage: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptRecommendationResult {
    pub created_nodes: Vec<NodeItem>,
    pub event_logged: bool,
    pub assigned_dossier_matter: Option<String>,
}

fn load_builtin_playbooks(config: &AppConfig) -> Result<Vec<LegalPlaybook>> {
    let local_path = config.skills_dir.join("legal-playbooks.json");
    if local_path.exists() {
        if let Ok(raw) = fs::read_to_string(&local_path) {
            if let Ok(parsed) = serde_json::from_str::<Vec<LegalPlaybook>>(&raw) {
                if !parsed.is_empty() {
                    return Ok(parsed);
                }
            }
        }
    }
    let parsed: Vec<LegalPlaybook> = serde_json::from_str(EMBEDDED_LEGAL_PLAYBOOKS)
        .map_err(|e| anyhow!("内置剧本规则 JSON 解析失败: {e}"))?;
    Ok(parsed)
}

pub fn load_playbooks(config: &AppConfig) -> Result<Vec<LegalPlaybook>> {
    if config.playbooks_path.exists() {
        let raw = fs::read_to_string(&config.playbooks_path)?;
        if let Ok(parsed) = serde_json::from_str::<Vec<LegalPlaybook>>(&raw) {
            if !parsed.is_empty() {
                return Ok(parsed);
            }
        }
    }
    let builtin = load_builtin_playbooks(config)?;
    if let Some(parent) = config.playbooks_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json_str) = serde_json::to_string_pretty(&builtin) {
        let _ = fs::write(&config.playbooks_path, json_str);
    }
    Ok(builtin)
}

pub fn save_playbooks(config: &AppConfig, playbooks: &[LegalPlaybook]) -> Result<()> {
    if let Some(parent) = config.playbooks_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = serde_json::to_string_pretty(playbooks)?;
    fs::write(&config.playbooks_path, content)?;
    Ok(())
}

pub fn upsert_playbook(config: &AppConfig, mut playbook: LegalPlaybook) -> Result<Vec<LegalPlaybook>> {
    if playbook.id.trim().is_empty() {
        playbook.id = format!("pb_custom_{}", chrono::Utc::now().timestamp());
    }
    if playbook.name.trim().is_empty() {
        anyhow::bail!("剧本名称不能为空");
    }
    let mut list = load_playbooks(config)?;
    if let Some(existing) = list.iter_mut().find(|p| p.id == playbook.id) {
        *existing = playbook;
    } else {
        list.insert(0, playbook);
    }
    save_playbooks(config, &list)?;
    Ok(list)
}

pub fn delete_playbook(config: &AppConfig, id: &str) -> Result<Vec<LegalPlaybook>> {
    let mut list = load_playbooks(config)?;
    list.retain(|p| p.id != id);
    if list.is_empty() {
        list = load_builtin_playbooks(config)?;
    }
    save_playbooks(config, &list)?;
    Ok(list)
}

pub fn reset_playbooks(config: &AppConfig) -> Result<Vec<LegalPlaybook>> {
    let builtin = load_builtin_playbooks(config)?;
    save_playbooks(config, &builtin)?;
    Ok(builtin)
}

fn decode_bytes_lossy_cn(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let (decoded, _, _) = encoding_rs::GB18030.decode(bytes);
    decoded.into_owned()
}

fn unescape_xml_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", "\n")
        .replace("&#13;", "")
        .replace("&nbsp;", " ")
}

fn strip_xml_tags(xml: &str, break_tags: &[&str], space_tags: &[&str]) -> String {
    let mut normalized = xml.to_string();
    for tag in break_tags {
        normalized = normalized.replace(tag, "\n");
    }
    for tag in space_tags {
        normalized = normalized.replace(tag, " ");
    }
    let mut out = String::with_capacity(normalized.len().min(16_384));
    let mut in_tag = false;
    for ch in normalized.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let unescaped = unescape_xml_entities(&out);
    unescaped
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(5500)
        .collect()
}

fn extract_docx_pure_rust(path: &Path) -> String {
    let Ok(file) = fs::File::open(path) else {
        return String::new();
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return String::new();
    };
    let mut parts = Vec::new();
    for entry_name in ["word/header1.xml", "word/document.xml"] {
        if let Ok(mut entry) = archive.by_name(entry_name) {
            let mut buf = Vec::new();
            if entry.read_to_end(&mut buf).is_ok() {
                let raw = String::from_utf8_lossy(&buf);
                let txt = strip_xml_tags(
                    &raw,
                    &["</w:p>", "</w:tr>", "<w:br/>", "<w:br />"],
                    &["</w:tc>", "<w:tab/>", "<w:tab />"],
                );
                if !txt.trim().is_empty() {
                    parts.push(txt);
                }
            }
        }
    }
    parts.join("\n").chars().take(5500).collect()
}

fn extract_xlsx_pure_rust(path: &Path) -> String {
    let Ok(file) = fs::File::open(path) else {
        return String::new();
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return String::new();
    };
    let mut chunks = Vec::new();

    if let Ok(mut wb) = archive.by_name("xl/workbook.xml") {
        let mut buf = Vec::new();
        if wb.read_to_end(&mut buf).is_ok() {
            let xml = String::from_utf8_lossy(&buf);
            if let Ok(re) = Regex::new(r#"name="([^"]+)""#) {
                let sheets: Vec<String> = re
                    .captures_iter(&xml)
                    .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
                    .take(12)
                    .collect();
                if !sheets.is_empty() {
                    chunks.push(format!("[工作表: {}]", sheets.join(", ")));
                }
            }
        }
    }

    let has_shared = {
        if let Ok(mut ss) = archive.by_name("xl/sharedStrings.xml") {
            let mut buf = Vec::new();
            if ss.read_to_end(&mut buf).is_ok() {
                let xml = String::from_utf8_lossy(&buf);
                let text = strip_xml_tags(&xml, &["</si>", "</t>"], &[]);
                if !text.is_empty() {
                    chunks.push(text);
                }
            }
            true
        } else {
            false
        }
    };
    if !has_shared {
        for idx in 1..=2 {
            let name = format!("xl/worksheets/sheet{}.xml", idx);
            if let Ok(mut sh) = archive.by_name(&name) {
                let mut buf = Vec::new();
                if sh.read_to_end(&mut buf).is_ok() {
                    let xml = String::from_utf8_lossy(&buf);
                    let text = strip_xml_tags(&xml, &["</row>"], &["</c>"]);
                    if !text.is_empty() {
                        chunks.push(text);
                    }
                }
            }
        }
    }

    chunks.join("\n").chars().take(5500).collect()
}

fn extract_ofd_pure_rust(path: &Path) -> String {
    let Ok(file) = fs::File::open(path) else {
        return String::new();
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return String::new();
    };
    let mut content_names: Vec<String> = (0..archive.len())
        .filter_map(|i| {
            let entry = archive.by_index(i).ok()?;
            let name = entry.name().to_string();
            if name.ends_with("Content.xml") || name.ends_with("Document.xml") {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    content_names.sort();

    let Ok(re_text_code) = Regex::new(r"(?s)<(?:ofd:)?TextCode\b[^>]*>(.*?)</(?:ofd:)?TextCode>")
    else {
        return String::new();
    };

    let mut lines = Vec::new();
    for name in content_names.into_iter().take(4) {
        if let Ok(mut entry) = archive.by_name(&name) {
            let mut buf = Vec::new();
            if entry.read_to_end(&mut buf).is_ok() {
                let xml = String::from_utf8_lossy(&buf);
                let mut page_tokens = Vec::new();
                for cap in re_text_code.captures_iter(&xml) {
                    if let Some(m) = cap.get(1) {
                        let t = unescape_xml_entities(m.as_str()).trim().to_string();
                        if !t.is_empty() {
                            page_tokens.push(t);
                        }
                    }
                }
                if !page_tokens.is_empty() {
                    lines.push(page_tokens.join(" "));
                }
            }
        }
    }
    lines.join("\n").chars().take(5500).collect()
}

fn decode_rfc2047_words(raw: &str) -> String {
    use base64::Engine as _;
    let Ok(re) = Regex::new(r"(?i)=\?([^?]+)\?([BQ])\?([^?]+)\?=") else {
        return raw.to_string();
    };
    re.replace_all(raw, |caps: &regex::Captures| {
        let charset = caps[1].to_ascii_lowercase();
        let encoding = caps[2].to_ascii_uppercase();
        let payload = &caps[3];
        let bytes = if encoding == "B" {
            base64::engine::general_purpose::STANDARD
                .decode(payload.trim())
                .unwrap_or_default()
        } else {
            decode_quoted_printable_bytes(&payload.replace('_', " "))
        };
        if bytes.is_empty() {
            return caps[0].to_string();
        }
        if charset.contains("gb") {
            let (s, _, _) = encoding_rs::GB18030.decode(&bytes);
            s.into_owned()
        } else {
            decode_bytes_lossy_cn(&bytes)
        }
    })
    .into_owned()
}

fn decode_quoted_printable_bytes(input: &str) -> Vec<u8> {
    let cleaned = input.replace("=\r\n", "").replace("=\n", "");
    let raw = cleaned.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'=' && i + 2 < raw.len() {
            if let (Some(h), Some(l)) = (
                (raw[i + 1] as char).to_digit(16),
                (raw[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

fn extract_eml_pure_rust(path: &Path) -> String {
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    let raw = decode_bytes_lossy_cn(&bytes[..bytes.len().min(256 * 1024)]);
    let normalized = raw.replace("\r\n", "\n");
    let (headers_raw, body_raw) = normalized
        .split_once("\n\n")
        .unwrap_or((normalized.as_str(), ""));

    let mut headers = Vec::new();
    let mut is_qp = false;
    let mut is_base64 = false;
    for line in headers_raw.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("subject:")
            || lower.starts_with("from:")
            || lower.starts_with("to:")
            || lower.starts_with("date:")
        {
            headers.push(decode_rfc2047_words(line));
        } else if lower.contains("content-transfer-encoding:") {
            if lower.contains("quoted-printable") {
                is_qp = true;
            } else if lower.contains("base64") {
                is_base64 = true;
            }
        }
    }

    let body_decoded = if is_qp {
        decode_bytes_lossy_cn(&decode_quoted_printable_bytes(body_raw))
    } else if is_base64 && !body_raw.contains("Content-Type:") {
        use base64::Engine as _;
        let compact: String = body_raw.lines().map(str::trim).collect();
        base64::engine::general_purpose::STANDARD
            .decode(compact.as_bytes())
            .map(|b| decode_bytes_lossy_cn(&b))
            .unwrap_or_else(|_| body_raw.to_string())
    } else {
        body_raw.to_string()
    };

    let clean_body = if body_decoded.contains("<html") || body_decoded.contains("<div") {
        strip_xml_tags(&body_decoded, &["</p>", "</div>", "<br>", "<br/>"], &[])
    } else {
        body_decoded
    };

    let mut combined = headers.join("\n");
    if !clean_body.trim().is_empty() {
        combined.push('\n');
        combined.push_str(clean_body.trim());
    }
    combined.chars().take(5500).collect()
}

fn extract_text_with_encoding(path: &Path, is_html: bool) -> String {
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    let sliced = &bytes[..bytes.len().min(32 * 1024)];
    let text = decode_bytes_lossy_cn(sliced);
    if is_html {
        strip_xml_tags(&text, &["</p>", "</div>", "</tr>", "<br>", "<br/>", "</li>"], &["</td>"])
    } else {
        text.chars().take(5500).collect()
    }
}

fn ensure_vision_ocr_binary() -> Option<&'static PathBuf> {
    static VISION_BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    VISION_BIN
        .get_or_init(|| {
            if !cfg!(target_os = "macos") {
                return None;
            }
            let base_dir = std::env::var_os("CASY_DATA_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from("/tmp"))
                        .join(".casy-next")
                });
            let bin_dir = base_dir.join("bin");
            let swift_path = bin_dir.join("casy_vision_ocr.swift");
            let bin_path = bin_dir.join("casy-vision-ocr");
            let marker = "// casy-vision-ocr v1";

            if bin_path.exists() {
                if let Ok(existing) = fs::read_to_string(&swift_path) {
                    if existing.contains(marker) {
                        return Some(bin_path);
                    }
                }
            }

            let swiftc = Path::new("/usr/bin/swiftc");
            if !swiftc.exists() {
                return None;
            }
            let _ = fs::create_dir_all(&bin_dir);
            let swift_src = r#"// casy-vision-ocr v1
import Foundation
import Vision
import AppKit
import PDFKit

func recognizeCGImage(_ cgImage: CGImage) -> String {
    let semaphore = DispatchSemaphore(value: 0)
    var lines: [String] = []
    let request = VNRecognizeTextRequest { req, _ in
        if let results = req.results as? [VNRecognizedTextObservation] {
            for obs in results {
                if let top = obs.topCandidates(1).first {
                    let s = top.string.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !s.isEmpty { lines.append(s) }
                }
            }
        }
        semaphore.signal()
    }
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = true
    request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"]
    let handler = VNImageRequestHandler(cgImage: cgImage, orientation: .up, options: [:])
    do {
        try handler.perform([request])
        _ = semaphore.wait(timeout: .now() + 20)
    } catch {
        return ""
    }
    return lines.joined(separator: "\n")
}

func renderPDFPage(_ page: PDFPage) -> CGImage? {
    let rect = page.bounds(for: .mediaBox)
    guard rect.width > 0 && rect.height > 0 else { return nil }
    let targetWidth: CGFloat = min(max(rect.width * 2.0, 1200), 2600)
    let scale = targetWidth / rect.width
    let w = max(1, Int(rect.width * scale))
    let h = max(1, Int(rect.height * scale))
    guard let space = CGColorSpace(name: CGColorSpace.sRGB),
          let ctx = CGContext(
              data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
              space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
          ) else { return nil }
    ctx.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
    ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
    ctx.scaleBy(x: scale, y: scale)
    ctx.translateBy(x: -rect.origin.x, y: -rect.origin.y)
    page.draw(with: .mediaBox, to: ctx)
    return ctx.makeImage()
}

guard CommandLine.arguments.count >= 2 else { exit(1) }
let path = CommandLine.arguments[1]
let url = URL(fileURLWithPath: path)
let ext = url.pathExtension.lowercased()
var chunks: [String] = []

if ext == "pdf" {
    if let doc = PDFDocument(url: url) {
        let count = min(doc.pageCount, 2)
        for i in 0..<count {
            if let page = doc.page(at: i), let img = renderPDFPage(page) {
                let text = recognizeCGImage(img)
                if !text.isEmpty { chunks.append(text) }
            }
        }
    }
} else if let nsImg = NSImage(contentsOf: url) {
    var rect = CGRect(origin: .zero, size: nsImg.size)
    if let cgImg = nsImg.cgImage(forProposedRect: &rect, context: nil, hints: nil) {
        let text = recognizeCGImage(cgImg)
        if !text.isEmpty { chunks.append(text) }
    }
}

print(chunks.joined(separator: "\n"))
"#;
            if fs::write(&swift_path, swift_src).is_err() {
                return None;
            }
            let status = Command::new(swiftc)
                .args(["-O", "-framework", "Vision", "-framework", "AppKit", "-framework", "PDFKit"])
                .arg(&swift_path)
                .arg("-o")
                .arg(&bin_path)
                .status()
                .ok()?;
            if status.success() && bin_path.exists() {
                Some(bin_path)
            } else {
                None
            }
        })
        .as_ref()
}

pub fn vision_ocr_extract(path: &Path) -> String {
    if !path.exists() || !path.is_file() {
        return String::new();
    }
    let Some(bin) = ensure_vision_ocr_binary() else {
        return String::new();
    };
    let Ok(out) = Command::new(bin).arg(path).output() else {
        return String::new();
    };
    if !out.status.success() {
        return String::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .chars()
        .take(5500)
        .collect()
}

pub fn extract_doc_head_text(path: &Path) -> String {
    if !path.exists() || !path.is_file() {
        return String::new();
    }
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    if matches!(
        ext.as_str(),
        "txt" | "md" | "csv" | "json" | "log" | "yaml" | "yml" | "xml"
    ) {
        return extract_text_with_encoding(path, false);
    }
    if matches!(ext.as_str(), "html" | "htm") {
        return extract_text_with_encoding(path, true);
    }
    if ext == "eml" {
        return extract_eml_pure_rust(path);
    }
    if ext == "docx" {
        return extract_docx_pure_rust(path);
    }
    if ext == "xlsx" {
        return extract_xlsx_pure_rust(path);
    }
    if ext == "ofd" {
        return extract_ofd_pure_rust(path);
    }
    if matches!(ext.as_str(), "doc" | "rtf") {
        if cfg!(target_os = "macos") {
            if let Ok(out) = Command::new("/usr/bin/textutil")
                .args(["-convert", "txt", "-stdout"])
                .arg(path)
                .output()
            {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !s.is_empty() {
                        return s.chars().take(5500).collect();
                    }
                }
            }
        }
        return String::new();
    }
    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "heic" | "tiff" | "tif" | "bmp"
    ) {
        return vision_ocr_extract(path);
    }

    if ext != "pdf" {
        return String::new();
    }

    let py = resolve_python_bin();
    let script = r#"
import sys
from pathlib import Path
p = Path(sys.argv[1])
out = []
try:
    try:
        import fitz
        doc = fitz.open(str(p))
        for i in range(min(3, len(doc))):
            out.append(doc[i].get_text("text") or "")
    except Exception:
        from pypdf import PdfReader
        reader = PdfReader(str(p))
        for i in range(min(3, len(reader.pages))):
            out.append(reader.pages[i].extract_text() or "")
except Exception:
    pass
txt = "\n".join(x.strip() for x in out if x and x.strip())
print(txt[:5500])
"#;

    let text_from_pdf = Command::new(&py)
        .arg("-c")
        .arg(script)
        .arg(path.to_string_lossy().to_string())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .chars()
                .take(5500)
                .collect::<String>()
        })
        .unwrap_or_default();

    let non_ws_chars = text_from_pdf
        .chars()
        .filter(|c| !c.is_whitespace())
        .count();
    if non_ws_chars >= 24 {
        return text_from_pdf;
    }

    let ocr_text = vision_ocr_extract(path);
    if !ocr_text.trim().is_empty() {
        ocr_text
    } else {
        text_from_pdf
    }
}

fn parse_flexible_ymd(raw: &str) -> Option<String> {
    let cleaned = raw
        .replace('年', "-")
        .replace('月', "-")
        .replace('日', "")
        .replace('/', "-")
        .replace('.', "-");
    let parts: Vec<&str> = cleaned.split('-').map(|s| s.trim()).collect();
    if parts.len() != 3 {
        return None;
    }
    let y: i32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let d: u32 = parts[2].parse().ok()?;
    let nd = NaiveDate::from_ymd_opt(y, m, d)?;
    Some(nd.format("%Y-%m-%d").to_string())
}

fn detect_date_and_time_from_text(
    text: &str,
    dossier_doc_date: &str,
    today: NaiveDate,
) -> (String, String, Option<String>) {
    let re_hearing = Regex::new(
        r"(?:开庭(?:时间|日期)?|口头审理(?:时间|日期)?|听证(?:时间|日期)?|传唤(?:时间|日期)?)[：:\s为于定于]*((?:20\d{2})[-年/\.]\s*(?:0?[1-9]|1[0-2])[-月/\.]\s*(?:0?[1-9]|[12]\d|3[01])日?)(?:[^\d\n]{0,12}(\d{1,2}[:：]\d{2}))?",
    )
    .ok();
    if let Some(re) = re_hearing {
        if let Some(caps) = re.captures(text) {
            if let Some(d) = caps.get(1).and_then(|m| parse_flexible_ymd(m.as_str())) {
                let time_hint = caps.get(2).map(|m| m.as_str().replace('：', ":"));
                return (d, "正文庭审/口审日".into(), time_hint);
            }
        }
    }

    let re_service = Regex::new(
        r"(?:实际送达|送达(?:回证|日期|之日)?|签收(?:日期|之日)?|进入(?:当事人)?电子系统(?:日期|之日)?)[：:\s为于]*((?:20\d{2})[-年/\.]\s*(?:0?[1-9]|1[0-2])[-月/\.]\s*(?:0?[1-9]|[12]\d|3[01])日?)",
    )
    .ok();
    if let Some(re) = re_service {
        if let Some(caps) = re.captures(text) {
            if let Some(d) = caps.get(1).and_then(|m| parse_flexible_ymd(m.as_str())) {
                return (d, "正文送达日".into(), None);
            }
        }
    }

    let re_dispatch = Regex::new(
        r"(?:发文[日日期]?|签署日期|会签日期|决定日期|通知日期|落款日期)[：:\s为于]*((?:20\d{2})[-年/\.]\s*(?:0?[1-9]|1[0-2])[-月/\.]\s*(?:0?[1-9]|[12]\d|3[01])日?)",
    )
    .ok();
    if let Some(re) = re_dispatch {
        if let Some(caps) = re.captures(text) {
            if let Some(d) = caps.get(1).and_then(|m| parse_flexible_ymd(m.as_str())) {
                return (d, "正文发文/签署日".into(), None);
            }
        }
    }

    let re_any_cn = Regex::new(r"(20\d{2})\s*年\s*(0?[1-9]|1[0-2])\s*月\s*(0?[1-9]|[12]\d|3[01])\s*日").ok();
    if let Some(re) = re_any_cn {
        if let Some(m) = re.find(text) {
            if let Some(d) = parse_flexible_ymd(m.as_str()) {
                return (d, "正文提及日期".into(), None);
            }
        }
    }

    if !dossier_doc_date.trim().is_empty() && NaiveDate::parse_from_str(dossier_doc_date.trim(), "%Y-%m-%d").is_ok() {
        return (dossier_doc_date.trim().to_string(), "文件名日期".into(), None);
    }

    let re_any_iso = Regex::new(r"(20\d{2})-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])").ok();
    if let Some(re) = re_any_iso {
        if let Some(m) = re.find(text) {
            return (m.as_str().to_string(), "文本日期".into(), None);
        }
    }

    (
        today.format("%Y-%m-%d").to_string(),
        "今日默认(待核)".into(),
        None,
    )
}

fn infer_service_mode_from_text(hay: &str) -> String {
    if hay.contains("电子方式送达")
        || hay.contains("电子送达")
        || hay.contains("电子发文")
        || hay.contains("电子申请系统")
    {
        "electronic".into()
    } else if hay.contains("挂号信") || hay.contains("邮寄送达") || hay.contains("邮政特快") {
        "postal_15d".into()
    } else {
        "unconfirmed".into()
    }
}

fn infer_party_scope(hay: &str, matter: Option<&Matter>) -> String {
    let mut scope_text = hay.to_string();
    if let Some(m) = matter {
        scope_text.push(' ');
        scope_text.push_str(&m.client_group);
        scope_text.push(' ');
        scope_text.push_str(&m.parties);
        scope_text.push(' ');
        scope_text.push_str(&m.title);
    }
    let lower = scope_text.to_lowercase();
    if scope_text.contains("没有住所")
        || scope_text.contains("涉外")
        || scope_text.contains("30日")
        || scope_text.contains("韩国")
        || scope_text.contains("日本")
        || scope_text.contains("德国")
        || lower.contains("inc.")
        || lower.contains("ltd.")
        || lower.contains("gmbh")
        || lower.contains("corp.")
        || lower.contains("k.k.")
        || lower.contains("foreign")
    {
        "foreign_no_domicile".into()
    } else {
        "domestic".into()
    }
}

fn score_playbook(
    pb: &LegalPlaybook,
    hay_lower: &str,
    matter_case_type: &str,
    stage_folder: &str,
    party_role: &str,
) -> i32 {
    let mut score = pb.priority / 10;

    let mut kw_hits = 0i32;
    let mut kw_score = 0i32;
    for kw in &pb.doc_keywords {
        let k = kw.to_lowercase();
        if !k.is_empty() && hay_lower.contains(&k) {
            kw_hits += 1;
            let bonus = if k.chars().count() >= 4 { 42 } else { 26 };
            kw_score += bonus;
        }
    }
    score += kw_score.min(160);
    if kw_hits >= 2 {
        score += 18;
    }

    if !matter_case_type.is_empty() {
        if pb.case_types.iter().any(|ct| ct == matter_case_type) {
            score += 28;
        } else if pb.case_types.iter().any(|ct| ct == "全部") {
            score += 6;
        } else if kw_hits == 0 {
            score -= 18;
        }
    }

    if !stage_folder.is_empty() && pb.stage_folders.iter().any(|sf| sf == stage_folder) {
        score += 14;
    }

    if !party_role.is_empty() {
        if pb.party_roles.iter().any(|pr| pr == party_role) {
            score += 12;
        }
    }

    score
}

fn normalize_patent_stem(raw: &str) -> Vec<String> {
    let Ok(re) = Regex::new(r"(?i)(?:ZL)?(\d{8,12})(?:\.[\dX])?") else {
        return Vec::new();
    };
    re.captures_iter(raw)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .collect()
}

fn detect_siblings(
    pepin: &Connection,
    today: NaiveDate,
    primary_matter: Option<&Matter>,
    secondary_codes: &[String],
) -> Vec<SiblingCaseSuggestion> {
    let Ok(all_matters) = list_matters(pepin, today, None, None, false) else {
        return Vec::new();
    };
    let primary_mc = primary_matter.map(|m| m.matter_code.as_str()).unwrap_or("");
    let primary_patents: HashSet<String> = primary_matter
        .map(|m| normalize_patent_stem(&m.patent_no).into_iter().collect())
        .unwrap_or_default();

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if !primary_mc.is_empty() {
        seen.insert(primary_mc.to_string());
    }

    // 1. Direct secondary hits from the document itself
    for sc in secondary_codes {
        if seen.contains(sc) {
            continue;
        }
        if let Some(m) = all_matters.iter().find(|x| &x.matter_code == sc) {
            seen.insert(sc.clone());
            out.push(SiblingCaseSuggestion {
                matter_code: m.matter_code.clone(),
                title: m.title.clone(),
                case_type: m.case_type.clone(),
                reason: "文件案号或正文同时涉及该案".into(),
                selected_by_default: true,
            });
        }
    }

    // 2. Patent siblings from SQLite matters table
    if !primary_patents.is_empty() {
        for m in &all_matters {
            if seen.contains(&m.matter_code) {
                continue;
            }
            let stems = normalize_patent_stem(&m.patent_no);
            if let Some(shared) = stems.into_iter().find(|st| primary_patents.contains(st)) {
                seen.insert(m.matter_code.clone());
                out.push(SiblingCaseSuggestion {
                    matter_code: m.matter_code.clone(),
                    title: m.title.clone(),
                    case_type: m.case_type.clone(),
                    reason: format!("共享同一专利 {}（{}）", shared, m.case_type),
                    selected_by_default: false,
                });
            }
        }
    }

    out
}

fn resolve_rule_id_for_step(
    step: &PlaybookStepTemplate,
    pb: &LegalPlaybook,
    party_scope: &str,
    service_mode: &str,
) -> (Option<String>, bool) {
    let mut rule = step.statutory_rule_id.clone();
    let mut foreign_applied = false;

    if party_scope == "foreign_no_domicile" && pb.allow_foreign_extension {
        if let Some(fr) = &step.foreign_rule_id {
            if !fr.trim().is_empty() {
                rule = Some(fr.clone());
                foreign_applied = true;
            }
        }
    }

    if service_mode == "postal_15d" && pb.allow_postal_grace {
        if let Some(pr) = &step.postal_rule_id {
            if !pr.trim().is_empty() {
                rule = Some(pr.clone());
            }
        }
    }

    (rule, foreign_applied)
}

fn compute_rule_with_service_mode(
    rule_id: &str,
    anchor_date: &str,
    service_mode: &str,
    allow_postal_grace: bool,
    custom_amount: Option<u32>,
) -> Result<(crate::deadlines::DeadlineResult, u32)> {
    let mut res = calculate_deadline(rule_id, anchor_date, custom_amount)?;
    let mut postal_grace = res.postal_grace_days;
    // If user chose postal_15d and playbook allows postal grace, ensure +15d is applied once
    if service_mode == "postal_15d" && allow_postal_grace && res.postal_grace_days == 0 {
        let base = NaiveDate::parse_from_str(anchor_date, "%Y-%m-%d")?;
        let shifted = (base + Duration::days(15)).format("%Y-%m-%d").to_string();
        let shifted_res = calculate_deadline(rule_id, &shifted, custom_amount)?;
        res = shifted_res;
        res.base_date = anchor_date.to_string();
        res.effective_base_date = shifted;
        res.postal_grace_days = 15;
        postal_grace = 15;
    }
    Ok((res, postal_grace))
}

fn find_duplicate_node<'a>(
    existing_nodes: &'a [NodeItem],
    step: &PlaybookStepTemplate,
    resolved_title: &str,
    suggested_due_date: &str,
) -> Option<&'a NodeItem> {
    let sug_nd = NaiveDate::parse_from_str(suggested_due_date, "%Y-%m-%d").ok();
    let title_lower = resolved_title.to_lowercase();

    for node in existing_nodes {
        let nt_lower = node.title.to_lowercase();
        let mut kw_match = false;
        for kw in &step.dedup_keywords {
            let k = kw.trim().to_lowercase();
            if !k.is_empty() && nt_lower.contains(&k) {
                kw_match = true;
                break;
            }
        }
        if !kw_match {
            // Check exact title core overlap (stripping leading matter code)
            let trimmed_step = title_lower
                .split_once(' ')
                .map(|(_, rest)| rest.trim())
                .unwrap_or(title_lower.as_str());
            if trimmed_step.chars().count() >= 6 && nt_lower.contains(trimmed_step) {
                kw_match = true;
            }
        }
        if !kw_match {
            continue;
        }

        if !is_node_closed(&node.status) {
            return Some(node);
        }
        if let (Some(sd), Ok(ed)) = (
            sug_nd,
            NaiveDate::parse_from_str(node.due_date.trim(), "%Y-%m-%d"),
        ) {
            if (sd - ed).num_days().abs() <= 21 {
                return Some(node);
            }
        }
    }
    None
}

pub fn analyze_with_connections(
    pepin: &Connection,
    wb: Option<&Connection>,
    playbooks: &[LegalPlaybook],
    req: &RecommendationRequest,
    pre_extracted_text: Option<String>,
) -> Result<RecommendationBundle> {
    if playbooks.is_empty() {
        anyhow::bail!("剧本库为空，请先加载或创建流程剧本");
    }
    let today = today_date();
    let cal = HolidayCalendar::builtin();

    let mut dossier_entry: Option<DossierEntry> = None;
    if let (Some(eid), Some(wb_conn)) = (req.dossier_entry_id, wb) {
        dossier_entry = list_dossier_entries(wb_conn, None, None, None, None, None, None)
            .ok()
            .and_then(|list| list.into_iter().find(|e| e.id == eid));
    }

    let resolved_path = req
        .file_path
        .clone()
        .or_else(|| dossier_entry.as_ref().map(|e| e.full_path.clone()))
        .unwrap_or_default();

    let extracted_text = if let Some(t) = pre_extracted_text {
        t
    } else if req.extract_text.unwrap_or(true) && !resolved_path.is_empty() {
        extract_doc_head_text(Path::new(&resolved_path))
    } else {
        String::new()
    };

    let original_name = dossier_entry
        .as_ref()
        .map(|e| e.original_name.clone())
        .or_else(|| {
            Path::new(&resolved_path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
        })
        .or_else(|| req.raw_title.clone())
        .unwrap_or_default();

    let parent_dir = dossier_entry
        .as_ref()
        .map(|e| e.parent_rel_dir.clone())
        .unwrap_or_default();
    let raw_text_val = req.raw_text.as_deref().unwrap_or("");
    let raw_title_val = req.raw_title.as_deref().unwrap_or("");

    let matcher = MatterMatcher::from_conn(pepin).ok();
    let parsed_file_meta = if !original_name.is_empty() || !resolved_path.is_empty() {
        Some(parse_legal_filename_with_matcher(
            &resolved_path,
            &original_name,
            matcher.as_ref(),
        ))
    } else {
        None
    };

    let mut primary_matter_code = req
        .matter_code
        .as_deref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            dossier_entry
                .as_ref()
                .map(|e| e.matter_code.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            parsed_file_meta
                .as_ref()
                .map(|m| m.matter_code.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    let combined_for_match = format!(
        "{}\n{}\n{}\n{}\n{}",
        original_name, parent_dir, raw_title_val, raw_text_val, extracted_text
    );
    let mut secondary_codes: Vec<String> = Vec::new();
    if let Some(m) = matcher.as_ref() {
        let (dm_primary, dm_sec) = m.match_text(&combined_for_match);
        if primary_matter_code.is_none() && !dm_primary.is_empty() {
            primary_matter_code = Some(dm_primary);
        }
        secondary_codes = dm_sec;
    }
    if let Some(de) = dossier_entry.as_ref() {
        for part in de.secondary_matters.split(',') {
            let trimmed = part.trim().to_string();
            if !trimmed.is_empty() && !secondary_codes.contains(&trimmed) {
                secondary_codes.push(trimmed);
            }
        }
    }

    let all_matters = list_matters(pepin, today, None, None, true).unwrap_or_default();
    let matched_matter: Option<Matter> = primary_matter_code
        .as_deref()
        .and_then(|mc| all_matters.iter().find(|m| m.matter_code == mc).cloned());

    let sibling_matters = detect_siblings(pepin, today, matched_matter.as_ref(), &secondary_codes);

    // Enrich search hay with case context if in matter_flow or dossier mode
    let mut full_hay = combined_for_match.clone();
    let mut matter_dossier_hints = String::new();
    if req.mode == "matter_flow" {
        if let (Some(mc), Some(wb_conn)) = (primary_matter_code.as_deref(), wb) {
            if let Ok(entries) = list_dossier_entries(wb_conn, Some(mc), None, None, None, None, Some("recent")) {
                for e in entries.iter().take(6) {
                    matter_dossier_hints.push_str(&format!(" {} {}", e.original_name, e.form_tags));
                }
            }
        }
    }
    if let Some(ref m) = matched_matter {
        full_hay.push_str(&format!(
            "\n{} {} {} {} {}",
            m.case_type, m.title, m.stage_summary, m.next_steps_summary, matter_dossier_hints
        ));
    }

    let stage_folder = dossier_entry
        .as_ref()
        .map(|e| e.stage_folder.clone())
        .or_else(|| parsed_file_meta.as_ref().map(|p| p.stage_folder.clone()))
        .unwrap_or_default();
    let mut party_role = dossier_entry
        .as_ref()
        .map(|e| e.party_role.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| parsed_file_meta.as_ref().map(|p| p.party_role.clone()))
        .unwrap_or_default();
    if party_role.is_empty() {
        if let Some(ref m) = matched_matter {
            if m.title.contains("原告") {
                party_role = "原告".into();
            } else if m.title.contains("被告") {
                party_role = "被告".into();
            } else if m.title.contains("第三人") {
                party_role = "第三人".into();
            }
        }
    }

    let matter_case_type = matched_matter
        .as_ref()
        .map(|m| m.case_type.as_str())
        .unwrap_or("");
    let hay_lower = full_hay.to_lowercase();

    let mut scored_pbs: Vec<(i32, &LegalPlaybook)> = playbooks
        .iter()
        .map(|pb| {
            (
                score_playbook(pb, &hay_lower, matter_case_type, &stage_folder, &party_role),
                pb,
            )
        })
        .collect();
    scored_pbs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));

    let selected_playbook = if let Some(ref forced_id) = req.playbook_id {
        playbooks
            .iter()
            .find(|p| &p.id == forced_id)
            .cloned()
            .unwrap_or_else(|| scored_pbs[0].1.clone())
    } else {
        scored_pbs[0].1.clone()
    };

    let alternative_playbooks: Vec<LegalPlaybookSummary> = scored_pbs
        .iter()
        .map(|(sc, pb)| LegalPlaybookSummary {
            id: pb.id.clone(),
            name: pb.name.clone(),
            case_types: pb.case_types.clone(),
            summary: pb.summary.clone(),
            score: *sc,
        })
        .collect();

    let dossier_doc_date = dossier_entry
        .as_ref()
        .map(|e| e.doc_date.as_str())
        .or_else(|| parsed_file_meta.as_ref().map(|p| p.doc_date.as_str()))
        .unwrap_or("");

    let (auto_anchor, auto_source, hearing_time) =
        detect_date_and_time_from_text(&full_hay, dossier_doc_date, today);
    let (anchor_date, detected_date_source) = match req.anchor_date.as_deref() {
        Some(custom)
            if !custom.trim().is_empty()
                && NaiveDate::parse_from_str(custom.trim(), "%Y-%m-%d").is_ok() =>
        {
            (custom.trim().to_string(), "人工指定起算日".into())
        }
        _ => (auto_anchor.clone(), auto_source.clone()),
    };
    let anchor_nd = NaiveDate::parse_from_str(&anchor_date, "%Y-%m-%d").unwrap_or(today);

    let service_mode = match req.service_mode.as_deref() {
        Some(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => infer_service_mode_from_text(&full_hay),
    };
    let party_scope = match req.party_scope.as_deref() {
        Some(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => infer_party_scope(&full_hay, matched_matter.as_ref()),
    };

    let existing_nodes = if let Some(mc) = primary_matter_code.as_deref() {
        list_nodes(pepin, today, Some(mc), None, None, false, false, None).unwrap_or_default()
    } else {
        Vec::new()
    };

    // Precompute primary statutory deadline for steps referencing "deadline_workdays"
    let mut cached_deadlines: HashMap<String, (crate::deadlines::DeadlineResult, u32, bool)> =
        HashMap::new();
    for step in &selected_playbook.steps {
        if step.anchor_mode == "statutory_rule" {
            let (resolved_rule, foreign_applied) =
                resolve_rule_id_for_step(step, &selected_playbook, &party_scope, &service_mode);
            if let Some(ref rid) = resolved_rule {
                let custom = if step.offset_value > 0 {
                    req.custom_amount.or(Some(step.offset_value as u32))
                } else {
                    req.custom_amount
                };
                if let Ok((dl, grace)) = compute_rule_with_service_mode(
                    rid,
                    &anchor_date,
                    &service_mode,
                    selected_playbook.allow_postal_grace,
                    custom,
                ) {
                    cached_deadlines.insert(
                        step.statutory_rule_id.clone().unwrap_or_else(|| rid.clone()),
                        (dl, grace, foreign_applied),
                    );
                }
            }
        }
    }

    let matter_label = primary_matter_code
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("本案");
    let mut coordination_warnings: Vec<String> = Vec::new();
    if !selected_playbook.cross_track_alert.trim().is_empty() {
        coordination_warnings.push(selected_playbook.cross_track_alert.clone());
    }
    if !sibling_matters.is_empty() {
        let sib_labels: Vec<String> = sibling_matters
            .iter()
            .take(5)
            .map(|s| format!("{}({})", s.matter_code, s.case_type))
            .collect();
        coordination_warnings.push(format!(
            "【关联案件识别】同专利或同文书存在平行关联案件：{}；可在下方勾选是否同步推演或保持单案记录。",
            sib_labels.join("、")
        ));
    }

    let gate_blocked = selected_playbook.requires_service_gate && service_mode == "unconfirmed";
    if gate_blocked {
        coordination_warnings.push(
            "【送达日闸门已触发】当前起算日来自文件落款/发文/文件名/默认日期，尚未核实电子送达进入系统日或邮寄送达回证；系统已自动将法定期限标记为「⚠️ 期限待核」，请在核实送达后切换上方送达方式！".into(),
        );
    }

    let mut unverified_2027_seen = false;
    let mut items: Vec<RecommendedNodeItem> = Vec::new();

    for step in &selected_playbook.steps {
        let title = step.title_template.replace("{matterCode}", matter_label);
        let (resolved_rule, foreign_applied) =
            resolve_rule_id_for_step(step, &selected_playbook, &party_scope, &service_mode);

        let mut suggested_due = anchor_date.clone();
        let mut suggested_time = String::new();
        let mut postal_applied = 0u32;
        let mut holiday_verified = true;
        let mut warning_opt: Option<String> = None;
        let mut basis = step.source_hint.clone();
        let mut internal_draft_start = String::new();
        let mut internal_review_date = String::new();
        let mut send_client_date = String::new();
        let mut date_certainty = "内部规划".to_string();
        let mut review_status = "✅ 已核对".to_string();

        match step.anchor_mode.as_str() {
            "statutory_rule" => {
                if let Some(ref rid) = resolved_rule {
                    let custom = if step.offset_value > 0 {
                        req.custom_amount.or(Some(step.offset_value as u32))
                    } else {
                        req.custom_amount
                    };
                    if let Ok((dl, grace)) = compute_rule_with_service_mode(
                        rid,
                        &anchor_date,
                        &service_mode,
                        selected_playbook.allow_postal_grace,
                        custom,
                    ) {
                        suggested_due = dl.final_due_date.clone();
                        postal_applied = grace;
                        holiday_verified = dl.holiday_verified;
                        warning_opt = dl.warning.clone();
                        internal_draft_start = dl.internal_draft_start;
                        internal_review_date = dl.internal_review_date;
                        send_client_date = dl.send_client_date;
                        if basis.trim().is_empty() {
                            basis = dl.basis.clone();
                        } else {
                            basis = format!("{}｜{}", basis, dl.rule_label);
                        }
                        if gate_blocked {
                            date_certainty = "期限待核".into();
                            review_status = "⚠️ 期限待核".into();
                            let msg = "尚未核实送达日（请确认电子系统进入日或邮寄+15日邮路）";
                            warning_opt = Some(match warning_opt {
                                Some(w) => format!("{msg}；{w}"),
                                None => msg.into(),
                            });
                        } else if !dl.holiday_verified {
                            date_certainty = "期限待核".into();
                            review_status = "⚠️ 期限待核".into();
                            unverified_2027_seen = true;
                        } else {
                            date_certainty = "正式日期".into();
                            review_status = "✅ 已核对".into();
                        }
                    }
                }
            }
            "deadline_workdays" => {
                let cache_key = step
                    .statutory_rule_id
                    .clone()
                    .or_else(|| resolved_rule.clone())
                    .unwrap_or_default();
                let dl_pair = cached_deadlines.get(&cache_key).cloned().or_else(|| {
                    resolved_rule.as_ref().and_then(|rid| {
                        compute_rule_with_service_mode(
                            rid,
                            &anchor_date,
                            &service_mode,
                            selected_playbook.allow_postal_grace,
                            req.custom_amount,
                        )
                        .ok()
                        .map(|(d, g)| (d, g, foreign_applied))
                    })
                });
                if let Some((dl, grace, f_applied)) = dl_pair {
                    postal_applied = grace;
                    let parent_due =
                        NaiveDate::parse_from_str(&dl.final_due_date, "%Y-%m-%d").unwrap_or(anchor_nd);
                    let mut target = cal.add_workdays(parent_due, step.offset_value as i32);
                    if target < anchor_nd {
                        let min_next = cal.add_workdays(anchor_nd, 1);
                        target = if min_next <= parent_due { min_next } else { parent_due };
                    }
                    suggested_due = target.format("%Y-%m-%d").to_string();
                    holiday_verified = cal.covers_year(target.year());
                    if gate_blocked || !holiday_verified {
                        date_certainty = "期限待核".into();
                        review_status = "⚠️ 期限待核".into();
                    } else {
                        date_certainty = "内部规划".into();
                        review_status = "✅ 已核对".into();
                    }
                    let _ = f_applied;
                }
            }
            "anchor_plus_workdays" => {
                let target = cal.add_workdays(anchor_nd, step.offset_value as i32);
                suggested_due = target.format("%Y-%m-%d").to_string();
                holiday_verified = cal.covers_year(target.year());
                date_certainty = if gate_blocked && step.offset_value > 0 {
                    "预估时间".into()
                } else {
                    "内部规划".into()
                };
                review_status = if holiday_verified {
                    "✅ 已核对".into()
                } else {
                    "⚠️ 期限待核".into()
                };
            }
            "anchor_plus_days" => {
                let raw = anchor_nd + Duration::days(step.offset_value);
                let (target, _) = cal.extend_to_workday(raw);
                suggested_due = target.format("%Y-%m-%d").to_string();
                holiday_verified = cal.covers_year(target.year());
                date_certainty = "内部规划".into();
                review_status = if holiday_verified {
                    "✅ 已核对".into()
                } else {
                    "⚠️ 期限待核".into()
                };
            }
            "anchor_exact" => {
                suggested_due = anchor_date.clone();
                suggested_time = hearing_time.clone().unwrap_or_default();
                date_certainty = if detected_date_source.contains("默认") {
                    "期限待核".into()
                } else {
                    "正式日期".into()
                };
                review_status = if date_certainty == "正式日期" {
                    "✅ 已核对".into()
                } else {
                    "⚠️ 期限待核".into()
                };
            }
            _ => {
                suggested_due = String::new();
                date_certainty = "待确认".into();
                review_status = "⚠️ 期限待核".into();
            }
        }

        let dup = find_duplicate_node(&existing_nodes, step, &title, &suggested_due);
        let already_exists = dup.is_some();
        let selected_by_default = if already_exists {
            false
        } else {
            step.selected_by_default
        };

        items.push(RecommendedNodeItem {
            step_key: step.step_key.clone(),
            title,
            node_kind: step.node_kind.clone(),
            priority: if step.priority.is_empty() {
                "中".into()
            } else {
                step.priority.clone()
            },
            suggested_due_date: suggested_due,
            suggested_time_hint: suggested_time,
            date_certainty,
            review_status,
            default_status: if step.default_status.is_empty() {
                "待推进".into()
            } else {
                step.default_status.clone()
            },
            owner_hint: step.owner_hint.clone(),
            source_basis: basis,
            notes: step.notes_template.clone(),
            statutory_rule_id: resolved_rule,
            postal_grace_applied: postal_applied,
            foreign_extension_applied: foreign_applied,
            holiday_verified,
            warning: warning_opt,
            internal_draft_start,
            internal_review_date,
            send_client_date,
            already_exists,
            existing_node_code: dup.map(|n| n.node_code.clone()),
            existing_node_title: dup.map(|n| n.title.clone()),
            existing_due_date: dup.map(|n| n.due_date.clone()),
            selected_by_default,
        });
    }

    if unverified_2027_seen {
        coordination_warnings.push(
            "【2027+ 节假日待核对】部分推荐期限跨入尚未导入国务院节假日的年份，节点已自动标记为 [待核对] / ⚠️ 期限待核。".into(),
        );
    }

    let snippet: String = if !extracted_text.trim().is_empty() {
        extracted_text.chars().take(650).collect()
    } else {
        raw_text_val.chars().take(650).collect()
    };

    Ok(RecommendationBundle {
        matched_matter_code: primary_matter_code,
        matched_matter_title: matched_matter.as_ref().map(|m| m.title.clone()),
        matched_matter_case_type: matched_matter.as_ref().map(|m| m.case_type.clone()),
        sibling_matters,
        detected_doc_kind: if stage_folder.is_empty() {
            selected_playbook.name.clone()
        } else {
            format!("{}｜{}", stage_folder, selected_playbook.name)
        },
        detected_party_role: party_role,
        detected_doc_date: if auto_source == "今日默认(待核)" {
            None
        } else {
            Some(auto_anchor)
        },
        detected_date_source,
        detected_hearing_time: hearing_time,
        anchor_date,
        service_mode,
        party_scope,
        allow_foreign_extension: selected_playbook.allow_foreign_extension,
        allow_postal_grace: selected_playbook.allow_postal_grace,
        requires_service_gate: selected_playbook.requires_service_gate,
        selected_playbook,
        alternative_playbooks,
        coordination_warnings,
        extracted_text_snippet: snippet,
        items,
        ai_used: false,
        ai_summary: None,
    })
}

pub fn analyze_and_recommend(
    config: &AppConfig,
    pepin: &Connection,
    wb: Option<&Connection>,
    req: &RecommendationRequest,
) -> Result<RecommendationBundle> {
    let playbooks = load_playbooks(config)?;
    analyze_with_connections(pepin, wb, &playbooks, req, None)
}

pub async fn ai_enrich_recommendation(
    config: &AppConfig,
    req: &RecommendationRequest,
) -> Result<RecommendationBundle> {
    let playbooks = load_playbooks(config)?;

    let mut dossier_path = req.file_path.clone().unwrap_or_default();
    let mut doc_name = req.raw_title.clone().unwrap_or_default();
    if let Some(eid) = req.dossier_entry_id {
        if let Ok(wb_conn) = open_workbench_conn(&config.workbench_db_path) {
            if let Ok(list) = list_dossier_entries(&wb_conn, None, None, None, None, None, None) {
                if let Some(de) = list.into_iter().find(|e| e.id == eid) {
                    if dossier_path.is_empty() {
                        dossier_path = de.full_path;
                    }
                    if doc_name.is_empty() {
                        doc_name = de.original_name;
                    }
                }
            }
        }
    }

    let extracted = if !dossier_path.is_empty() {
        let p_clone = dossier_path.clone();
        tokio::task::spawn_blocking(move || extract_doc_head_text(Path::new(&p_clone)))
            .await
            .unwrap_or_default()
    } else {
        String::new()
    };

    let sample_text = format!(
        "文件名: {}\n正文/邮件内容:\n{}\n{}",
        doc_name,
        req.raw_text.as_deref().unwrap_or(""),
        extracted
    );

    if !config.is_ai_ready() || sample_text.trim().is_empty() {
        let pepin = open_conn(&config.db_path)?;
        let wb = open_workbench_conn(&config.workbench_db_path).ok();
        let mut bundle = analyze_with_connections(&pepin, wb.as_ref(), &playbooks, req, Some(extracted))?;
        bundle.ai_summary = Some("未配置 AI 模型或无可读正文，已使用本地规则与结构化提取完成推演。".into());
        return Ok(bundle);
    }

    let pb_list_desc: String = playbooks
        .iter()
        .map(|p| format!("- {}: {}", p.id, p.name))
        .collect::<Vec<_>>()
        .join("\n");

    let prompt = format!(
        "请阅读以下法律文书/邮件内容，**仅提取客观事实要素**（绝对不要自己推算最终截止日期，日期将由后端法定顺延引擎计算）。
请严格输出一个合法 JSON 对象，字段如下：
{{
  \"playbookId\": \"从下面剧本列表选择最匹配的 id，不确定可为空字符串\",
  \"anchorDate\": \"YYYY-MM-DD（优先开庭日、实际送达日、发文日或协议签署日；未写明则为空）\",
  \"serviceMode\": \"electronic | postal_15d | unconfirmed（仅文书明确写了电子送达/电子系统/邮寄挂号信才填对应项，否则必须填 unconfirmed）\",
  \"partyScope\": \"domestic | foreign_no_domicile（涉及外国/境外无住所当事人请填 foreign_no_domicile）\",
  \"hearingTime\": \"HH:MM（如有具体开庭/口审时刻，否则空字符串）\",
  \"customAmount\": null 或 整数（如文书指定答复月数或天数，如 2 或 15）,
  \"summary\": \"一句话中文归纳文书核心结论与后续重点动作\"
}}

可选剧本：
{pb_list_desc}

待分析文本：
{}",
        sample_text.chars().take(4800).collect::<String>()
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是中国知识产权诉讼与国知局程序流程助手，只返回纯 JSON，不要加 Markdown 代码块。"},
                {"role": "user", "content": prompt}
            ]),
            0.1,
            500,
        ))
        .send()
        .await?;

    let mut next_req = req.clone();
    let mut ai_summary: Option<String> = None;

    if resp.status().is_success() {
        if let Ok(val) = crate::config::parse_json_response(resp).await {
            let content = val["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("")
                .trim();
            let json_slice = content
                .find('{')
                .and_then(|s| content.rfind('}').map(|e| &content[s..=e]))
                .unwrap_or(content);
            if let Ok(parsed) = serde_json::from_str::<Value>(json_slice) {
                if let Some(pid) = parsed["playbookId"].as_str().filter(|s| !s.is_empty()) {
                    if playbooks.iter().any(|p| p.id == pid) {
                        next_req.playbook_id = Some(pid.to_string());
                    }
                }
                if let Some(ad) = parsed["anchorDate"].as_str().filter(|s| !s.is_empty()) {
                    if NaiveDate::parse_from_str(ad.trim(), "%Y-%m-%d").is_ok() {
                        next_req.anchor_date = Some(ad.trim().to_string());
                    }
                }
                if let Some(sm) = parsed["serviceMode"]
                    .as_str()
                    .filter(|s| matches!(*s, "electronic" | "postal_15d" | "unconfirmed"))
                {
                    if req.service_mode.is_none() {
                        next_req.service_mode = Some(sm.to_string());
                    }
                }
                if let Some(ps) = parsed["partyScope"]
                    .as_str()
                    .filter(|s| matches!(*s, "domestic" | "foreign_no_domicile"))
                {
                    if req.party_scope.is_none() {
                        next_req.party_scope = Some(ps.to_string());
                    }
                }
                if let Some(ca) = parsed["customAmount"].as_u64() {
                    if req.custom_amount.is_none() && ca > 0 && ca <= 365 {
                        next_req.custom_amount = Some(ca as u32);
                    }
                }
                ai_summary = parsed["summary"].as_str().map(|s| s.trim().to_string());
            }
        }
    }

    let pepin = open_conn(&config.db_path)?;
    let wb = open_workbench_conn(&config.workbench_db_path).ok();
    let mut bundle = analyze_with_connections(&pepin, wb.as_ref(), &playbooks, &next_req, Some(extracted))?;
    bundle.ai_used = true;
    bundle.ai_summary = ai_summary;
    Ok(bundle)
}

pub fn adopt_recommendations(
    pepin: &Connection,
    wb: Option<&Connection>,
    input: AdoptRecommendationInput,
) -> Result<AdoptRecommendationResult> {
    if input.matter_code.trim().is_empty() {
        anyhow::bail!("请先选择或匹配一个主案件再采纳排期节点");
    }
    if input.items.is_empty() {
        anyhow::bail!("请至少保留一条待采纳节点");
    }

    let today = today_date();
    let mut target_matters = vec![input.matter_code.trim().to_string()];
    for sib in &input.sibling_matter_codes {
        let s = sib.trim().to_string();
        if !s.is_empty() && !target_matters.contains(&s) {
            target_matters.push(s);
        }
    }

    let mut created_nodes: Vec<NodeItem> = Vec::new();
    for item in &input.items {
        let title_for_primary = item.title.trim().to_string();
        let mut template = CreateNodeInput {
            matter_code: input.matter_code.trim().to_string(),
            title: title_for_primary.clone(),
            node_kind: Some(item.node_kind.clone()),
            date_certainty: Some(item.date_certainty.clone()),
            due_date: if item.due_date.trim().is_empty() {
                None
            } else {
                Some(item.due_date.trim().to_string())
            },
            due_time: item.due_time.clone().filter(|s| !s.trim().is_empty()),
            status: Some(item.status.clone()),
            assignee: item.owner.clone().filter(|s| !s.trim().is_empty()),
            progress_note: item.notes.clone().filter(|s| !s.trim().is_empty()),
            source_ref: Some(item.source_basis.clone()),
            review_status: Some(item.review_status.clone()),
            internal_draft_start: item.internal_draft_start.clone().filter(|s| !s.trim().is_empty()),
            internal_review_date: item.internal_review_date.clone().filter(|s| !s.trim().is_empty()),
            send_client_date: item.send_client_date.clone().filter(|s| !s.trim().is_empty()),
            ..Default::default()
        };
        if let Some(ref p) = item.priority {
            if p == "极高" {
                template.window_label = Some("核心绝限".into());
            }
        }

        if target_matters.len() == 1 {
            let batch = CreateNodeBatchInput {
                matter_codes: target_matters.clone(),
                template,
            };
            created_nodes.extend(create_nodes_batch(pepin, today, batch)?);
        } else {
            // Re-title each sibling cleanly when propagating across parallel cases
            let batch_primary = CreateNodeBatchInput {
                matter_codes: vec![target_matters[0].clone()],
                template: template.clone(),
            };
            created_nodes.extend(create_nodes_batch(pepin, today, batch_primary)?);
            for sib_mc in target_matters.iter().skip(1) {
                let mut sib_t = template.clone();
                sib_t.matter_code = sib_mc.clone();
                sib_t.title = title_for_primary.replace(input.matter_code.trim(), sib_mc);
                let batch_sib = CreateNodeBatchInput {
                    matter_codes: vec![sib_mc.clone()],
                    template: sib_t,
                };
                created_nodes.extend(create_nodes_batch(pepin, today, batch_sib)?);
            }
        }
    }

    let mut event_logged = false;
    if input.log_process_event {
        let doc_label = input
            .document_title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("智能流程推演");
        let codes: Vec<&str> = created_nodes.iter().map(|n| n.node_code.as_str()).collect();
        let detail = format!(
            "剧本：{}；依据：{}；已生成 {} 个排期节点（{}）",
            input.selected_playbook_name,
            doc_label,
            created_nodes.len(),
            codes.join(", ")
        );
        if create_event(
            pepin,
            today,
            CreateEventInput {
                matter_code: input.matter_code.trim().to_string(),
                node_id: created_nodes.first().map(|n| n.id),
                event_date: None,
                category: Some("流程推演入库".into()),
                title: format!("按「{}」采纳 {} 个节点", input.selected_playbook_name, created_nodes.len()),
                detail: Some(detail),
                source_channel: Some("Casy 流程引擎".into()),
                importance: Some("重要".into()),
                ..Default::default()
            },
        )
        .is_ok()
        {
            event_logged = true;
        }
    }

    if let Some(ref next_stage) = input.update_matter_stage {
        if !next_stage.trim().is_empty() {
            let _ = update_matter(
                pepin,
                today,
                input.matter_code.trim(),
                UpdateMatterInput {
                    stage_summary: Some(next_stage.trim().to_string()),
                    ..Default::default()
                },
            );
        }
    }

    let mut assigned_dossier_matter = None;
    if let (Some(eid), Some(wb_conn)) = (input.dossier_entry_id, wb) {
        let cur_mc: Option<String> = wb_conn
            .query_row(
                "SELECT matter_code FROM dossier_entries WHERE id = ?1",
                params![eid],
                |r| r.get(0),
            )
            .ok();
        if cur_mc.as_deref().map(|s| s.trim().is_empty()).unwrap_or(false) {
            let _ = wb_conn.execute(
                "UPDATE dossier_entries SET matter_code = ?1 WHERE id = ?2",
                params![input.matter_code.trim(), eid],
            );
            assigned_dossier_matter = Some(input.matter_code.trim().to_string());
        }
    }

    Ok(AdoptRecommendationResult {
        created_nodes,
        event_logged,
        assigned_dossier_matter,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use tempfile::TempDir;

    fn sample_playbooks() -> Vec<LegalPlaybook> {
        serde_json::from_str(EMBEDDED_LEGAL_PLAYBOOKS).expect("valid embedded playbooks JSON")
    }

    fn seed_matter(
        conn: &Connection,
        code: &str,
        case_type: &str,
        docket: &str,
        patent: &str,
        title: &str,
        parties: &str,
    ) {
        conn.execute(
            "INSERT INTO matters (
                matter_code, client_group, case_type, title, docket_no, patent_no,
                forum, parties, health_status, stage_summary, archived, created_at, updated_at
             ) VALUES (?1, '测试组', ?2, ?3, ?4, ?5, '北京', ?6, '推进中', '', 0, '2026-12-01', '2026-12-01')",
            params![code, case_type, title, docket, patent, parties],
        )
        .unwrap();
    }

    #[test]
    fn test_playbooks_json_loads_all_builtin_rules() {
        let pbs = sample_playbooks();
        assert!(pbs.len() >= 12, "expected >=12 playbooks, got {}", pbs.len());
        let valid_rules: HashSet<String> = crate::deadlines::list_statutory_rules()
            .into_iter()
            .map(|r| r.id)
            .collect();
        for pb in &pbs {
            assert!(!pb.id.is_empty());
            assert!(!pb.steps.is_empty(), "playbook {} must have steps", pb.id);
            for step in &pb.steps {
                if let Some(ref rid) = step.statutory_rule_id {
                    assert!(
                        valid_rules.contains(rid),
                        "playbook {} references unknown rule {}",
                        pb.id,
                        rid
                    );
                }
                if let Some(ref frid) = step.foreign_rule_id {
                    assert!(valid_rules.contains(frid));
                }
                if let Some(ref prid) = step.postal_rule_id {
                    assert!(valid_rules.contains(prid));
                }
            }
        }
    }

    #[test]
    fn test_service_date_gate_enforced_and_electronic_vs_postal_oa1() {
        let (_tmp, pepin) = setup_test_db();
        let pbs = sample_playbooks();
        seed_matter(
            &pepin,
            "C-OA9",
            "专利审查",
            "CN119000001A",
            "202380011111.1",
            "107号专利新审查推进",
            "ALPHA",
        );

        // 1. Unconfirmed delivery mode -> Service-Date Gate MUST mark 期限待核 / ⚠️ 期限待核
        let unconfirmed = analyze_with_connections(
            &pepin,
            None,
            &pbs,
            &RecommendationRequest {
                mode: "raw_text".into(),
                matter_code: Some("C-OA9".into()),
                raw_title: Some("第一次审查意见通知书(2026-03-02).pdf".into()),
                anchor_date: Some("2026-03-02".into()),
                service_mode: Some("unconfirmed".into()),
                extract_text: Some(false),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(unconfirmed.selected_playbook.id, "pb_patent_oa1_electronic");
        let oa1_unconf = unconfirmed
            .items
            .iter()
            .find(|i| i.step_key == "oa1_official_deadline")
            .unwrap();
        assert_eq!(oa1_unconf.date_certainty, "期限待核");
        assert_eq!(oa1_unconf.review_status, "⚠️ 期限待核");

        // 2. Confirmed electronic service -> NO 15-day postal grace -> 2026-07-02, 正式日期
        let electronic = analyze_with_connections(
            &pepin,
            None,
            &pbs,
            &RecommendationRequest {
                mode: "raw_text".into(),
                matter_code: Some("C-OA9".into()),
                raw_title: Some("第一次审查意见通知书".into()),
                anchor_date: Some("2026-03-02".into()),
                service_mode: Some("electronic".into()),
                extract_text: Some(false),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let oa1_elec = electronic
            .items
            .iter()
            .find(|i| i.step_key == "oa1_official_deadline")
            .unwrap();
        assert_eq!(oa1_elec.suggested_due_date, "2026-07-02");
        assert_eq!(oa1_elec.postal_grace_applied, 0);
        assert_eq!(oa1_elec.date_certainty, "正式日期");

        // 3. Confirmed postal service -> +15d postal grace + 4m -> 2026-07-17
        let postal = analyze_with_connections(
            &pepin,
            None,
            &pbs,
            &RecommendationRequest {
                mode: "raw_text".into(),
                matter_code: Some("C-OA9".into()),
                raw_title: Some("第一次审查意见通知书".into()),
                anchor_date: Some("2026-03-02".into()),
                service_mode: Some("postal_15d".into()),
                extract_text: Some(false),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let oa1_post = postal
            .items
            .iter()
            .find(|i| i.step_key == "oa1_official_deadline")
            .unwrap();
        assert_eq!(oa1_post.suggested_due_date, "2026-07-17");
        assert_eq!(oa1_post.postal_grace_applied, 15);
    }

    #[test]
    fn test_foreign_party_30d_vs_domestic_15d_appeal() {
        let (_tmp, pepin) = setup_test_db();
        let pbs = sample_playbooks();
        seed_matter(
            &pepin,
            "F-101",
            "民事诉讼",
            "(2026)示例民初101号",
            "ZL202010000101.2",
            "涉外民事诉讼一审判决",
            "ALPHA Corp. (韩国)",
        );

        let foreign = analyze_with_connections(
            &pepin,
            None,
            &pbs,
            &RecommendationRequest {
                mode: "raw_text".into(),
                matter_code: Some("F-101".into()),
                raw_title: Some("民事判决书.pdf".into()),
                anchor_date: Some("2026-06-01".into()),
                service_mode: Some("electronic".into()),
                party_scope: Some("foreign_no_domicile".into()),
                extract_text: Some(false),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let f_step = foreign
            .items
            .iter()
            .find(|i| i.step_key == "appeal_statutory_deadline")
            .unwrap();
        assert!(f_step.foreign_extension_applied);
        assert_eq!(f_step.suggested_due_date, "2026-07-01");

        let domestic = analyze_with_connections(
            &pepin,
            None,
            &pbs,
            &RecommendationRequest {
                mode: "raw_text".into(),
                matter_code: Some("F-101".into()),
                raw_title: Some("民事判决书.pdf".into()),
                anchor_date: Some("2026-06-01".into()),
                service_mode: Some("electronic".into()),
                party_scope: Some("domestic".into()),
                extract_text: Some(false),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let d_step = domestic
            .items
            .iter()
            .find(|i| i.step_key == "appeal_statutory_deadline")
            .unwrap();
        assert!(!d_step.foreign_extension_applied);
        assert_eq!(d_step.suggested_due_date, "2026-06-16");
    }

    #[test]
    fn test_dedup_existing_node_and_sibling_patent_detection() {
        let (_tmp, pepin) = setup_test_db();
        let pbs = sample_playbooks();
        seed_matter(
            &pepin,
            "W-900105",
            "专利无效",
            "4W900105",
            "ZL202210000105.X",
            "105号专利无效一",
            "ALPHA",
        );
        seed_matter(
            &pepin,
            "W-900106",
            "专利无效",
            "4W900106",
            "ZL202210000105.X",
            "105号专利无效二",
            "ALPHA",
        );
        crate::db::create_node(
            &pepin,
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            CreateNodeInput {
                matter_code: "W-900105".into(),
                title: "提交无效转送文件答复意见（绝限）".into(),
                due_date: Some("2026-12-17".into()),
                status: Some("待推进".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let res = analyze_with_connections(
            &pepin,
            None,
            &pbs,
            &RecommendationRequest {
                mode: "raw_text".into(),
                matter_code: Some("W-900105".into()),
                raw_title: Some("4W900105-转送文件通知书.pdf".into()),
                anchor_date: Some("2026-11-17".into()),
                service_mode: Some("electronic".into()),
                extract_text: Some(false),
                ..Default::default()
            },
            None,
        )
        .unwrap();

        assert!(
            res.sibling_matters.iter().any(|s| s.matter_code == "W-900106"),
            "should detect shared patent sibling W-900106"
        );
        let dedup_item = res
            .items
            .iter()
            .find(|i| i.step_key == "invalid_defense_deadline")
            .unwrap();
        assert!(dedup_item.already_exists);
        assert_eq!(dedup_item.existing_node_code.as_deref(), Some("W-900105-01"));
        assert!(!dedup_item.selected_by_default);
    }

    #[test]
    fn test_adopt_recommendations_writes_nodes_and_event() {
        let (_tmp, pepin) = setup_test_db();
        let wdir = TempDir::new().unwrap();
        let wb = crate::workbench_db::open_workbench_conn(&wdir.path().join("wb.db")).unwrap();
        seed_matter(
            &pepin,
            "X-777",
            "民事诉讼",
            "(2026)示例民初777号",
            "ZL202010000777.8",
            "新测试案件 777",
            "当事人",
        );

        let adopted = adopt_recommendations(
            &pepin,
            Some(&wb),
            AdoptRecommendationInput {
                matter_code: "X-777".into(),
                sibling_matter_codes: vec![],
                dossier_entry_id: None,
                document_title: Some("777案应诉通知书.pdf".into()),
                selected_playbook_name: "民事一审起诉状送达".into(),
                items: vec![AdoptNodeItemInput {
                    title: "X-777 法定答辩期届满".into(),
                    node_kind: "法定期限".into(),
                    priority: Some("极高".into()),
                    due_date: "2026-12-20".into(),
                    due_time: None,
                    date_certainty: "正式日期".into(),
                    review_status: "✅ 已核对".into(),
                    status: "待推进".into(),
                    owner: Some("主办律师".into()),
                    source_basis: "民事诉讼法第128条".into(),
                    notes: Some("按送达回证确认".into()),
                    internal_draft_start: Some("2026-12-06".into()),
                    internal_review_date: Some("2026-12-13".into()),
                    send_client_date: Some("2026-12-16".into()),
                }],
                log_process_event: true,
                update_matter_stage: Some("已收案进入一审答辩期".into()),
            },
        )
        .unwrap();

        assert_eq!(adopted.created_nodes.len(), 1);
        assert_eq!(adopted.created_nodes[0].node_code, "X-777-01");
        assert!(adopted.event_logged);

        let detail = crate::db::get_matter_detail(&pepin, today_date(), "X-777").unwrap();
        assert_eq!(detail.matter.stage_summary, "已收案进入一审答辩期");
        assert!(!detail.events.is_empty());
    }
}
