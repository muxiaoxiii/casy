use crate::config::AppConfig;
use crate::db::{
    create_event, create_node, create_nodes_batch, now_iso, open_conn, today_date, update_matter,
};
use crate::dossier::{
    self, list_dossier_entries, parse_legal_filename_with_matcher, register_external_files,
    MatterMatcher, CANONICAL_STAGE_FOLDERS,
};
use crate::models::{
    CreateEventInput, CreateNodeBatchInput, CreateNodeInput, Matter, UpdateMatterInput,
};
use crate::recommender::{
    analyze_with_connections, extract_doc_head_text, load_playbooks, RecommendationRequest,
};
use crate::workbench_db::{create_quick_todo, open_workbench_conn, toggle_daily_pin};
use anyhow::Result;
use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use reqwest::Client;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketRuleConfig {
    pub archive_root: String,
    pub folder_template: String,
    pub file_name_template: String,
    pub default_action: String, // "copy" | "move" | "index_only"
}

impl PocketRuleConfig {
    pub fn default_for_machine() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
        let preferred_root = home.join("Documents").join("Casy").join("cases");
        Self {
            archive_root: preferred_root.to_string_lossy().to_string(),
            folder_template: "{clientGroup}/{matterCode}_{shortTitle}/{stageFolder}".into(),
            file_name_template: "{matterCode}_{partyOrRole}_{evidenceOrRef}_{docTitle}_{docDate}"
                .into(),
            default_action: "copy".into(),
        }
    }

    pub fn default_for_config(config: &AppConfig) -> Self {
        if config.sandbox_mode {
            let sandbox_cases = config.casy_data_dir.join("cases");
            Self {
                archive_root: sandbox_cases.to_string_lossy().to_string(),
                ..Self::default_for_machine()
            }
        } else {
            Self::default_for_machine()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetrievalHit {
    pub source: String,
    pub matched_clue: String,
    pub snippet: String,
    pub weight: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketCandidateMatter {
    pub matter_code: String,
    pub matter_title: String,
    pub client_group: String,
    pub stage_summary: String,
    pub score: i32,
    pub confidence: String,
    pub hits: Vec<RetrievalHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletableNodeHint {
    pub matter_code: String,
    pub node_code: String,
    pub title: String,
    pub due_date: String,
    pub node_kind: String,
    pub match_reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeadlineCalcInline {
    pub rule_id: String,
    pub rule_label: String,
    pub base_date: String,
    pub raw_due_date: String,
    pub final_due_date: String,
    pub basis: String,
    pub extended_reasons: Vec<String>,
    pub warning: Option<String>,
    pub suggested_title: String,
    pub default_node_kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickQueryAnswer {
    pub query: String,
    pub answer: String,
    pub related_matters: Vec<PocketCandidateMatter>,
    pub ai_used: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketItemPlan {
    pub original_path: String,
    pub original_name: String,
    pub ext: String,
    pub size_bytes: i64,
    pub sha256: String,
    pub matter_code: String,
    pub matter_title: String,
    pub client_group: String,
    pub stage_folder: String,
    pub party_role: String,
    pub evidence_no: String,
    pub canonical_title: String,
    pub doc_date: String,
    pub evidence_quote: String,
    pub case_clues: Vec<String>,
    pub ai_used: bool,
    pub action_mode: String,
    pub proposed_folder: String,
    pub proposed_file_name: String,
    pub proposed_full_path: String,
    pub already_archived: bool,
    pub extracted_text_snippet: String,
    pub matched_playbook_id: Option<String>,
    pub matched_playbook_name: Option<String>,
    pub recommended_nodes_count: usize,
    pub warnings: Vec<String>,
    pub confidence: String,
    pub resolution_reasoning: String,
    pub retrieval_hits: Vec<RetrievalHit>,
    pub candidate_matters: Vec<PocketCandidateMatter>,
    #[serde(default)]
    pub completable_nodes: Vec<CompletableNodeHint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UniversalInputPreview {
    pub intent: String, // "court_sms" | "todo" | "schedule_node" | "process_event" | "new_case" | "deadline_calc" | "ask_ai"
    pub clean_title: String,
    pub detail: String,
    pub matter_code: String,
    pub matter_title: String,
    pub confidence: String,
    pub due_date: String,
    pub due_time: String,
    pub node_kind: String,
    pub event_category: String,
    pub pin_today: bool,
    pub sync_stage_summary: bool,
    pub retrieval_hits: Vec<RetrievalHit>,
    pub candidate_matters: Vec<PocketCandidateMatter>,
    pub summary_badge: String,
    #[serde(default)]
    pub deadline_preview: Option<DeadlineCalcInline>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UniversalSubmitInput {
    pub intent: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub matter_code: String,
    #[serde(default)]
    pub sibling_matter_codes: Vec<String>,
    #[serde(default)]
    pub due_date: String,
    #[serde(default)]
    pub due_time: String,
    #[serde(default)]
    pub node_kind: String,
    #[serde(default)]
    pub event_category: String,
    #[serde(default)]
    pub pin_today: bool,
    #[serde(default)]
    pub sync_stage_summary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UniversalSubmitResult {
    pub kind: String,
    pub created_todo_id: Option<i64>,
    pub created_node_codes: Vec<String>,
    pub created_event_id: Option<i64>,
    pub matter_code: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketAnalyzeResult {
    pub rules: PocketRuleConfig,
    pub items: Vec<PocketItemPlan>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketCommitItem {
    pub original_path: String,
    pub action_mode: String, // "copy" | "move" | "index_only"
    pub matter_code: String,
    pub stage_folder: String,
    pub party_role: String,
    pub evidence_no: String,
    pub canonical_title: String,
    pub doc_date: String,
    pub evidence_quote: String,
    #[serde(default)]
    pub record_event: Option<bool>,
    #[serde(default)]
    pub event_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketCommitResult {
    pub batch_id: String,
    pub committed_count: usize,
    pub moved_count: usize,
    pub copied_count: usize,
    pub indexed_count: usize,
    pub final_paths: Vec<String>,
    pub primary_final_path: Option<String>,
    pub primary_matter_code: Option<String>,
    pub errors: Vec<String>,
    #[serde(default)]
    pub completable_nodes: Vec<CompletableNodeHint>,
    #[serde(default)]
    pub created_event_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EventAiDraftInput {
    pub matter_code: String,
    pub raw_text: String,
    #[serde(default)]
    pub event_date: Option<String>,
    #[serde(default)]
    pub file_paths: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventAiDraftPreview {
    pub matter_code: String,
    pub matter_title: String,
    pub event_date: String,
    pub category: String,
    pub importance: String,
    pub title: String,
    pub detail: String,
    pub local_file_path: String,
    pub ai_used: bool,
    pub suggested_todo_title: Option<String>,
    pub suggested_node_title: Option<String>,
    pub suggested_due_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StageSummaryAiInput {
    pub matter_code: String,
    #[serde(default)]
    pub short_note: Option<String>,
    #[serde(default)]
    pub current_stage: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageSummaryAiPreview {
    pub current_stage: String,
    pub stage_summary: String,
    pub suggested_next_step: Option<String>,
    pub referenced_count: usize,
    pub ai_used: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct JournalDraftAiInput {
    pub kind: String,
    pub date: String,
    #[serde(default)]
    pub completed_titles: Vec<String>,
    #[serde(default)]
    pub event_titles: Vec<String>,
    #[serde(default)]
    pub pending_titles: Vec<String>,
    #[serde(default)]
    pub short_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalDraftAiPreview {
    pub title: String,
    pub draft_markdown: String,
    pub highlights: Vec<String>,
    pub next_focus: Vec<String>,
    pub ai_used: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketUndoResult {
    pub batch_id: String,
    pub restored_count: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketOperationRecord {
    pub id: i64,
    pub batch_id: String,
    pub action_mode: String,
    pub original_path: String,
    pub final_path: String,
    pub matter_code: String,
    pub stage_folder: String,
    pub evidence_quote: String,
    pub undone: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSlotExtraction {
    #[serde(default)]
    case_clues: Vec<String>,
    #[serde(default)]
    stage_folder: String,
    #[serde(default)]
    canonical_title: String,
    #[serde(default)]
    party_role: String,
    #[serde(default)]
    evidence_no: String,
    #[serde(default)]
    doc_date: String,
    #[serde(default)]
    evidence_quote: String,
}

fn rules_path_for_config(config: &AppConfig) -> PathBuf {
    if let Ok(custom) = std::env::var("CASY_POCKET_RULES_PATH") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    config.casy_data_dir.join("pocket_rules.json")
}

pub fn load_pocket_rules(config: &AppConfig) -> PocketRuleConfig {
    let p = rules_path_for_config(config);
    if let Ok(raw) = fs::read_to_string(&p) {
        if let Ok(parsed) = serde_json::from_str::<PocketRuleConfig>(&raw) {
            if !parsed.archive_root.trim().is_empty() {
                return parsed;
            }
        }
    }
    let def = PocketRuleConfig::default_for_config(config);
    if let Some(par) = p.parent() {
        let _ = fs::create_dir_all(par);
    }
    if let Ok(txt) = serde_json::to_string_pretty(&def) {
        let _ = fs::write(&p, txt);
    }
    def
}

pub fn save_pocket_rules(
    config: &AppConfig,
    mut next: PocketRuleConfig,
) -> Result<PocketRuleConfig> {
    if next.archive_root.trim().is_empty() {
        anyhow::bail!("总归档根目录不能为空");
    }
    if !matches!(next.default_action.as_str(), "copy" | "move" | "index_only") {
        next.default_action = "copy".into();
    }
    if next.folder_template.trim().is_empty() {
        next.folder_template = PocketRuleConfig::default_for_machine().folder_template;
    }
    if next.file_name_template.trim().is_empty() {
        next.file_name_template = PocketRuleConfig::default_for_machine().file_name_template;
    }
    let p = rules_path_for_config(config);
    if let Some(par) = p.parent() {
        fs::create_dir_all(par)?;
    }
    fs::write(&p, serde_json::to_string_pretty(&next)?)?;
    Ok(next)
}

pub fn file_sha256_bounded(path: &Path, size_bytes: i64) -> String {
    if size_bytes < 0 || size_bytes > 64 * 1024 * 1024 {
        return String::new();
    }
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let Ok(n) = f.read(&mut buf) else {
            return String::new();
        };
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn clamp_canonical_stage(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(exact) = CANONICAL_STAGE_FOLDERS.iter().find(|s| **s == trimmed) {
        return (*exact).to_string();
    }
    for f in CANONICAL_STAGE_FOLDERS {
        let code = &f[..2];
        if trimmed.starts_with(code) || trimmed.contains(&f[3..]) {
            return f.to_string();
        }
    }
    "03 证据材料".to_string()
}

fn infer_stage_from_text(hay: &str, filename_stage: &str) -> String {
    if hay.contains("检测报告")
        || hay.contains("检验报告")
        || hay.contains("鉴定意见")
        || hay.contains("晶界")
        || hay.contains("金相")
    {
        return "04 检测与技术分析".into();
    }
    if hay.contains("开庭传票")
        || hay.contains("判决书")
        || hay.contains("裁定书")
        || hay.contains("审查决定书")
        || hay.contains("审查意见通知书")
        || hay.contains("转送文件通知书")
        || hay.contains("受理通知书")
        || hay.contains("应诉通知书")
        || hay.contains("行政裁决")
    {
        return "01 官方文书".into();
    }
    if hay.contains("起诉状")
        || hay.contains("答辩状")
        || hay.contains("代理词")
        || hay.contains("意见陈述书")
        || hay.contains("无效宣告请求书")
        || hay.contains("复审请求书")
    {
        return "02 代理文书".into();
    }
    if hay.contains("委托代理合同")
        || hay.contains("法律服务协议")
        || hay.contains("检测协议")
        || hay.contains("报价")
        || hay.contains("授权委托书")
        || hay.contains("垫付协议")
    {
        return "05 合同与委托手续".into();
    }
    if hay.contains("发件人") || hay.contains("收件人") || hay.contains("致：") {
        return "06 往来函件与底稿".into();
    }
    if filename_stage != "08 其他归档" && !filename_stage.is_empty() {
        return clamp_canonical_stage(filename_stage);
    }
    "03 证据材料".into()
}

fn parse_valid_ymd(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").is_ok() {
        return Some(trimmed.to_string());
    }
    let normalized = trimmed
        .replace('年', "-")
        .replace('月', "-")
        .replace('日', "")
        .replace('/', "-");
    let parts: Vec<&str> = normalized.split('-').map(str::trim).collect();
    if parts.len() != 3 {
        return None;
    }
    let y: i32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let d: u32 = parts[2].parse().ok()?;
    NaiveDate::from_ymd_opt(y, m, d).map(|nd| nd.format("%Y-%m-%d").to_string())
}

fn extract_body_doc_date(text: &str) -> String {
    if let Ok(re_cn) =
        Regex::new(r"(20\d{2})\s*年\s*(0?[1-9]|1[0-2])\s*月\s*(0?[1-9]|[12]\d|3[01])\s*日")
    {
        if let Some(m) = re_cn.find(text) {
            if let Some(d) = parse_valid_ymd(m.as_str()) {
                return d;
            }
        }
    }
    if let Ok(re_iso) = Regex::new(r"(20\d{2})-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])") {
        if let Some(m) = re_iso.find(text) {
            return m.as_str().to_string();
        }
    }
    String::new()
}

pub fn sanitize_path_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == ' ' || c == '.');
    if trimmed.is_empty() {
        "未命名".into()
    } else {
        trimmed.chars().take(60).collect()
    }
}

fn short_matter_title(matter: &Matter) -> String {
    let base = matter
        .title
        .split('｜')
        .next()
        .unwrap_or(&matter.title)
        .trim();
    sanitize_path_segment(base)
        .chars()
        .take(24)
        .collect()
}

pub fn render_destination_folder(
    rules: &PocketRuleConfig,
    matter: Option<&Matter>,
    stage_folder: &str,
) -> PathBuf {
    let root = PathBuf::from(rules.archive_root.trim());
    let safe_stage = clamp_canonical_stage(stage_folder);
    let Some(m) = matter else {
        return root.join("00_待归案收件箱").join(safe_stage);
    };
    let rel = rules
        .folder_template
        .replace("{clientGroup}", &sanitize_path_segment(&m.client_group))
        .replace("{matterCode}", &sanitize_path_segment(&m.matter_code))
        .replace("{shortTitle}", &short_matter_title(m))
        .replace("{stageFolder}", &safe_stage);

    let mut out = root;
    for seg in rel.split('/') {
        let s = sanitize_path_segment(seg);
        if !s.is_empty() && s != "." && s != ".." {
            out.push(s);
        }
    }
    out
}

fn strip_trailing_date_tokens(raw: &str) -> String {
    let re = Regex::new(r"(?:[_\-\.\s]+(?:20\d{2}[-./]?\d{2}[-./]?\d{2}))+$").expect("valid tail-date regex");
    let trimmed = raw.trim();
    re.replace(trimmed, "").trim_matches(|c| c == '_' || c == '-' || c == ' ').to_string()
}

fn digits_only_ymd(seg: &str) -> Option<String> {
    let digits: String = seg.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 8 && (digits.starts_with("19") || digits.starts_with("20")) {
        Some(digits)
    } else {
        None
    }
}

fn render_file_stem(
    rules: &PocketRuleConfig,
    matter_code: &str,
    party_role: &str,
    evidence_or_ref: &str,
    doc_title: &str,
    doc_date: &str,
) -> String {
    let clean_doc_date = doc_date.trim();
    let cleaned_title = if clean_doc_date.is_empty() {
        doc_title.trim().to_string()
    } else {
        let stripped = strip_trailing_date_tokens(doc_title);
        if stripped.is_empty() {
            doc_title.trim().to_string()
        } else {
            stripped
        }
    };
    let tokens = rules
        .file_name_template
        .replace("{matterCode}", matter_code.trim())
        .replace("{partyOrRole}", party_role.trim())
        .replace("{evidenceOrRef}", evidence_or_ref.trim())
        .replace("{docTitle}", &cleaned_title)
        .replace("{docDate}", clean_doc_date);

    let mut compact: Vec<String> = Vec::new();
    for seg in tokens.split('_').map(str::trim).filter(|s| !s.is_empty()) {
        let safe = sanitize_path_segment(seg);
        if safe.is_empty() {
            continue;
        }
        if let (Some(prev), Some(cur_d)) = (compact.last(), digits_only_ymd(&safe)) {
            if digits_only_ymd(prev).as_deref() == Some(cur_d.as_str()) {
                // Prefer ISO hyphenated YYYY-MM-DD when both YYYYMMDD and YYYY-MM-DD appear adjacently
                if safe.contains('-') && !prev.contains('-') {
                    compact.pop();
                } else {
                    continue;
                }
            }
        }
        compact.push(safe);
    }

    if compact.is_empty() {
        sanitize_path_segment(doc_title)
    } else {
        compact.join("_").chars().take(120).collect()
    }
}

pub fn resolve_noclobber_path(
    dest_dir: &Path,
    stem: &str,
    ext: &str,
    source_sha256: &str,
) -> (PathBuf, bool) {
    let dot_ext = if ext.trim().is_empty() {
        String::new()
    } else {
        format!(".{}", ext.trim().trim_start_matches('.').to_lowercase())
    };
    let candidate = dest_dir.join(format!("{stem}{dot_ext}"));
    if !candidate.exists() {
        return (candidate, false);
    }
    if !source_sha256.is_empty() {
        let md_len = fs::metadata(&candidate).map(|m| m.len() as i64).unwrap_or(-1);
        if file_sha256_bounded(&candidate, md_len) == source_sha256 {
            return (candidate, true);
        }
    }
    for idx in 2..=999 {
        let alt = dest_dir.join(format!("{stem}_{idx}{dot_ext}"));
        if !alt.exists() {
            return (alt, false);
        }
        if !source_sha256.is_empty() {
            let md_len = fs::metadata(&alt).map(|m| m.len() as i64).unwrap_or(-1);
            if file_sha256_bounded(&alt, md_len) == source_sha256 {
                return (alt, true);
            }
        }
    }
    (
        dest_dir.join(format!("{stem}_{}{dot_ext}", chrono::Utc::now().timestamp())),
        false,
    )
}

fn is_generic_clue_token(tok: &str) -> bool {
    let t = tok.trim();
    if t.chars().count() < 2 {
        return true;
    }
    const STOPWORDS: &[&str] = &[
        "中华人民共和国", "知识产权", "有限公司", "股份有限公司", "民事诉讼", "专利权人",
        "无效宣告", "请求人", "被请求人", "原告", "被告", "第三人", "当事人", "代理人",
        "通知书", "裁定书", "判决书", "决定书", "起诉状", "答辩状", "委托书", "协议书",
        "法律服务", "工作日", "年月日", "星期一", "星期二", "星期三", "星期四", "星期五",
        "今天", "明天", "后天", "大后天", "昨天", "上午", "下午", "晚上", "本周", "下周",
        "请问", "需要", "记得", "提醒", "一下", "刚才", "已经", "关于", "针对", "进行",
        "法院", "苏州", "上海", "北京", "案件", "材料", "文件", "资料", "报告", "合同",
        "证据", "问题", "进展", "沟通", "电话", "微信", "邮件", "扫描件", "文档", "表格",
        "工作", "安排", "确认", "提交", "收到", "核对", "整理", "补充", "修改", "出具",
        "法官", "审查员", "律师", "主任", "经理", "博士", "教授", "老师",
        "pdf", "docx", "doc", "xlsx", "xls", "pptx", "jpg", "jpeg", "png", "txt",
        "eml", "ofd", "zip", "rar", "http", "https", "www", "com", "gov", "cn",
        "scan", "img", "image", "wechat", "document", "desktop", "downloads", "documents",
    ];
    if STOPWORDS.iter().any(|s| s.eq_ignore_ascii_case(t)) {
        return true;
    }
    // Reject tokens that start or end with pure structural particles or digits-only short strings
    if t.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '_') && t.len() < 5 {
        return true;
    }
    const EDGE_PARTICLES: &[char] = &[
        '的', '了', '和', '与', '及', '并', '对', '把', '被', '给', '向', '从', '在', '到',
        '于', '为', '让', '请', '要', '需', '已', '将', '是', '有', '了', '吗', '呢', '吧',
    ];
    let chars: Vec<char> = t.chars().collect();
    if chars.len() <= 4
        && (EDGE_PARTICLES.contains(&chars[0]) || EDGE_PARTICLES.contains(&chars[chars.len() - 1]))
    {
        return true;
    }
    false
}

fn push_clue(clues: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str, max_clues: usize) {
    if clues.len() >= max_clues {
        return;
    }
    let clean = raw.trim();
    if clean.is_empty() || is_generic_clue_token(clean) {
        return;
    }
    let key = clean.to_lowercase();
    if seen.insert(key) {
        clues.push(clean.to_string());
    }
}

pub fn extract_search_clues(
    file_name: &str,
    parent_dir: &str,
    head_text: &str,
    user_note: &str,
    ai_clues: &[String],
) -> Vec<String> {
    const MAX_CLUES: usize = 96;
    let mut clues = Vec::new();
    let mut seen = HashSet::new();

    // 1. AI-supplied clues get highest priority
    for c in ai_clues {
        push_clue(&mut clues, &mut seen, c, MAX_CLUES);
    }

    let file_stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.to_string());
    let head_excerpt: String = head_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(10)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(2000)
        .collect();
    let priority_hay = format!("{user_note}\n{file_stem}\n{parent_dir}\n{head_excerpt}");

    // 2. Explicit legal IDs (docket / notary / patent / matter codes)
    if let Ok(re_docket) = Regex::new(r"[（(]20\d{2}[)）][^\s，。；、]{2,18}号") {
        for m in re_docket.find_iter(&priority_hay) {
            push_clue(&mut clues, &mut seen, m.as_str(), MAX_CLUES);
        }
    }
    if let Ok(re_pat) = Regex::new(r"(?i)(?:ZL|CN)?20\d{2}[0-9\.]{7,11}[0-9X]?") {
        for m in re_pat.find_iter(&priority_hay) {
            push_clue(&mut clues, &mut seen, m.as_str(), MAX_CLUES);
        }
    }
    if let Ok(re_code) = Regex::new(r"\b[A-Za-z]{1,4}-[A-Za-z0-9]{1,8}\b") {
        for m in re_code.find_iter(&priority_hay) {
            push_clue(&mut clues, &mut seen, m.as_str(), MAX_CLUES);
        }
    }

    // 3. Person + Title clues (strip leading Chinese prepositions and always emit Surname+Title)
    if let Ok(re_person) = Regex::new(
        r"([\u{4e00}-\u{9fa5}]{1,4})(法官|审查员|合议组|律师|博士|教授|主任|经理|老师|书记员|总|工)",
    ) {
        let strip_prefixes = [
            "一下", "刚才", "刚刚", "昨天", "今天", "明天", "下午", "上午", "已经", "刚跟",
            "刚和", "刚与", "和", "跟", "与", "给", "找", "问", "请", "被", "由", "向", "帮",
            "同", "对", "致",
        ];
        for cap in re_person.captures_iter(&priority_hay) {
            let role = cap.get(2).map(|m| m.as_str()).unwrap_or("");
            let mut prefix = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let mut changed = true;
            while changed {
                changed = false;
                for sp in strip_prefixes {
                    if let Some(rest) = prefix.strip_prefix(sp) {
                        if !rest.is_empty() {
                            prefix = rest;
                            changed = true;
                            break;
                        }
                    }
                }
            }
            if !prefix.is_empty() {
                push_clue(&mut clues, &mut seen, &format!("{prefix}{role}"), MAX_CLUES);
            }
            if let Some(last_ch) = prefix.chars().last() {
                push_clue(
                    &mut clues,
                    &mut seen,
                    &format!("{last_ch}{role}"),
                    MAX_CLUES,
                );
            }
        }
    }

    // 4. ASCII/Alphanumeric distinctive terms (>= 3 chars)
    if let Ok(re_ascii) = Regex::new(r"[A-Za-z0-9][A-Za-z0-9_-]{2,18}") {
        for m in re_ascii.find_iter(&format!("{user_note} {file_stem} {parent_dir} {head_excerpt}"))
        {
            push_clue(&mut clues, &mut seen, m.as_str(), MAX_CLUES);
        }
    }

    // 5. Split continuous CJK around common verbs/connectors first, then emit focused 3-char & 4-char CJK windows
    let compact_raw = format!(
        "{}\n{}\n{}",
        user_note.trim(),
        file_stem.trim(),
        head_excerpt
            .lines()
            .take(6)
            .collect::<Vec<_>>()
            .join("\n")
    );
    let compact_sources = Regex::new(
        r"(采用|进行|关于|针对|对于|用于|通过|作为|按照|根据|依据|经由|委托|出具|实验|测试|记录|样品|日期|的|了|和|与|及|并|对|把|被|给|向|从|在|到|于|为)",
    )
    .map(|re| re.replace_all(&compact_raw, " ").into_owned())
    .unwrap_or(compact_raw);

    if let Ok(re_cjk) = Regex::new(r"[\u{4e00}-\u{9fa5}]{2,24}") {
        for m in re_cjk.find_iter(&compact_sources) {
            let chunk = m.as_str();
            let char_vec: Vec<char> = chunk.chars().collect();
            if char_vec.len() <= 8 {
                push_clue(&mut clues, &mut seen, chunk, MAX_CLUES);
            }
            if char_vec.len() >= 3 {
                let limit_len = char_vec.len().min(20);
                for start in 0..limit_len {
                    for win in [3usize, 4usize] {
                        if start + win <= limit_len {
                            let sub: String = char_vec[start..start + win].iter().collect();
                            push_clue(&mut clues, &mut seen, &sub, MAX_CLUES);
                        }
                    }
                }
            }
        }
    }

    clues
}

struct RetrievalRecord {
    matter_code: String,
    source: &'static str,
    snippet: String,
    search_hay: String,
    base_weight: i32,
}

pub fn retrieve_candidate_matters(
    pepin: &Connection,
    wb: Option<&Connection>,
    clues: &[String],
    raw_hay: &str,
    source_sha256: &str,
) -> Result<Vec<PocketCandidateMatter>> {
    let today = today_date();
    let matters = crate::db::list_matters(pepin, today, None, None, false).unwrap_or_default();
    if matters.is_empty() {
        return Ok(Vec::new());
    }
    let matter_map: HashMap<String, &Matter> = matters
        .iter()
        .map(|m| (m.matter_code.clone(), m))
        .collect();

    let mut per_matter_scores: HashMap<String, i32> = HashMap::new();
    let mut per_matter_hits: HashMap<String, Vec<RetrievalHit>> = HashMap::new();

    // Exact identifier direct match via MatterMatcher (+100 pts)
    let matcher = MatterMatcher::from_conn(pepin)?;
    let (direct_primary, direct_secs) = matcher.match_text(raw_hay);
    if !direct_primary.is_empty() && matter_map.contains_key(&direct_primary) {
        *per_matter_scores.entry(direct_primary.clone()).or_insert(0) += 100;
        per_matter_hits
            .entry(direct_primary.clone())
            .or_default()
            .push(RetrievalHit {
                source: "案号直连".into(),
                matched_clue: direct_primary.clone(),
                snippet: matter_map
                    .get(&direct_primary)
                    .map(|m| m.title.clone())
                    .unwrap_or_default(),
                weight: 100,
            });
    }
    for sec in direct_secs {
        if sec != direct_primary && matter_map.contains_key(&sec) {
            *per_matter_scores.entry(sec.clone()).or_insert(0) += 65;
            per_matter_hits
                .entry(sec.clone())
                .or_default()
                .push(RetrievalHit {
                    source: "关联案号".into(),
                    matched_clue: sec.clone(),
                    snippet: matter_map
                        .get(&sec)
                        .map(|m| m.title.clone())
                        .unwrap_or_default(),
                    weight: 65,
                });
        }
    }

    // Load federated searchable records across pepin.db & workbench.db
    let mut records: Vec<RetrievalRecord> = Vec::new();
    for m in &matters {
        if !m.stage_summary.trim().is_empty() || !m.next_steps_summary.trim().is_empty() {
            let snip = if !m.stage_summary.trim().is_empty() {
                m.stage_summary.trim().to_string()
            } else {
                m.next_steps_summary.trim().to_string()
            };
            let hay = format!("{} {}", m.stage_summary, m.next_steps_summary).to_lowercase();
            records.push(RetrievalRecord {
                matter_code: m.matter_code.clone(),
                source: "案件进展",
                snippet: snip.chars().take(72).collect(),
                search_hay: hay,
                base_weight: 36,
            });
        }
        let meta_text = format!(
            "{} {} {} {} {} {} {}",
            m.title,
            m.parties,
            m.maiia_case_line,
            m.forum,
            m.docket_no,
            m.patent_no,
            m.lead_owners
        );
        records.push(RetrievalRecord {
            matter_code: m.matter_code.clone(),
            source: "案件台账",
            snippet: format!("{} · {}", m.title, m.parties)
                .chars()
                .take(72)
                .collect(),
            search_hay: meta_text.to_lowercase(),
            base_weight: 26,
        });
        if !m.client_group.trim().is_empty() {
            records.push(RetrievalRecord {
                matter_code: m.matter_code.clone(),
                source: "客户归属",
                snippet: m.client_group.clone(),
                search_hay: m.client_group.to_lowercase(),
                base_weight: 16,
            });
        }
    }

    if let Ok(mut stmt) = pepin.prepare(
        "SELECT m.matter_code, n.node_code, n.title, n.status, n.window_label,
                n.progress_note, n.next_action, n.source_ref, n.assignee
         FROM nodes n
         JOIN matters m ON m.id = n.matter_id
         WHERE m.archived = 0",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        }) {
            for row in rows.flatten() {
                let (mc, nc, title, status, win, note, next_act, src_ref, assignee) = row;
                let open_bonus = if status == "已完成" || status == "已取消" {
                    0
                } else {
                    6
                };
                let hay =
                    format!("{title} {win} {note} {next_act} {src_ref} {assignee}").to_lowercase();
                records.push(RetrievalRecord {
                    matter_code: mc,
                    source: "排期节点",
                    snippet: format!("{nc} · {title}").chars().take(72).collect(),
                    search_hay: hay,
                    base_weight: 28 + open_bonus,
                });
            }
        }
    }

    if let Ok(mut stmt) = pepin.prepare(
        "SELECT m.matter_code, e.event_date, e.category, e.title, e.detail
         FROM process_events e
         JOIN matters m ON m.id = e.matter_id
         WHERE m.archived = 0
         ORDER BY e.id DESC
         LIMIT 600",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        }) {
            for row in rows.flatten() {
                let (mc, dt, cat, title, detail) = row;
                let hay = format!("{cat} {title} {detail}").to_lowercase();
                records.push(RetrievalRecord {
                    matter_code: mc,
                    source: "沟通动态",
                    snippet: format!("{dt} {title} {detail}")
                        .trim()
                        .chars()
                        .take(72)
                        .collect(),
                    search_hay: hay,
                    base_weight: 32,
                });
            }
        }
    }

    if let Some(wb_conn) = wb {
        if let Ok(mut stmt) = wb_conn.prepare(
            "SELECT matter_code, sha256, original_name, doc_reference_no, notes, parent_rel_dir
             FROM dossier_entries
             WHERE matter_code != ''",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (mc, sha, orig, dref, notes, rel) = row;
                    if !source_sha256.is_empty() && sha == source_sha256 && matter_map.contains_key(&mc)
                    {
                        *per_matter_scores.entry(mc.clone()).or_insert(0) += 120;
                        per_matter_hits
                            .entry(mc.clone())
                            .or_default()
                            .push(RetrievalHit {
                                source: "在卷同源件".into(),
                                matched_clue: "SHA-256".into(),
                                snippet: orig.clone(),
                                weight: 120,
                            });
                    }
                    let hay = format!("{orig} {dref} {notes} {rel}").to_lowercase();
                    records.push(RetrievalRecord {
                        matter_code: mc,
                        source: "在卷材料",
                        snippet: orig.chars().take(72).collect(),
                        search_hay: hay,
                        base_weight: 24,
                    });
                }
            }
        }

        if let Ok(mut stmt) = wb_conn.prepare(
            "SELECT matter_code, original_path, evidence_quote
             FROM pocket_operations
             WHERE undone = 0 AND matter_code != ''
             ORDER BY id DESC
             LIMIT 200",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (mc, orig, quote) = row;
                    let hay = format!("{orig} {quote}").to_lowercase();
                    records.push(RetrievalRecord {
                        matter_code: mc,
                        source: "归档记忆",
                        snippet: quote.chars().take(72).collect(),
                        search_hay: hay,
                        base_weight: 22,
                    });
                }
            }
        }
    }

    // Track highest hit per (matter_code, source, snippet) so overlapping n-grams on the SAME line never inflate score
    let mut best_by_record_snippet: HashMap<(String, &'static str, String), RetrievalHit> =
        HashMap::new();

    for clue in clues {
        let clue_lower = clue.trim().to_lowercase();
        if clue_lower.chars().count() < 2 {
            continue;
        }
        let mut best_per_matter: HashMap<String, (&'static str, String, i32)> = HashMap::new();
        for rec in &records {
            if !matter_map.contains_key(&rec.matter_code) {
                continue;
            }
            if rec.search_hay.contains(&clue_lower) {
                let entry = best_per_matter
                    .entry(rec.matter_code.clone())
                    .or_insert((rec.source, rec.snippet.clone(), 0));
                if rec.base_weight > entry.2 {
                    *entry = (rec.source, rec.snippet.clone(), rec.base_weight);
                }
            }
        }
        let matched_count = best_per_matter.len();
        if matched_count == 0 {
            continue;
        }
        for (mc, (source, snippet, base_w)) in best_per_matter {
            let final_w = match matched_count {
                1 => base_w * 2,
                2 => base_w,
                3 => (base_w * 2) / 3,
                _ => base_w / 3,
            };
            if final_w <= 0 {
                continue;
            }
            let dedup_key = (mc.clone(), source, snippet.clone());
            let prev_w = best_by_record_snippet
                .get(&dedup_key)
                .map(|h| h.weight)
                .unwrap_or(0);
            if final_w > prev_w {
                best_by_record_snippet.insert(
                    dedup_key,
                    RetrievalHit {
                        source: source.to_string(),
                        matched_clue: clue.clone(),
                        snippet,
                        weight: final_w,
                    },
                );
            }
        }
    }

    for ((mc, _, _), hit) in best_by_record_snippet {
        *per_matter_scores.entry(mc.clone()).or_insert(0) += hit.weight;
        per_matter_hits.entry(mc).or_default().push(hit);
    }

    let mut ranked: Vec<(String, i32)> = per_matter_scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let top2_score = ranked.get(1).map(|x| x.1).unwrap_or(0);
    let mut out = Vec::new();
    for (idx, (mc, score)) in ranked.into_iter().take(5).enumerate() {
        let Some(m) = matter_map.get(&mc) else {
            continue;
        };
        let mut hits = per_matter_hits.remove(&mc).unwrap_or_default();
        hits.sort_by(|a, b| b.weight.cmp(&a.weight));
        hits.truncate(4);
        let gap = if idx == 0 { score - top2_score } else { 0 };
        let confidence = if score >= 90 || (idx == 0 && score >= 58 && (gap >= 18 || hits.len() >= 2)) {
            "high"
        } else if score >= 28 {
            "medium"
        } else {
            "low"
        };
        out.push(PocketCandidateMatter {
            matter_code: m.matter_code.clone(),
            matter_title: m.title.clone(),
            client_group: m.client_group.clone(),
            stage_summary: m.stage_summary.clone(),
            score,
            confidence: confidence.into(),
            hits,
        });
    }

    Ok(out)
}

async fn extract_slots_with_mimo(
    config: &AppConfig,
    file_name: &str,
    head_text: &str,
    user_note: Option<&str>,
) -> Option<AiSlotExtraction> {
    if !config.is_ai_ready()
        || (head_text.trim().is_empty() && user_note.unwrap_or("").trim().is_empty())
    {
        return None;
    }

    let note_block = user_note
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("\n用户附言: {s}"))
        .unwrap_or_default();

    let prompt = format!(
        "请阅读以下法律文书/资料内容，并严格只返回 1 个合法 JSON 对象（不要加 Markdown 代码块，不要臆测未出现的日期）：
{{
  \"caseClues\": [\"即使没有案号，也必须抽取 3~8 个可检索线索词：案号/专利号/公证书号、承办法官或审查员姓名、技术专有名词(如材料名/化合物/检测方法)、当事人简称或产品型号\"],
  \"stageFolder\": \"必须且只能从以下 6 个之一原样选择: 01 官方文书 | 02 代理文书 | 03 证据材料 | 04 检测与技术分析 | 05 合同与委托手续 | 06 往来函件与底稿\",
  \"canonicalTitle\": \"简明准确的文书/材料名称（不超过28字，不含后缀）\",
  \"partyRole\": \"原告 / 被告 / 第三人 / 专利权人 / 请求人 / 官方，不确定可留空字符串\",
  \"evidenceNo\": \"若属于举证编号填如 证据23，否则空字符串\",
  \"docDate\": \"文书明确记载的签发/送达/报告 YYYY-MM-DD 日期；正文未明确写出则必须留空字符串\",
  \"evidenceQuote\": \"从正文截取一句最能证明案号或文书性质的原话（不超过60字）\"
}}

原始文件名: {}{}
文书前3页正文:
{}",
        file_name,
        note_block,
        head_text.chars().take(4200).collect::<String>()
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .ok()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是中国法律案卷结构化分拣助手，严格按 7 个 JSON 槽位客观抽取信息与多维检索线索词，绝不臆造未出现的案号或日期。"},
                {"role": "user", "content": prompt}
            ]),
            0.1,
            460,
        ))
        .send()
        .await
        .ok()?;

    if !resp.status().is_success() {
        return None;
    }
    let val: Value = crate::config::parse_json_response(resp).await.ok()?;
    let content = val["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .trim();
    let json_slice = content
        .find('{')
        .and_then(|s| content.rfind('}').map(|e| &content[s..=e]))
        .unwrap_or(content);
    serde_json::from_str::<AiSlotExtraction>(json_slice).ok()
}

async fn disambiguate_matter_with_mimo(
    config: &AppConfig,
    file_name: &str,
    head_text: &str,
    user_note: &str,
    candidates: &[PocketCandidateMatter],
) -> Option<(String, String, String)> {
    if !config.is_ai_ready() || candidates.is_empty() {
        return None;
    }
    let cand_lines: String = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let hits_str = c
                .hits
                .iter()
                .map(|h| format!("[{}: {}] {}", h.source, h.matched_clue, h.snippet))
                .collect::<Vec<_>>()
                .join(" | ");
            format!(
                "{}. 案号:{} | 客户:{} | 标题:{} | 阶段进展:{} | 检索引擎命中(score={}): {}",
                i + 1,
                c.matter_code,
                c.client_group,
                c.matter_title,
                c.stage_summary,
                c.score,
                hits_str
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let prompt = format!(
        "根据「文件线索」与「全库二次检索出的候选案件详情」，判断该文件最可能属于哪个候选案件。严格只返回 1 个合法 JSON 对象：
{{
  \"bestMatterCode\": \"必须从候选列表中的真实 matterCode 选择一个，若所有候选都不相关则返回空字符串\",
  \"confidence\": \"high | medium | low\",
  \"reasoning\": \"用1句话说明依据（例如：文件中提及的‘金相晶界分析’与 C-101 最新阶段进展一致）\"
}}

文件名: {file_name}
用户附言: {user_note}
正文摘录:
{}

检索候选案件:
{cand_lines}",
        head_text.chars().take(1600).collect::<String>()
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .ok()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是法律案卷二轮消歧助手。只能从给定的真实候选案号中选择，不允许编造不存在的案号。"},
                {"role": "user", "content": prompt}
            ]),
            0.1,
            220,
        ))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = crate::config::parse_json_response(resp).await.ok()?;
    let content = val["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .trim();
    let json_slice = content
        .find('{')
        .and_then(|s| content.rfind('}').map(|e| &content[s..=e]))
        .unwrap_or(content);
    let parsed: Value = serde_json::from_str(json_slice).ok()?;
    let code = parsed["bestMatterCode"].as_str().unwrap_or("").trim().to_string();
    if !code.is_empty() && !candidates.iter().any(|c| c.matter_code == code) {
        return None;
    }
    let conf = match parsed["confidence"].as_str().unwrap_or("medium") {
        "high" | "medium" | "low" => parsed["confidence"].as_str().unwrap_or("medium").to_string(),
        _ => "medium".to_string(),
    };
    let reason = parsed["reasoning"].as_str().unwrap_or("").trim().to_string();
    Some((code, conf, reason))
}

pub fn build_routing_plan(
    pepin: &Connection,
    wb: Option<&Connection>,
    rules: &PocketRuleConfig,
    playbooks: &[crate::recommender::LegalPlaybook],
    file_path: &Path,
    head_text: &str,
    ai_slots: Option<&AiSlotExtraction>,
    default_matter_code: Option<&str>,
    user_note: Option<&str>,
    ai_disambig: Option<&(String, String, String)>,
) -> Result<PocketItemPlan> {
    if !file_path.exists() || !file_path.is_file() {
        anyhow::bail!("文件不存在或无法读取: {}", file_path.display());
    }
    let md = fs::metadata(file_path)?;
    let size_bytes = md.len() as i64;
    let original_path = file_path.to_string_lossy().to_string();
    let original_name = file_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "未命名文件".into());
    let parent_dir = file_path
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = file_path
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let stem_orig = file_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| original_name.clone());
    let sha256 = file_sha256_bounded(file_path, size_bytes);

    let today = today_date();
    let matcher = MatterMatcher::from_conn(pepin)?;
    let parsed_fn = parse_legal_filename_with_matcher(&original_path, &original_name, Some(&matcher));

    let note_str = user_note.unwrap_or("").trim();
    let ai_clues_slice = ai_slots.map(|s| s.case_clues.as_slice()).unwrap_or(&[]);
    let ai_clues_text = ai_clues_slice.join(" ");
    let combined_hay = format!("{original_name}\n{note_str}\n{ai_clues_text}\n{head_text}");

    let (direct_matched, _matched_sec) = matcher.match_text(&combined_hay);

    // Round 1 + Round 2 Federated Retrieval across pepin + workbench DB
    let extracted_clues =
        extract_search_clues(&original_name, &parent_dir, head_text, note_str, ai_clues_slice);
    let candidate_matters =
        retrieve_candidate_matters(pepin, wb, &extracted_clues, &combined_hay, &sha256)
            .unwrap_or_default();

    let (resolved_matter_code, confidence, resolution_reasoning, retrieval_hits) = if !direct_matched
        .is_empty()
    {
        let top_hits = candidate_matters
            .iter()
            .find(|c| c.matter_code == direct_matched)
            .map(|c| c.hits.clone())
            .unwrap_or_default();
        (
            direct_matched,
            "high".to_string(),
            "已通过文件正文/附言中的案号或专利号直连案件".to_string(),
            top_hits,
        )
    } else if !parsed_fn.matter_code.is_empty() {
        let top_hits = candidate_matters
            .iter()
            .find(|c| c.matter_code == parsed_fn.matter_code)
            .map(|c| c.hits.clone())
            .unwrap_or_default();
        (
            parsed_fn.matter_code.clone(),
            "high".to_string(),
            "文件名包含内部案件编码".to_string(),
            top_hits,
        )
    } else if let Some((ai_code, ai_conf, ai_reason)) = ai_disambig {
        let hits = candidate_matters
            .iter()
            .find(|c| c.matter_code == *ai_code)
            .map(|c| c.hits.clone())
            .unwrap_or_default();
        (
            ai_code.clone(),
            if ai_code.is_empty() {
                "unmatched".to_string()
            } else {
                ai_conf.clone()
            },
            if ai_reason.is_empty() {
                "已完成 AI 线索抽取 + 二轮检索消歧".to_string()
            } else {
                ai_reason.clone()
            },
            hits,
        )
    } else if let Some(top) = candidate_matters.first() {
        if top.confidence == "high" || top.score >= 45 {
            let reason = top
                .hits
                .first()
                .map(|h| format!("二轮检索命中 [{}]「{}」", h.source, h.matched_clue))
                .unwrap_or_else(|| "二轮全库线索检索匹配".to_string());
            (
                top.matter_code.clone(),
                top.confidence.clone(),
                reason,
                top.hits.clone(),
            )
        } else {
            let fallback = default_matter_code.unwrap_or("").trim().to_string();
            let reason = if fallback.is_empty() {
                "仅提取到弱线索，已列出候选案件供一键点选确认".to_string()
            } else {
                "未确信唯一案号，暂沿用当前上下文案件（可点选下方候选切换）".to_string()
            };
            (fallback, "medium".to_string(), reason, top.hits.clone())
        }
    } else {
        let fallback = default_matter_code.unwrap_or("").trim().to_string();
        let conf = if fallback.is_empty() {
            "unmatched".to_string()
        } else {
            "low".to_string()
        };
        (
            fallback,
            conf,
            "未命中案件库直接索引线索，已路由至待归案收件箱".to_string(),
            Vec::new(),
        )
    };

    let all_matters = crate::db::list_matters(pepin, today, None, None, true).unwrap_or_default();
    let matched_matter = all_matters
        .iter()
        .find(|m| m.matter_code == resolved_matter_code)
        .cloned();

    let stage_folder = if let Some(s) = ai_slots.filter(|x| !x.stage_folder.trim().is_empty()) {
        clamp_canonical_stage(&s.stage_folder)
    } else {
        infer_stage_from_text(&combined_hay, &parsed_fn.stage_folder)
    };

    let party_role = ai_slots
        .and_then(|s| {
            let p = s.party_role.trim();
            if p.is_empty() { None } else { Some(p.to_string()) }
        })
        .unwrap_or_else(|| parsed_fn.party_role.clone());

    let evidence_no = ai_slots
        .and_then(|s| {
            let e = s.evidence_no.trim();
            if e.is_empty() { None } else { Some(e.to_string()) }
        })
        .unwrap_or_else(|| parsed_fn.evidence_no.clone());

    let canonical_title = ai_slots
        .and_then(|s| {
            let t = s.canonical_title.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        })
        .unwrap_or_else(|| stem_orig.clone());

    let mut warnings = Vec::new();
    let doc_date = if let Some(ai_d) = ai_slots.and_then(|s| parse_valid_ymd(&s.doc_date)) {
        ai_d
    } else if !parsed_fn.doc_date.is_empty() {
        parsed_fn.doc_date.clone()
    } else {
        extract_body_doc_date(head_text)
    };

    if doc_date.is_empty() {
        warnings.push("正文及文件名均未发现明确文书日期，按规则保持日期槽留空（不以修改时间替代）。".into());
    }
    if resolved_matter_code.is_empty() {
        warnings.push("未完全确定归属案号：可点选上方检索候选案件，或先暂存「00_待归案收件箱」。".into());
    }

    let evidence_quote = ai_slots
        .and_then(|s| {
            let q = s.evidence_quote.trim();
            if q.is_empty() { None } else { Some(q.to_string()) }
        })
        .unwrap_or_else(|| {
            head_text
                .lines()
                .map(str::trim)
                .find(|l| l.chars().count() >= 6)
                .unwrap_or(original_name.as_str())
                .chars()
                .take(70)
                .collect()
        });

    let evidence_or_ref = if !evidence_no.is_empty() {
        evidence_no.clone()
    } else {
        parsed_fn.doc_reference_no.clone()
    };

    let dest_dir = render_destination_folder(rules, matched_matter.as_ref(), &stage_folder);
    let dest_stem = render_file_stem(
        rules,
        &resolved_matter_code,
        &party_role,
        &evidence_or_ref,
        &canonical_title,
        &doc_date,
    );
    let (final_dest_path, already_archived) =
        resolve_noclobber_path(&dest_dir, &dest_stem, &ext, &sha256);

    let proposed_file_name = final_dest_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| original_name.clone());

    let mut matched_playbook_id = None;
    let mut matched_playbook_name = None;
    let mut recommended_nodes_count = 0usize;
    if !playbooks.is_empty() {
        if let Ok(rec) = analyze_with_connections(
            pepin,
            wb,
            playbooks,
            &RecommendationRequest {
                mode: "raw_text".into(),
                file_path: Some(original_path.clone()),
                matter_code: if resolved_matter_code.is_empty() {
                    None
                } else {
                    Some(resolved_matter_code.clone())
                },
                raw_title: Some(format!("{original_name} {canonical_title} {note_str}")),
                raw_text: Some(head_text.to_string()),
                extract_text: Some(false),
                ..Default::default()
            },
            Some(head_text.to_string()),
        ) {
            matched_playbook_id = Some(rec.selected_playbook.id);
            matched_playbook_name = Some(rec.selected_playbook.name);
            recommended_nodes_count = rec.items.iter().filter(|i| !i.already_exists).count();
        }
    }

    let mut merged_clues = ai_slots.map(|s| s.case_clues.clone()).unwrap_or_default();
    for c in extracted_clues {
        if merged_clues.len() >= 10 {
            break;
        }
        if !merged_clues.contains(&c) {
            merged_clues.push(c);
        }
    }

    let completable_nodes = if !resolved_matter_code.is_empty() {
        find_completable_nodes(pepin, &resolved_matter_code, &canonical_title, &stage_folder)
    } else {
        Vec::new()
    };

    Ok(PocketItemPlan {
        original_path,
        original_name,
        ext,
        size_bytes,
        sha256,
        matter_code: resolved_matter_code,
        matter_title: matched_matter.as_ref().map(|m| m.title.clone()).unwrap_or_default(),
        client_group: matched_matter
            .as_ref()
            .map(|m| m.client_group.clone())
            .unwrap_or_else(|| "待归案".into()),
        stage_folder,
        party_role,
        evidence_no,
        canonical_title,
        doc_date,
        evidence_quote,
        case_clues: merged_clues,
        ai_used: ai_slots.is_some() || ai_disambig.is_some(),
        action_mode: rules.default_action.clone(),
        proposed_folder: dest_dir.to_string_lossy().to_string(),
        proposed_file_name,
        proposed_full_path: final_dest_path.to_string_lossy().to_string(),
        already_archived,
        extracted_text_snippet: head_text.chars().take(320).collect(),
        matched_playbook_id,
        matched_playbook_name,
        recommended_nodes_count,
        warnings,
        confidence,
        resolution_reasoning,
        retrieval_hits,
        candidate_matters,
        completable_nodes,
    })
}

pub fn find_completable_nodes(
    pepin: &Connection,
    matter_code: &str,
    canonical_title: &str,
    stage_folder: &str,
) -> Vec<CompletableNodeHint> {
    if matter_code.trim().is_empty() {
        return Vec::new();
    }
    let today = today_date();
    let Ok(nodes) = crate::db::list_nodes(pepin, today, Some(matter_code), None, None, true, false, None) else {
        return Vec::new();
    };

    let doc_hay = format!("{} {}", canonical_title, stage_folder).to_lowercase();
    let pairs: &[(&[&str], &[&str], &str)] = &[
        (&["答辩状", "意见陈述", "代理词", "复议申请"], &["答辩", "意见陈述", "代理词", "复议"], "提交文书匹配答辩/陈述节点"),
        (&["举证", "证据清单", "证据目录", "公证书"], &["举证", "证据", "质证"], "证据提交匹配举证节点"),
        (&["检测报告", "实验报告", "分析报告", "拆解", "成分", "sem"], &["检测", "报告", "送检", "筛选", "测试"], "检测/分析报告匹配推进节点"),
        (&["起诉状", "请求书", "立案"], &["立案", "起诉", "提交请求", "递交"], "程序发起文书匹配立案节点"),
        (&["上诉状", "管辖权异议", "反诉状"], &["上诉", "管辖", "反诉"], "专项程序文书匹配对应节点"),
        (&["回执", "委托书", "授权委托"], &["回执", "委托", "手续"], "回执/手续材料匹配办理节点"),
        (&["和解", "调解", "撤诉"], &["和解", "调解", "撤诉"], "结案/和解文书匹配处置节点"),
        (&["保全申请", "保全担保"], &["保全"], "保全材料匹配保全节点"),
    ];

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for node in nodes {
        if crate::db::is_node_closed(&node.status) {
            continue;
        }
        let node_hay = format!("{} {}", node.title, node.node_kind).to_lowercase();
        let mut matched_reason: Option<String> = None;

        for (doc_kws, node_kws, reason) in pairs {
            if doc_kws.iter().any(|k| doc_hay.contains(k)) && node_kws.iter().any(|k| node_hay.contains(k)) {
                matched_reason = Some((*reason).to_string());
                break;
            }
        }

        if matched_reason.is_none() {
            let direct_tokens: Vec<&str> = ["答辩", "举证", "检测", "起诉", "上诉", "回执", "汇报", "审查", "口审", "开庭"]
                .into_iter()
                .filter(|kw| canonical_title.contains(kw) && node_hay.contains(kw))
                .collect();
            if let Some(tok) = direct_tokens.first() {
                matched_reason = Some(format!("归档标题与节点关键词「{tok}」一致"));
            }
        }

        if let Some(reason) = matched_reason {
            if seen.insert(node.node_code.clone()) {
                out.push(CompletableNodeHint {
                    matter_code: node.matter_code,
                    node_code: node.node_code,
                    title: node.title,
                    due_date: node.due_date,
                    node_kind: node.node_kind,
                    match_reason: reason,
                });
                if out.len() >= 3 {
                    break;
                }
            }
        }
    }
    out
}

fn push_unique_file(
    result: &mut Vec<PathBuf>,
    seen: &mut HashSet<String>,
    p: PathBuf,
    max_files: usize,
) {
    if result.len() >= max_files {
        return;
    }
    if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
        if name.starts_with('.') || name.starts_with("~$") {
            return;
        }
    }
    let key = p.to_string_lossy().to_string();
    if seen.insert(key) {
        result.push(p);
    }
}

pub fn expand_input_paths_into(raw_paths: &[String], staging_base: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let max_files = 40usize;

    for raw in raw_paths {
        if result.len() >= max_files {
            break;
        }
        let p = PathBuf::from(raw.trim());
        if !p.exists() {
            continue;
        }
        if p.is_dir() {
            for entry in walkdir::WalkDir::new(&p)
                .max_depth(3)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                if result.len() >= max_files {
                    break;
                }
                let ep = entry.path();
                if ep.is_file() {
                    let rel = ep.strip_prefix(&p).unwrap_or(ep);
                    let has_hidden = rel.components().any(|c| {
                        let s = c.as_os_str().to_string_lossy();
                        s.starts_with('.') || s == "__MACOSX"
                    });
                    if !has_hidden {
                        push_unique_file(&mut result, &mut seen, ep.to_path_buf(), max_files);
                    }
                }
            }
            continue;
        }

        let ext = p
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if ext == "zip" {
            if let Ok(file) = File::open(&p) {
                if let Ok(mut archive) = zip::ZipArchive::new(file) {
                    let batch_dir = staging_base.join(format!("zip_{}", &Uuid::new_v4().simple().to_string()[..8]));
                    let _ = fs::create_dir_all(&batch_dir);
                    for idx in 0..archive.len() {
                        if result.len() >= max_files {
                            break;
                        }
                        let Ok(mut entry) = archive.by_index(idx) else {
                            continue;
                        };
                        if !entry.is_file() || entry.size() > 25 * 1024 * 1024 {
                            continue;
                        }
                        let Some(rel) = entry.enclosed_name().map(|r| r.to_path_buf()) else {
                            continue;
                        };
                        let rel_str = rel.to_string_lossy();
                        if rel_str.contains("__MACOSX")
                            || rel.file_name().and_then(|s| s.to_str()).map(|s| s.starts_with('.') || s.starts_with("~$")).unwrap_or(false)
                        {
                            continue;
                        }
                        let out_path = batch_dir.join(&rel);
                        if let Some(parent) = out_path.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        if let Ok(mut out_file) = File::create(&out_path) {
                            if std::io::copy(&mut entry, &mut out_file).is_ok() {
                                push_unique_file(&mut result, &mut seen, out_path, max_files);
                            }
                        }
                    }
                }
            }
            continue;
        }

        if p.is_file() {
            push_unique_file(&mut result, &mut seen, p, max_files);
        }
    }

    result
}

pub fn expand_input_paths(raw_paths: &[String], config: &AppConfig) -> Vec<PathBuf> {
    let staging = config
        .workbench_db_path
        .parent()
        .unwrap_or_else(|| Path::new("/tmp"))
        .join("pocket_staging");
    expand_input_paths_into(raw_paths, &staging)
}

pub fn save_clipboard_image_png(config: &AppConfig, base64_data: &str) -> Result<String> {
    use base64::Engine as _;
    let payload = base64_data
        .trim()
        .split_once("base64,")
        .map(|(_, b)| b)
        .unwrap_or(base64_data.trim());
    let compact: String = payload.lines().map(str::trim).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .map_err(|e| anyhow::anyhow!("剪贴板图片 Base64 解码失败: {e}"))?;
    if bytes.is_empty() {
        anyhow::bail!("剪贴板图片内容为空");
    }

    let dir = config
        .workbench_db_path
        .parent()
        .unwrap_or_else(|| Path::new("/tmp"))
        .join("pocket_clipboard");
    fs::create_dir_all(&dir)?;

    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
    let suffix = &Uuid::new_v4().simple().to_string()[..6];
    let ext = if bytes.starts_with(b"\xFF\xD8\xFF") {
        "jpg"
    } else if bytes.starts_with(b"RIFF") {
        "webp"
    } else {
        "png"
    };
    let dest = dir.join(format!("剪贴板截图_{ts}_{suffix}.{ext}"));
    fs::write(&dest, &bytes)?;
    Ok(dest.to_string_lossy().to_string())
}

pub async fn analyze_pocket_files_async(
    config: AppConfig,
    paths: Vec<String>,
    use_ai: bool,
    default_matter_code: Option<String>,
    user_note: Option<String>,
) -> Result<PocketAnalyzeResult> {
    let rules = load_pocket_rules(&config);
    let expanded_paths = expand_input_paths(&paths, &config);

    // Phase 1: Extract bounded text on blocking pool (zero Connection held)
    let mut extracted_pairs: Vec<(PathBuf, String)> = Vec::new();
    for p in expanded_paths {
        if !p.exists() || !p.is_file() {
            continue;
        }
        let p_clone = p.clone();
        let text = tokio::task::spawn_blocking(move || extract_doc_head_text(&p_clone))
            .await
            .unwrap_or_default();
        extracted_pairs.push((p, text));
    }

    // Phase 2 (AI Round 1): Extract 7 slots + multi-dim search clues (zero Connection held!)
    let mut ai_map: HashMap<String, AiSlotExtraction> = HashMap::new();
    if use_ai && config.is_ai_ready() {
        for (p, text) in &extracted_pairs {
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Some(slots) =
                extract_slots_with_mimo(&config, &fname, text, user_note.as_deref()).await
            {
                ai_map.insert(p.to_string_lossy().to_string(), slots);
            }
        }
    }

    // Phase 2.5 (Retrieval Round 2): Pre-retrieve candidate matters for ambiguous items
    let cfg_mid = config.clone();
    let pairs_mid = extracted_pairs.clone();
    let ai_mid = ai_map.clone();
    let note_mid = user_note.clone().unwrap_or_default();
    let ambiguity_queue: Vec<(String, String, Vec<PocketCandidateMatter>)> =
        tokio::task::spawn_blocking(move || -> Result<_> {
            let pepin = open_conn(&cfg_mid.db_path)?;
            let wb = open_workbench_conn(&cfg_mid.workbench_db_path).ok();
            let mut needs = Vec::new();
            for (p, text) in &pairs_mid {
                let key = p.to_string_lossy().to_string();
                let fname = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let parent_dir = p
                    .parent()
                    .and_then(|d| d.file_name())
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let size_bytes = fs::metadata(p).map(|m| m.len() as i64).unwrap_or(-1);
                let sha = file_sha256_bounded(p, size_bytes);
                let ai_clues = ai_mid
                    .get(&key)
                    .map(|s| s.case_clues.as_slice())
                    .unwrap_or(&[]);
                let clues = extract_search_clues(&fname, &parent_dir, text, &note_mid, ai_clues);
                let hay = format!("{fname}\n{note_mid}\n{}\n{text}", ai_clues.join(" "));
                let cands =
                    retrieve_candidate_matters(&pepin, wb.as_ref(), &clues, &hay, &sha)
                        .unwrap_or_default();
                let top_score = cands.first().map(|c| c.score).unwrap_or(0);
                if !cands.is_empty() && top_score < 95 {
                    needs.push((key, text.clone(), cands));
                }
            }
            Ok(needs)
        })
        .await??;

    // Phase 2.8 (AI Round 2): Grounded disambiguation against retrieved candidates
    let mut disambig_map: HashMap<String, (String, String, String)> = HashMap::new();
    if use_ai && config.is_ai_ready() {
        let note_str = user_note.as_deref().unwrap_or("");
        for (key, text, cands) in ambiguity_queue {
            let fname = Path::new(&key)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Some(res) =
                disambiguate_matter_with_mimo(&config, &fname, &text, note_str, &cands).await
            {
                disambig_map.insert(key, res);
            }
        }
    }

    // Phase 3: Deterministic routing + playbook matching with DB connections
    let cfg_clone = config.clone();
    tokio::task::spawn_blocking(move || -> Result<PocketAnalyzeResult> {
        let pepin = open_conn(&cfg_clone.db_path)?;
        let wb = open_workbench_conn(&cfg_clone.workbench_db_path).ok();
        let playbooks = load_playbooks(&cfg_clone).unwrap_or_default();
        let mut items = Vec::new();
        for (p, text) in &extracted_pairs {
            let key = p.to_string_lossy().to_string();
            let slots = ai_map.get(&key);
            let disambig = disambig_map.get(&key);
            if let Ok(plan) = build_routing_plan(
                &pepin,
                wb.as_ref(),
                &rules,
                &playbooks,
                p,
                text,
                slots,
                default_matter_code.as_deref(),
                user_note.as_deref(),
                disambig,
            ) {
                items.push(plan);
            }
        }
        Ok(PocketAnalyzeResult { rules, items })
    })
    .await?
}

fn cn_weekday_index(ch: char) -> Option<u32> {
    match ch {
        '一' => Some(0),
        '二' => Some(1),
        '三' => Some(2),
        '四' => Some(3),
        '五' => Some(4),
        '六' => Some(5),
        '日' | '天' => Some(6),
        _ => None,
    }
}

pub fn parse_natural_cn_datetime(text: &str, today: NaiveDate) -> (String, String) {
    let mut due_date = String::new();
    let mut due_time = String::new();

    if let Ok(re_iso) = Regex::new(r"(20\d{2})[-/](\d{1,2})[-/](\d{1,2})") {
        if let Some(cap) = re_iso.captures(text) {
            if let (Ok(y), Ok(m), Ok(d)) = (
                cap[1].parse::<i32>(),
                cap[2].parse::<u32>(),
                cap[3].parse::<u32>(),
            ) {
                if let Some(nd) = NaiveDate::from_ymd_opt(y, m, d) {
                    due_date = nd.format("%Y-%m-%d").to_string();
                }
            }
        }
    }
    if due_date.is_empty() {
        if let Ok(re_ymd) = Regex::new(r"(20\d{2})\s*年\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日?") {
            if let Some(cap) = re_ymd.captures(text) {
                if let (Ok(y), Ok(m), Ok(d)) = (
                    cap[1].parse::<i32>(),
                    cap[2].parse::<u32>(),
                    cap[3].parse::<u32>(),
                ) {
                    if let Some(nd) = NaiveDate::from_ymd_opt(y, m, d) {
                        due_date = nd.format("%Y-%m-%d").to_string();
                    }
                }
            }
        }
    }
    if due_date.is_empty() {
        if let Ok(re_md) = Regex::new(r"(\d{1,2})\s*[月./]\s*(\d{1,2})\s*日?") {
            if let Some(cap) = re_md.captures(text) {
                if let (Ok(m), Ok(d)) = (cap[1].parse::<u32>(), cap[2].parse::<u32>()) {
                    let y = if m + 1 < today.month() {
                        today.year() + 1
                    } else {
                        today.year()
                    };
                    if let Some(nd) = NaiveDate::from_ymd_opt(y, m, d) {
                        due_date = nd.format("%Y-%m-%d").to_string();
                    }
                }
            }
        }
    }
    if due_date.is_empty() {
        if text.contains("大后天") {
            due_date = (today + Duration::days(3)).format("%Y-%m-%d").to_string();
        } else if text.contains("后天") {
            due_date = (today + Duration::days(2)).format("%Y-%m-%d").to_string();
        } else if text.contains("明天") || text.contains("明日") {
            due_date = (today + Duration::days(1)).format("%Y-%m-%d").to_string();
        } else if text.contains("今天") || text.contains("今日") {
            due_date = today.format("%Y-%m-%d").to_string();
        } else if let Ok(re_wk) = Regex::new(r"(下周|本周|这周|周)([一二三四五六日天])") {
            if let Some(cap) = re_wk.captures(text) {
                let prefix = cap.get(1).map(|m| m.as_str()).unwrap_or("周");
                if let Some(target_wd) = cap
                    .get(2)
                    .and_then(|m| m.as_str().chars().next())
                    .and_then(cn_weekday_index)
                {
                    let cur_wd = today.weekday().num_days_from_monday();
                    let delta = if prefix == "下周" {
                        (7 - cur_wd) + target_wd
                    } else if prefix == "本周" || prefix == "这周" || target_wd >= cur_wd {
                        if target_wd >= cur_wd {
                            target_wd - cur_wd
                        } else {
                            (7 - cur_wd) + target_wd
                        }
                    } else {
                        (7 - cur_wd) + target_wd
                    };
                    due_date = (today + Duration::days(delta as i64))
                        .format("%Y-%m-%d")
                        .to_string();
                }
            }
        }
    }

    if let Ok(re_hhmm) = Regex::new(r"\b(\d{1,2}):([0-5]\d)\b") {
        if let Some(cap) = re_hhmm.captures(text) {
            if let Ok(h) = cap[1].parse::<u32>() {
                if h < 24 {
                    due_time = format!("{h:02}:{}", &cap[2]);
                }
            }
        }
    }
    if due_time.is_empty() {
        if let Ok(re_cn_time) =
            Regex::new(r"(上午|下午|晚上)?\s*(十一|十二|[一二两三四五六七八九十\d]{1,2})\s*[点时](半)?")
        {
            if let Some(cap) = re_cn_time.captures(text) {
                let period = cap.get(1).map(|m| m.as_str()).unwrap_or("");
                let hr_parsed = cap[2].trim().parse::<u32>().ok().or_else(|| match cap[2].trim() {
                    "零" => Some(0),
                    "一" => Some(1),
                    "二" | "两" => Some(2),
                    "三" => Some(3),
                    "四" => Some(4),
                    "五" => Some(5),
                    "六" => Some(6),
                    "七" => Some(7),
                    "八" => Some(8),
                    "九" => Some(9),
                    "十" => Some(10),
                    "十一" => Some(11),
                    "十二" => Some(12),
                    _ => None,
                });
                if let Some(mut h) = hr_parsed {
                    if (period == "下午" || period == "晚上") && h >= 1 && h <= 11 {
                        h += 12;
                    }
                    if h < 24 {
                        let min = if cap.get(3).is_some() { "30" } else { "00" };
                        due_time = format!("{h:02}:{min}");
                    }
                }
            }
        }
    }

    (due_date, due_time)
}

fn detect_statutory_rule_for_query(body: &str) -> (&'static str, &'static str) {
    let foreign = body.contains("涉外") || body.contains("境外") || body.contains("无住所");
    if foreign {
        if body.contains("裁定") {
            return ("appeal_ruling_foreign_30d", "提交裁定上诉状");
        }
        if body.contains("管辖") {
            return ("civil_jurisdiction_foreign_30d", "提出管辖权异议");
        }
        if body.contains("上诉") || body.contains("判决") {
            return ("appeal_judgment_foreign_30d", "提交涉外上诉状");
        }
        return ("civil_defense_foreign_30d", "提交涉外答辩状");
    }
    if body.contains("保全") && (body.contains("复议") || body.contains("裁定")) {
        return ("preservation_reconsideration_5d", "提交保全裁定复议申请");
    }
    if (body.contains("口审") || body.contains("口头审理")) && body.contains("回执") {
        return ("cnipa_invalid_hearing_receipt_7d", "提交无效口头审理回执（<=4人）");
    }
    if body.contains("行政裁决") {
        if body.contains("立案") || body.contains("5个工作日") {
            return ("admin_ruling_filing_5wd", "跟进知产局行政裁决立案审查");
        }
        if body.contains("审结") || body.contains("3个月") {
            return ("admin_ruling_trial_limit_3m", "行政裁决审限到期监控");
        }
        if body.contains("起诉") || body.contains("不服") {
            return ("admin_ruling_sue_15d", "提起行政裁决不服行政诉讼");
        }
        return ("admin_ruling_defense_15d", "提交行政裁决答辩书与举证");
    }
    if body.contains("无效") && (body.contains("起诉") || body.contains("行诉") || body.contains("北京知产")) {
        return ("patent_invalid_admin_sue_3m", "向北京知产法院提起行政诉讼");
    }
    if body.contains("无效") {
        return ("patent_invalid_response_1m", "提交专利无效转文答复/补充意见");
    }
    if body.contains("管辖") {
        return ("civil_jurisdiction_objection_15d", "提出管辖权异议");
    }
    if body.contains("一通") || body.contains("第一次审查意见") {
        if body.contains("纸质") || body.contains("邮寄") {
            return ("cnipa_oa1_postal_4m", "提交国知局一通答复");
        }
        return ("cnipa_oa1_electronic_4m", "提交国知局一通答复（电子）");
    }
    if body.contains("二通") || body.contains("三通") || body.contains("审查意见") {
        if body.contains("纸质") || body.contains("邮寄") {
            return ("cnipa_oa_subsequent_postal_2m", "提交国知局再次审查意见答复");
        }
        return ("cnipa_oa_subsequent_electronic_2m", "提交国知局再次审查意见答复（电子）");
    }
    if body.contains("裁定") {
        return ("appeal_ruling_10d", "提交一审裁定上诉状");
    }
    if body.contains("上诉") || body.contains("判决") {
        return ("appeal_judgment_15d", "提交一审判决上诉状");
    }
    if body.contains("7日") {
        return ("cnipa_invalid_hearing_receipt_7d", "提交7日回执/材料");
    }
    if body.contains("5日") {
        return ("preservation_reconsideration_5d", "提交5日复议/响应");
    }
    if body.contains("10日") {
        return ("appeal_ruling_10d", "提交10日裁定上诉状");
    }
    if body.contains("1个月") || body.contains("一个月") {
        return ("patent_invalid_response_1m", "提交1个月指定期间答复");
    }
    if body.contains("3个月") || body.contains("三个月") {
        return ("patent_invalid_admin_sue_3m", "提起3个月行政起诉/推进");
    }
    ("civil_defense_15d", "提交答辩状/举证材料")
}

fn try_compute_inline_deadline(body: &str, today: NaiveDate) -> Option<DeadlineCalcInline> {
    let trimmed = body.trim();
    let explicit_calc = ["算期限:", "算期限：", "绝限:", "绝限：", "期限:", "期限：", "计算期限:"]
        .iter()
        .any(|p| trimmed.starts_with(p));
    let calc_question = Regex::new(r"(算|推算|哪天|何时|截止|绝限|到期|怎么算|什么时候到期)")
        .map(|re| re.is_match(trimmed))
        .unwrap_or(false)
        && Regex::new(r"(答辩|上诉|起诉|复议|回执|管辖|立案审查|审结|一通|二通|无效|行政裁决|15日|30日|10日|7日|5日|1个月|3个月|4个月|5个工作日)")
            .map(|re| re.is_match(trimmed))
            .unwrap_or(false);

    if !explicit_calc && !calc_question {
        return None;
    }

    let (parsed_base, _) = parse_natural_cn_datetime(trimmed, today);
    let base_date = if parsed_base.is_empty() {
        today.format("%Y-%m-%d").to_string()
    } else {
        parsed_base
    };
    let (rule_id, suggested_title) = detect_statutory_rule_for_query(trimmed);
    let res = crate::deadlines::calculate_deadline(rule_id, &base_date, None).ok()?;
    Some(DeadlineCalcInline {
        rule_id: res.rule_id,
        rule_label: res.rule_label,
        base_date: res.base_date,
        raw_due_date: res.raw_due_date,
        final_due_date: res.final_due_date,
        basis: res.basis,
        extended_reasons: res.extended_reasons,
        warning: res.warning,
        suggested_title: suggested_title.into(),
        default_node_kind: res.default_node_kind,
    })
}

pub fn preview_universal_input(
    pepin: &Connection,
    wb: Option<&Connection>,
    raw_text: &str,
    default_matter_code: Option<&str>,
) -> Result<UniversalInputPreview> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Ok(UniversalInputPreview {
            intent: "todo".into(),
            clean_title: String::new(),
            detail: String::new(),
            matter_code: default_matter_code.unwrap_or("").trim().to_string(),
            matter_title: String::new(),
            confidence: "low".into(),
            due_date: String::new(),
            due_time: String::new(),
            node_kind: "内部任务".into(),
            event_category: "沟通记录".into(),
            pin_today: false,
            sync_stage_summary: false,
            retrieval_hits: Vec::new(),
            candidate_matters: Vec::new(),
            summary_badge: "输入待办、排期、算期限、问案件、立案、12368短信或拖入文件/截图".into(),
            deadline_preview: None,
        });
    }

    // 1. Court service SMS detection
    let is_sms = Regex::new(r"(?i)https?://")
        .map(|re| re.is_match(trimmed))
        .unwrap_or(false)
        && Regex::new(r"(?i)(court\.gov\.cn|12368|zxfw|sdxx|sdfw|qdbh=|sdbh=|送达|电子送达)")
            .map(|re| re.is_match(trimmed))
            .unwrap_or(false);
    if is_sms {
        let clues = extract_search_clues("", "", "", trimmed, &[]);
        let candidates = retrieve_candidate_matters(pepin, wb, &clues, trimmed, "")?;
        let resolved = candidates
            .first()
            .filter(|c| c.confidence == "high" || c.score >= 50)
            .map(|c| c.matter_code.clone())
            .unwrap_or_default();
        let matter_title = candidates
            .iter()
            .find(|c| c.matter_code == resolved)
            .map(|c| c.matter_title.clone())
            .unwrap_or_default();
        return Ok(UniversalInputPreview {
            intent: "court_sms".into(),
            clean_title: "12368 法院电子送达取件".into(),
            detail: trimmed.to_string(),
            matter_code: resolved,
            matter_title,
            confidence: "high".into(),
            due_date: String::new(),
            due_time: String::new(),
            node_kind: "开庭/口审".into(),
            event_category: "法院通知".into(),
            pin_today: false,
            sync_stage_summary: false,
            retrieval_hits: candidates.first().map(|c| c.hits.clone()).unwrap_or_default(),
            candidate_matters: candidates,
            summary_badge: "识别到法院电子送达短信 · 后台自动静默取件，送达完成弹出小达鸭彩蛋".into(),
            deadline_preview: None,
        });
    }

    // 1.5 Explicit new case intake shortcut ("立案:" / "新案:" / "新建案件")
    let mut intake_body: Option<&str> = None;
    for prefix in ["立案:", "立案：", "新案:", "新案：", "新建案件:", "新建案件："] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            intake_body = Some(rest.trim());
            break;
        }
    }
    if intake_body.is_none()
        && (trimmed == "新建案件" || trimmed == "立新案" || trimmed.starts_with("建一个新案"))
    {
        intake_body = Some(trimmed);
    }
    if let Some(rest) = intake_body {
        return Ok(UniversalInputPreview {
            intent: "new_case".into(),
            clean_title: if rest.is_empty() {
                "打开智能立案向导".into()
            } else {
                rest.chars().take(60).collect()
            },
            detail: rest.to_string(),
            matter_code: String::new(),
            matter_title: String::new(),
            confidence: "high".into(),
            due_date: String::new(),
            due_time: String::new(),
            node_kind: "内部任务".into(),
            event_category: "工作推进".into(),
            pin_today: false,
            sync_stage_summary: false,
            retrieval_hits: Vec::new(),
            candidate_matters: Vec::new(),
            summary_badge: "启动四轨智能立案解析 · 按回车直接打开新建案件面板".into(),
            deadline_preview: None,
        });
    }

    // 2. Strip optional explicit intent prefix
    let mut forced_intent: Option<&'static str> = None;
    let mut body = trimmed;
    for (prefixes, intent_id) in [
        (&["待办:", "待办：", "todo:"][..], "todo"),
        (&["排期:", "排期：", "节点:", "节点："][..], "schedule_node"),
        (&["动态:", "动态：", "记录:", "记录：", "沟通:", "沟通："][..], "process_event"),
        (&["算期限:", "算期限：", "绝限:", "绝限：", "期限:", "期限：", "计算期限:"][..], "deadline_calc"),
        (&["问:", "问：", "查:", "查：", "?", "？"][..], "ask_ai"),
    ] {
        for p in prefixes {
            if let Some(rest) = body.strip_prefix(p) {
                forced_intent = Some(intent_id);
                body = rest.trim();
                break;
            }
        }
        if forced_intent.is_some() {
            break;
        }
    }

    let today = today_date();
    let (due_date, due_time) = parse_natural_cn_datetime(body, today);

    let clues = extract_search_clues("", "", "", body, &[]);
    let candidate_matters = retrieve_candidate_matters(pepin, wb, &clues, body, "")?;

    let matcher = MatterMatcher::from_conn(pepin)?;
    let (direct_mc, _) = matcher.match_text(body);

    let (matter_code, confidence, retrieval_hits) = if !direct_mc.is_empty() {
        let hits = candidate_matters
            .iter()
            .find(|c| c.matter_code == direct_mc)
            .map(|c| c.hits.clone())
            .unwrap_or_default();
        (direct_mc, "high".to_string(), hits)
    } else if let Some(top) = candidate_matters.first() {
        if top.confidence == "high" || top.score >= 35 {
            (top.matter_code.clone(), top.confidence.clone(), top.hits.clone())
        } else {
            (
                default_matter_code.unwrap_or("").trim().to_string(),
                "low".to_string(),
                top.hits.clone(),
            )
        }
    } else {
        (
            default_matter_code.unwrap_or("").trim().to_string(),
            "low".to_string(),
            Vec::new(),
        )
    };

    let all_matters = crate::db::list_matters(pepin, today, None, None, false).unwrap_or_default();
    let matter_title = all_matters
        .iter()
        .find(|m| m.matter_code == matter_code)
        .map(|m| m.title.clone())
        .unwrap_or_default();

    // 2.5 Check inline deadline calculator
    if forced_intent == Some("deadline_calc") || (forced_intent.is_none() && (trimmed.ends_with('?') || trimmed.ends_with('？') || try_compute_inline_deadline(body, today).is_some())) {
        if let Some(calc) = try_compute_inline_deadline(trimmed, today).or_else(|| try_compute_inline_deadline(body, today)) {
            let final_due = calc.final_due_date.clone();
            let badge = format!("法定期限推算 · {} -> {}", calc.rule_label, final_due);
            return Ok(UniversalInputPreview {
                intent: "deadline_calc".into(),
                clean_title: calc.suggested_title.clone(),
                detail: calc.basis.clone(),
                matter_code,
                matter_title,
                confidence,
                due_date: final_due,
                due_time: String::new(),
                node_kind: calc.default_node_kind.clone(),
                event_category: "工作推进".into(),
                pin_today: false,
                sync_stage_summary: false,
                retrieval_hits,
                candidate_matters,
                summary_badge: badge,
                deadline_preview: Some(calc),
            });
        }
    }

    // 2.8 Check inline quick Q&A ("?" / "？" / "请问" / "问:")
    let is_question = forced_intent == Some("ask_ai")
        || trimmed.starts_with("请问")
        || ((trimmed.ends_with('?') || trimmed.ends_with('？')) && forced_intent.is_none());
    if is_question {
        return Ok(UniversalInputPreview {
            intent: "ask_ai".into(),
            clean_title: body.chars().take(60).collect(),
            detail: body.to_string(),
            matter_code: matter_code.clone(),
            matter_title,
            confidence,
            due_date,
            due_time,
            node_kind: "内部任务".into(),
            event_category: "工作推进".into(),
            pin_today: false,
            sync_stage_summary: false,
            retrieval_hits,
            candidate_matters,
            summary_badge: if matter_code.is_empty() {
                "全库即时问答 · 回车检索案件/节点并简明作答".into()
            } else {
                format!("全库即时问答（命中 {matter_code}）· 回车给出案卷依据答复")
            },
            deadline_preview: None,
        });
    }

    // 3. Classify intent cleanly if not forced
    let has_memo_signal = Regex::new(r"(刚和|刚与|已与|已和|刚才|电话沟通|微信沟通|已签字|已会签|已提交|已寄出|来电|告知我方|收到.*通知)")
        .map(|re| re.is_match(body))
        .unwrap_or(false)
        && !Regex::new(r"^(提醒|记得|明天|后天|下周)").map(|re| re.is_match(body)).unwrap_or(false);
    let has_formal_node_signal = Regex::new(r"(开庭|口头审理|口审|听证|举证期|答辩期|上诉期|缴费绝限|官方绝限|绝限)")
        .map(|re| re.is_match(body))
        .unwrap_or(false)
        || (!due_date.is_empty()
            && !matter_code.is_empty()
            && Regex::new(r"(提交|递交|答辩|汇报|出庭|质证|立案|公证)")
                .map(|re| re.is_match(body))
                .unwrap_or(false));

    let intent = if let Some(fi) = forced_intent {
        if (fi == "schedule_node" || fi == "process_event") && matter_code.is_empty() {
            "todo"
        } else {
            fi
        }
    } else if has_memo_signal && !matter_code.is_empty() {
        "process_event"
    } else if has_formal_node_signal && !matter_code.is_empty() {
        "schedule_node"
    } else {
        "todo"
    };

    let node_kind = if body.contains("开庭") || body.contains("口审") || body.contains("口头审理") || body.contains("听证") {
        "开庭/口审"
    } else if body.contains("绝限") || body.contains("答辩") || body.contains("举证") || body.contains("上诉") || body.contains("缴费") {
        "法定期限"
    } else if body.contains("汇报") || body.contains("客户") || body.contains("确认") {
        "客户汇报"
    } else {
        "内部任务"
    }
    .to_string();

    let event_category = if body.contains("法官") || body.contains("审查员") || body.contains("法院") {
        "官文/法院沟通"
    } else if body.contains("微信") || body.contains("电话") || body.contains("沟通") {
        "沟通记录"
    } else {
        "工作推进"
    }
    .to_string();

    let sync_stage_summary = intent == "process_event"
        && (body.contains("会签") || body.contains("决定") || body.contains("裁定") || body.contains("判决") || body.contains("开庭"));

    let clean_title: String = body.chars().take(60).collect();
    let pin_today = intent == "schedule_node" && due_date == today.format("%Y-%m-%d").to_string();

    let summary_badge = match intent {
        "schedule_node" => format!(
            "将入表为正式排期节点 · {} · {}{}",
            matter_code,
            node_kind,
            if due_date.is_empty() {
                ""
            } else {
                &due_date
            }
        ),
        "process_event" => format!("将沉淀为降噪工作动态 · {matter_code} · {event_category}"),
        _ => {
            if matter_code.is_empty() {
                "将记入今日随手待办".to_string()
            } else {
                format!("将记入今日随手待办（关联 {matter_code}）")
            }
        }
    };

    Ok(UniversalInputPreview {
        intent: intent.into(),
        clean_title,
        detail: if body.chars().count() > 60 {
            body.to_string()
        } else {
            String::new()
        },
        matter_code,
        matter_title,
        confidence,
        due_date,
        due_time,
        node_kind,
        event_category,
        pin_today,
        sync_stage_summary,
        retrieval_hits,
        candidate_matters,
        summary_badge,
        deadline_preview: None,
    })
}

pub async fn enrich_universal_input_async(
    config: AppConfig,
    raw_text: String,
    default_matter_code: Option<String>,
) -> Result<UniversalInputPreview> {
    let cfg_a = config.clone();
    let raw_a = raw_text.clone();
    let def_a = default_matter_code.clone();
    let mut base = tokio::task::spawn_blocking(move || -> Result<UniversalInputPreview> {
        let pepin = open_conn(&cfg_a.db_path)?;
        let wb = open_workbench_conn(&cfg_a.workbench_db_path).ok();
        preview_universal_input(&pepin, wb.as_ref(), &raw_a, def_a.as_deref())
    })
    .await??;

    if !config.is_ai_ready()
        || matches!(
            base.intent.as_str(),
            "court_sms" | "new_case" | "deadline_calc" | "ask_ai"
        )
        || raw_text.trim().is_empty()
    {
        return Ok(base);
    }

    let today_str = today_date().format("%Y-%m-%d").to_string();
    let cands_str = base
        .candidate_matters
        .iter()
        .map(|c| {
            let hits = c
                .hits
                .iter()
                .map(|h| format!("[{}:{}]", h.source, h.matched_clue))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "- {}: {} ({}) | 阶段:{} | 命中:{}",
                c.matter_code, c.matter_title, c.client_group, c.stage_summary, hits
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let prompt = format!(
        "请把用户一句话工作输入结构化（只返回 1 个 JSON 对象，无 Markdown 代码块）：
{{
  \"intent\": \"todo | schedule_node | process_event （琐事/提醒电话用 todo，正式期限或开庭排期用 schedule_node，已发生的电话沟通/进展纪要用 process_event）\",
  \"cleanTitle\": \"提炼后的简明标题（不超过28字）\",
  \"matterCode\": \"从下方候选列表选择最匹配的 matterCode；无关个人待办则留空\",
  \"dueDate\": \"YYYY-MM-DD（今天是 {today_str}），未明确日期则空字符串\",
  \"dueTime\": \"HH:MM，未指定时间则空字符串\",
  \"nodeKind\": \"法定期限 | 开庭/口审 | 客户汇报 | 内部任务\",
  \"eventCategory\": \"沟通记录 | 官文/法院沟通 | 工作推进\"
}}

用户输入: {}
全库检索候选案件:
{}",
        raw_text.trim(),
        if cands_str.is_empty() {
            "(无显式检索候选)".to_string()
        } else {
            cands_str
        }
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(18))
        .build()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是法律工作台助手，擅长将自然语言输入准确拆分为待办、排期或过程记录。"},
                {"role": "user", "content": prompt}
            ]),
            0.1,
            260,
        ))
        .send()
        .await;

    if let Ok(r) = resp {
        if r.status().is_success() {
            if let Ok(val) = crate::config::parse_json_response(r).await {
                let content = val["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .trim();
                let json_slice = content
                    .find('{')
                    .and_then(|s| content.rfind('}').map(|e| &content[s..=e]))
                    .unwrap_or(content);
                if let Ok(parsed) = serde_json::from_str::<Value>(json_slice) {
                    if let Some(i) = parsed["intent"].as_str() {
                        if matches!(i, "todo" | "schedule_node" | "process_event") {
                            base.intent = i.to_string();
                        }
                    }
                    if let Some(t) = parsed["cleanTitle"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.clean_title = t.to_string();
                    }
                    if let Some(mc) = parsed["matterCode"].as_str().map(str::trim) {
                        if mc.is_empty()
                            || base.candidate_matters.iter().any(|c| c.matter_code == mc)
                        {
                            base.matter_code = mc.to_string();
                            base.matter_title = base
                                .candidate_matters
                                .iter()
                                .find(|c| c.matter_code == mc)
                                .map(|c| c.matter_title.clone())
                                .unwrap_or_default();
                            if !mc.is_empty() {
                                base.confidence = "high".into();
                            }
                        }
                    }
                    if let Some(d) = parsed["dueDate"].as_str().and_then(parse_valid_ymd) {
                        base.due_date = d;
                    }
                    if let Some(tm) = parsed["dueTime"].as_str().map(str::trim).filter(|s| s.len() == 5) {
                        base.due_time = tm.to_string();
                    }
                    if let Some(nk) = parsed["nodeKind"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.node_kind = nk.to_string();
                    }
                    if let Some(ec) = parsed["eventCategory"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.event_category = ec.to_string();
                    }
                    if (base.intent == "schedule_node" || base.intent == "process_event")
                        && base.matter_code.is_empty()
                    {
                        base.intent = "todo".into();
                    }
                    base.summary_badge = format!("AI 已精炼 · {}", base.clean_title);
                }
            }
        }
    }

    Ok(base)
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

pub fn build_event_draft_heuristic(
    pepin: &Connection,
    wb: Option<&Connection>,
    input: &EventAiDraftInput,
    today: NaiveDate,
) -> Result<(EventAiDraftPreview, String)> {
    let raw = input.raw_text.trim();
    let all_matters = crate::db::list_matters(pepin, today, None, None, true).unwrap_or_default();

    let mut matter_code = input.matter_code.trim().to_string();
    if matter_code.is_empty() && !raw.is_empty() {
        let matcher = MatterMatcher::from_conn(pepin)?;
        let (mc, _) = matcher.match_text(raw);
        if !mc.is_empty() {
            matter_code = mc;
        } else {
            let clues = extract_search_clues("", "", "", raw, &[]);
            if let Ok(cands) = retrieve_candidate_matters(pepin, wb, &clues, raw, "") {
                if let Some(top) = cands.first() {
                    if top.score >= 25 {
                        matter_code = top.matter_code.clone();
                    }
                }
            }
        }
    }

    let matched_matter = all_matters.iter().find(|m| m.matter_code == matter_code);
    let matter_title = matched_matter.map(|m| m.title.clone()).unwrap_or_default();

    let first_file = input
        .file_paths
        .as_ref()
        .and_then(|v| v.first())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let file_snippet = if !first_file.is_empty() && Path::new(&first_file).is_file() {
        extract_doc_head_text(Path::new(&first_file))
    } else {
        String::new()
    };
    let file_name = if !first_file.is_empty() {
        Path::new(&first_file)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string()
    } else {
        String::new()
    };

    let combined_for_scan = format!("{raw} {file_name} {file_snippet}");
    let (parsed_date, _parsed_time) = parse_natural_cn_datetime(&combined_for_scan, today);
    let event_date = if raw.contains("前天") {
        (today - Duration::days(2)).format("%Y-%m-%d").to_string()
    } else if raw.contains("昨天") || raw.contains("昨日") {
        (today - Duration::days(1)).format("%Y-%m-%d").to_string()
    } else if !parsed_date.is_empty() && !raw.contains("前") && !raw.contains("之前") {
        parsed_date.clone()
    } else if let Some(explicit) = input.event_date.as_deref().and_then(parse_valid_ymd) {
        explicit
    } else {
        today.format("%Y-%m-%d").to_string()
    };

    let category = if contains_any(
        &combined_for_scan,
        &[
            "收到", "送达", "传票", "通知书", "裁定", "判决", "决定书", "受理", "电子送达",
            "签收", "邮寄送达", "转送",
        ],
    ) {
        "送达/官文"
    } else if contains_any(
        &combined_for_scan,
        &["开庭", "庭审", "口审", "听证", "询问", "质证", "笔录", "合议组"],
    ) {
        "庭审纪要"
    } else if contains_any(
        &combined_for_scan,
        &["客户", "委托人", "法务", "指示", "确认", "汇报", "和解底线", "同意"],
    ) {
        "客户指示"
    } else if contains_any(
        &combined_for_scan,
        &["提交", "递交", "寄出", "立案", "上传", "答辩状", "代理词", "陈述意见", "补正"],
    ) {
        "文书递交"
    } else if contains_any(
        &combined_for_scan,
        &["公证", "取证", "封存", "鉴定", "检测", "实验", "比对"],
    ) {
        "证据/鉴定"
    } else {
        "沟通记录"
    }
    .to_string();

    let importance = if matches!(category.as_str(), "送达/官文" | "庭审纪要")
        || contains_any(
            &combined_for_scan,
            &["绝限", "紧急", "撤诉", "和解", "中标", "胜诉", "驳回", "中止", "冻结"],
        ) {
        "key"
    } else {
        "normal"
    }
    .to_string();

    let cleaned_first_line = raw
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_start_matches(|c: char| matches!(c, '今' | '昨' | '前' | '天' | '刚' | '：' | ':' | '，' | ' '))
        .to_string();
    let title = if cleaned_first_line.is_empty() && !file_name.is_empty() {
        format!(
            "{}：{}",
            if category == "送达/官文" { "收到文书" } else { "案件记录" },
            Path::new(&file_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&file_name)
        )
        .chars()
        .take(36)
        .collect()
    } else if cleaned_first_line.chars().count() > 34 {
        let short: String = cleaned_first_line.chars().take(32).collect();
        format!("{short}…")
    } else if cleaned_first_line.is_empty() {
        "案件进展记录".to_string()
    } else {
        cleaned_first_line
    };

    let mut detail_lines = Vec::new();
    if !raw.is_empty() {
        detail_lines.push(format!("【事件记录】{raw}"));
    }
    if let Some(m) = matched_matter {
        let mut meta = vec![format!("{} {}", m.matter_code, m.title)];
        if !m.docket_no.trim().is_empty() {
            meta.push(format!("案号 {}", m.docket_no.trim()));
        }
        if !m.forum.trim().is_empty() {
            meta.push(format!("审理机关 {}", m.forum.trim()));
        }
        detail_lines.push(format!("【案件背景】{}", meta.join(" | ")));
    }
    if !file_name.is_empty() {
        detail_lines.push(format!("【关联文件】{file_name}"));
    }
    if !file_snippet.trim().is_empty() {
        let snip: String = file_snippet
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(180)
            .collect();
        detail_lines.push(format!("【文书摘要】{snip}"));
    }

    let mut suggested_due_date: Option<String> = None;
    let mut suggested_node_title: Option<String> = None;
    let mut suggested_todo_title: Option<String> = None;

    if let Some(calc) = try_compute_inline_deadline(raw, today) {
        suggested_due_date = Some(calc.final_due_date.clone());
        suggested_node_title = Some(calc.suggested_title);
    } else if !parsed_date.is_empty() && parsed_date >= today.format("%Y-%m-%d").to_string() {
        suggested_due_date = Some(parsed_date);
    } else if let Ok(re_days) = Regex::new(r"(\d{1,2})\s*[日天内前]") {
        if let Some(cap) = re_days.captures(raw) {
            if let Ok(days) = cap[1].parse::<i64>() {
                if (1..=60).contains(&days) {
                    if let Ok(base) = NaiveDate::parse_from_str(&event_date, "%Y-%m-%d") {
                        suggested_due_date = Some((base + Duration::days(days)).format("%Y-%m-%d").to_string());
                    }
                }
            }
        }
    }

    if suggested_node_title.is_none()
        && contains_any(raw, &["答辩", "举证", "起诉", "上诉", "回执", "缴费", "开庭", "口审", "听证"])
    {
        suggested_node_title = Some(format!("跟进：{title}"));
    } else if contains_any(raw, &["跟进", "回复", "提醒", "核实", "补交", "发送", "联系"]) {
        suggested_todo_title = Some(format!("跟进：{title}"));
    }

    let preview = EventAiDraftPreview {
        matter_code,
        matter_title,
        event_date,
        category,
        importance,
        title,
        detail: detail_lines.join("\n"),
        local_file_path: first_file,
        ai_used: false,
        suggested_todo_title,
        suggested_node_title,
        suggested_due_date,
    };

    let ctx_summary = if let Some(m) = matched_matter {
        format!(
            "案件: {} {} (客户:{}, 案号:{}, 审理机关:{}, 当前阶段:{})\n文件摘录: {}",
            m.matter_code,
            m.title,
            m.client_group,
            m.docket_no,
            m.forum,
            m.stage_summary,
            if file_snippet.is_empty() { "(无)" } else { &file_snippet }
        )
    } else {
        format!(
            "无匹配台账\n文件摘录: {}",
            if file_snippet.is_empty() { "(无)" } else { &file_snippet }
        )
    };

    Ok((preview, ctx_summary))
}

pub async fn enrich_event_draft_ai(
    config: AppConfig,
    input: EventAiDraftInput,
) -> Result<EventAiDraftPreview> {
    let cfg_db = config.clone();
    let input_clone = input.clone();
    let (mut base, ctx_summary) = tokio::task::spawn_blocking(move || -> Result<_> {
        let pepin = open_conn(&cfg_db.db_path)?;
        let wb = open_workbench_conn(&cfg_db.workbench_db_path).ok();
        build_event_draft_heuristic(&pepin, wb.as_ref(), &input_clone, today_date())
    })
    .await??;

    if !config.is_ai_ready() || (input.raw_text.trim().is_empty() && base.local_file_path.is_empty()) {
        return Ok(base);
    }

    let today_str = today_date().format("%Y-%m-%d").to_string();
    let prompt = format!(
        "请将律师输入的口语化案件动态补充润色为规范的办案过程事件记录，只返回 1 个 JSON 对象（勿带 Markdown 代码块），严禁编造未提供的案号/人名/判决结论：
{{
  \"eventDate\": \"YYYY-MM-DD（今天是 {today_str}；若未说明日期则用 {}）\",
  \"category\": \"送达/官文 | 庭审纪要 | 客户指示 | 文书递交 | 证据/鉴定 | 沟通记录\",
  \"importance\": \"key 或 normal（收到官方传票/裁定/判决/关键口审/重大客户指令用 key）\",
  \"title\": \"规范简明标题（不超过28字，包含核心动作与文书/事项对象）\",
  \"detail\": \"结构化详细记录（分段写清：时间与来源、核心内容要点、需注意的后续动作或期限线索）\",
  \"suggestedTodoTitle\": \"如需要轻跟进则填写简短待办标题，否则 null\",
  \"suggestedNodeTitle\": \"如涉及正式法定/庭审排期节点则填写标题，否则 null\",
  \"suggestedDueDate\": \"YYYY-MM-DD，若无明确未来截止日则 null\"
}}

案件上下文:
{ctx_summary}

用户输入:
{}
规则兜底建议: 类别={} 标题={}",
        base.event_date,
        if input.raw_text.trim().is_empty() { "(用户仅上传了文件)" } else { input.raw_text.trim() },
        base.category,
        base.title,
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是中国知产诉讼与专利法律办案助手，擅长将简短口述整理为结构化、规范化的案件大事记。"},
                {"role": "user", "content": prompt}
            ]),
            0.15,
            480,
        ))
        .send()
        .await;

    if let Ok(r) = resp {
        if r.status().is_success() {
            if let Ok(val) = crate::config::parse_json_response(r).await {
                let content = val["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .trim();
                let json_slice = content
                    .find('{')
                    .and_then(|s| content.rfind('}').map(|e| &content[s..=e]))
                    .unwrap_or(content);
                if let Ok(parsed) = serde_json::from_str::<Value>(json_slice) {
                    if let Some(d) = parsed["eventDate"].as_str().and_then(parse_valid_ymd) {
                        base.event_date = d;
                    }
                    if let Some(c) = parsed["category"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.category = c.to_string();
                    }
                    if let Some(imp) = parsed["importance"].as_str().map(str::trim) {
                        if imp == "key" || imp == "normal" {
                            base.importance = imp.to_string();
                        }
                    }
                    if let Some(t) = parsed["title"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.title = t.to_string();
                    }
                    if let Some(dt) = parsed["detail"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.detail = dt.to_string();
                    }
                    if let Some(todo) = parsed["suggestedTodoTitle"].as_str().map(str::trim) {
                        base.suggested_todo_title = if todo.is_empty() { None } else { Some(todo.to_string()) };
                    }
                    if let Some(node) = parsed["suggestedNodeTitle"].as_str().map(str::trim) {
                        base.suggested_node_title = if node.is_empty() { None } else { Some(node.to_string()) };
                    }
                    if let Some(due) = parsed["suggestedDueDate"].as_str().and_then(parse_valid_ymd) {
                        base.suggested_due_date = Some(due);
                    }
                    base.ai_used = true;
                }
            }
        }
    }

    Ok(base)
}

pub fn build_stage_summary_heuristic(
    pepin: &Connection,
    input: &StageSummaryAiInput,
    today: NaiveDate,
) -> Result<(StageSummaryAiPreview, String)> {
    let matter_code = input.matter_code.trim();
    if matter_code.is_empty() {
        anyhow::bail!("请指定案件编号 matterCode");
    }

    let matter_opt = crate::db::list_matters(pepin, today, None, None, true)
        .unwrap_or_default()
        .into_iter()
        .find(|m| m.matter_code == matter_code);

    let open_nodes = crate::db::list_nodes(
        pepin,
        today,
        Some(matter_code),
        None,
        None,
        true,
        false,
        None,
    )
    .unwrap_or_default();
    let recent_events = crate::db::list_events(pepin, Some(matter_code), 6).unwrap_or_default();

    let short_note = input.short_note.as_deref().map(str::trim).unwrap_or("");
    let existing_stage = input
        .current_stage
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            matter_opt
                .as_ref()
                .map(|m| m.stage_summary.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "推进中".to_string());

    let mut summary_parts = Vec::new();
    if !short_note.is_empty() {
        summary_parts.push(short_note.trim_end_matches(['。', '；', ';']).to_string());
    }
    if let Some(latest_ev) = recent_events.first() {
        let d_short = if latest_ev.event_date.len() >= 10 {
            &latest_ev.event_date[5..10]
        } else {
            &latest_ev.event_date
        };
        summary_parts.push(format!("{d_short} 已记录「{}」", latest_ev.title.trim()));
    }
    if let Some(next_node) = open_nodes.first() {
        let due_hint = if !next_node.due_date.trim().is_empty() {
            let d_short = if next_node.due_date.len() >= 10 {
                &next_node.due_date[5..10]
            } else {
                &next_node.due_date
            };
            format!("{d_short} 截止")
        } else if !next_node.window_label.trim().is_empty() {
            next_node.window_label.trim().to_string()
        } else {
            "待定".to_string()
        };
        summary_parts.push(format!("下一步：{}（{}）", next_node.title.trim(), due_hint));
    } else if let Some(m) = &matter_opt {
        if !m.health_status.trim().is_empty() {
            summary_parts.push(format!("当前状态：{}", m.health_status.trim()));
        }
    }

    let stage_summary = if summary_parts.is_empty() {
        existing_stage.clone()
    } else {
        format!("{}。", summary_parts.join("；"))
    };

    let suggested_next_step = open_nodes.first().map(|n| {
        if n.due_date.trim().is_empty() {
            n.title.trim().to_string()
        } else {
            format!("{}（{}）", n.title.trim(), n.due_date.trim())
        }
    });

    let referenced_count = open_nodes.len() + recent_events.len();

    let node_lines: Vec<String> = open_nodes
        .iter()
        .take(6)
        .map(|n| {
            format!(
                "- {} {} ({}, {})",
                n.node_code,
                n.title,
                if n.due_date.is_empty() { "待定" } else { &n.due_date },
                n.status
            )
        })
        .collect();
    let event_lines: Vec<String> = recent_events
        .iter()
        .take(6)
        .map(|e| format!("- {} [{}] {}", e.event_date, e.category, e.title))
        .collect();

    let nodes_joined = node_lines.join("\n");
    let events_joined = event_lines.join("\n");
    let ctx_summary = format!(
        "案件: {} {}\n原有阶段摘要: {}\n用户补充说明: {}\n在途节点:\n{}\n近期过程记录:\n{}",
        matter_code,
        matter_opt.as_ref().map(|m| m.title.as_str()).unwrap_or(""),
        existing_stage,
        if short_note.is_empty() { "(无)" } else { short_note },
        if nodes_joined.is_empty() { "(无)" } else { &nodes_joined },
        if events_joined.is_empty() { "(无)" } else { &events_joined },
    );

    Ok((
        StageSummaryAiPreview {
            current_stage: existing_stage,
            stage_summary,
            suggested_next_step,
            referenced_count,
            ai_used: false,
        },
        ctx_summary,
    ))
}

pub async fn enrich_stage_summary_ai(
    config: AppConfig,
    input: StageSummaryAiInput,
) -> Result<StageSummaryAiPreview> {
    let cfg_db = config.clone();
    let input_clone = input.clone();
    let (mut base, ctx_summary) = tokio::task::spawn_blocking(move || -> Result<_> {
        let pepin = open_conn(&cfg_db.db_path)?;
        build_stage_summary_heuristic(&pepin, &input_clone, today_date())
    })
    .await??;

    if !config.is_ai_ready() {
        return Ok(base);
    }

    let today_str = today_date().format("%Y-%m-%d").to_string();
    let prompt = format!(
        "今天是 {today_str}。请依据下方案件真实排期节点与过程记录，归纳 1-2 句克制、专业的「当前阶段摘要」，只返回 1 个 JSON 对象（勿带 Markdown 代码块）：
{{
  \"stageSummary\": \"1-2句凝练客观的阶段进展摘要（不超过90字，先述已发生关键节点/过程，再述当前待办/下一期限）\",
  \"suggestedNextStep\": \"当前最优先下一步动作（不超过32字，无则 null）\"
}}

{ctx_summary}"
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(18))
        .build()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是严谨的中国专利与知产诉讼律师助理，严格依据本地节点与过程记录汇总案件阶段摘要。"},
                {"role": "user", "content": prompt}
            ]),
            0.15,
            300,
        ))
        .send()
        .await;

    if let Ok(r) = resp {
        if r.status().is_success() {
            if let Ok(val) = crate::config::parse_json_response(r).await {
                let content = val["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .trim();
                let json_slice = content
                    .find('{')
                    .and_then(|s| content.rfind('}').map(|e| &content[s..=e]))
                    .unwrap_or(content);
                if let Ok(parsed) = serde_json::from_str::<Value>(json_slice) {
                    if let Some(s) = parsed["stageSummary"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.stage_summary = s.to_string();
                        base.ai_used = true;
                    }
                    if let Some(next) = parsed["suggestedNextStep"].as_str().map(str::trim) {
                        base.suggested_next_step = if next.is_empty() { None } else { Some(next.to_string()) };
                    }
                }
            }
        }
    }

    Ok(base)
}

pub fn build_journal_draft_heuristic(input: &JournalDraftAiInput) -> JournalDraftAiPreview {
    let date_str = if input.date.trim().is_empty() {
        today_date().format("%Y-%m-%d").to_string()
    } else {
        input.date.trim().to_string()
    };
    let kind_label = match input.kind.trim() {
        "morning" => "晨间计划",
        "weekly" => "本周工作汇总",
        _ => "晚间工作小结",
    };
    let title = format!("{date_str} {kind_label}");

    let completed: Vec<String> = input
        .completed_titles
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let events: Vec<String> = input
        .event_titles
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let pending: Vec<String> = input
        .pending_titles
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let short_note = input.short_note.as_deref().map(str::trim).unwrap_or("");

    let mut lines = vec![format!("### {title}")];
    if !short_note.is_empty() {
        lines.push(String::new());
        lines.push(format!("**工作备注**：{short_note}"));
    }
    if !completed.is_empty() {
        lines.push(String::new());
        lines.push("**已完成事项**：".to_string());
        for item in completed.iter().take(12) {
            lines.push(format!("- {item}"));
        }
    }
    if !events.is_empty() {
        lines.push(String::new());
        lines.push("**新增过程记录**：".to_string());
        for ev in events.iter().take(10) {
            lines.push(format!("- {ev}"));
        }
    }
    if !pending.is_empty() {
        lines.push(String::new());
        lines.push(if input.kind.trim() == "morning" {
            "**今日重点关注**：".to_string()
        } else {
            "**后续待办衔接**：".to_string()
        });
        for p in pending.iter().take(10) {
            lines.push(format!("- {p}"));
        }
    }
    if completed.is_empty() && events.is_empty() && pending.is_empty() && short_note.is_empty() {
        lines.push(String::new());
        lines.push("- 今日暂无已登记节点或过程记录，可先添加核心关注事项。".to_string());
    }

    let mut highlights: Vec<String> = completed.iter().take(3).map(|t| format!("完成：{t}")).collect();
    highlights.extend(events.iter().take(3).map(|t| format!("记录：{t}")));
    let next_focus: Vec<String> = pending.iter().take(4).cloned().collect();

    JournalDraftAiPreview {
        title,
        draft_markdown: lines.join("\n"),
        highlights,
        next_focus,
        ai_used: false,
    }
}

pub async fn enrich_journal_draft_ai(
    config: AppConfig,
    input: JournalDraftAiInput,
) -> Result<JournalDraftAiPreview> {
    let mut base = build_journal_draft_heuristic(&input);
    if !config.is_ai_ready() {
        return Ok(base);
    }

    let kind_cn = match input.kind.trim() {
        "morning" => "晨间工作计划",
        "weekly" => "周度工作总结",
        _ => "晚间工作小结",
    };
    let prompt = format!(
        "请将以下今日办案事实整理为一份克制、简洁的「{kind_cn}」草稿（日期：{}），只返回 1 个 JSON 对象（勿带 Markdown 代码块），严禁编造未出现的案号或事项：
{{
  \"title\": \"简明标题\",
  \"draftMarkdown\": \"Markdown 格式纯中文工作日志（分点清晰，无空洞抒情）\",
  \"highlights\": [\"要点1\", \"要点2\"],
  \"nextFocus\": [\"下一步重点1\", \"下一步重点2\"]
}}

已完成事项: {:?}
新增过程记录: {:?}
待跟进事项: {:?}
补充备注: {}",
        base.title,
        input.completed_titles,
        input.event_titles,
        input.pending_titles,
        input.short_note.as_deref().unwrap_or("(无)")
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(18))
        .build()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是中国知产诉讼律师助理，擅长用平实、条理清晰的中文撰写日常办案日志与工作汇报草稿。"},
                {"role": "user", "content": prompt}
            ]),
            0.2,
            520,
        ))
        .send()
        .await;

    if let Ok(r) = resp {
        if r.status().is_success() {
            if let Ok(val) = crate::config::parse_json_response(r).await {
                let content = val["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .trim();
                let json_slice = content
                    .find('{')
                    .and_then(|s| content.rfind('}').map(|e| &content[s..=e]))
                    .unwrap_or(content);
                if let Ok(parsed) = serde_json::from_str::<Value>(json_slice) {
                    if let Some(t) = parsed["title"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.title = t.to_string();
                    }
                    if let Some(md) = parsed["draftMarkdown"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.draft_markdown = md.to_string();
                        base.ai_used = true;
                    }
                    if let Some(arr) = parsed["highlights"].as_array() {
                        let list: Vec<String> = arr
                            .iter()
                            .filter_map(|v| v.as_str().map(str::trim))
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                        if !list.is_empty() {
                            base.highlights = list;
                        }
                    }
                    if let Some(arr) = parsed["nextFocus"].as_array() {
                        let list: Vec<String> = arr
                            .iter()
                            .filter_map(|v| v.as_str().map(str::trim))
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                        if !list.is_empty() {
                            base.next_focus = list;
                        }
                    }
                }
            }
        }
    }

    Ok(base)
}

pub async fn answer_quick_query_async(
    config: AppConfig,
    query: String,
    default_matter_code: Option<String>,
) -> Result<QuickQueryAnswer> {
    let trimmed = query
        .trim()
        .trim_start_matches(['问', '查', ':', '：', '?', '？'])
        .trim()
        .to_string();
    if trimmed.is_empty() {
        anyhow::bail!("请输入要检索或询问的案件问题");
    }

    let cfg_db = config.clone();
    let q_clone = trimmed.clone();
    let def_clone = default_matter_code.clone();
    let (candidates, context_block, fallback_answer) =
        tokio::task::spawn_blocking(move || -> Result<_> {
            let pepin = open_conn(&cfg_db.db_path)?;
            let wb = open_workbench_conn(&cfg_db.workbench_db_path).ok();
            let today = today_date();

            let clues = extract_search_clues("", "", "", &q_clone, &[]);
            let mut candidates =
                retrieve_candidate_matters(&pepin, wb.as_ref(), &clues, &q_clone, "")
                    .unwrap_or_default();

            let all_matters = crate::db::list_matters(&pepin, today, None, None, false)
                .unwrap_or_default();
            if candidates.is_empty() {
                if let Some(mc) = def_clone.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if let Some(m) = all_matters.iter().find(|m| m.matter_code == mc) {
                        candidates.push(PocketCandidateMatter {
                            matter_code: m.matter_code.clone(),
                            matter_title: m.title.clone(),
                            client_group: m.client_group.clone(),
                            stage_summary: m.stage_summary.clone(),
                            score: 20,
                            confidence: "medium".into(),
                            hits: Vec::new(),
                        });
                    }
                }
            }

            let mut blocks = Vec::new();
            let mut summary_parts = Vec::new();
            for c in candidates.iter().take(3) {
                let m = all_matters.iter().find(|m| m.matter_code == c.matter_code);
                let open_nodes: Vec<_> = crate::db::list_nodes(
                    &pepin,
                    today,
                    Some(&c.matter_code),
                    None,
                    None,
                    true,
                    false,
                    None,
                )
                .unwrap_or_default()
                .into_iter()
                .take(5)
                .collect();
                let events = crate::db::list_events(&pepin, Some(&c.matter_code), 4)
                    .unwrap_or_default();

                let nodes_str = if open_nodes.is_empty() {
                    "暂无待办节点".into()
                } else {
                    open_nodes
                        .iter()
                        .map(|n| {
                            format!(
                                "{} {} ({})",
                                n.node_code,
                                n.title,
                                if n.due_date.is_empty() { "待定" } else { &n.due_date }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("；")
                };
                let events_str = if events.is_empty() {
                    "暂无近期动态".into()
                } else {
                    events
                        .iter()
                        .map(|e| format!("{} {}", e.event_date, e.title))
                        .collect::<Vec<_>>()
                        .join("；")
                };
                let docket = m.map(|x| x.docket_no.as_str()).unwrap_or("");
                let patent = m.map(|x| x.patent_no.as_str()).unwrap_or("");
                let forum = m.map(|x| x.forum.as_str()).unwrap_or("");

                blocks.push(format!(
                    "[{} {}] 客户:{} | 案号:{} | 专利号:{} | 机关:{}\n现状:{}\n未闭环节点:{}\n近期动态:{}",
                    c.matter_code,
                    c.matter_title,
                    c.client_group,
                    docket,
                    patent,
                    forum,
                    c.stage_summary,
                    nodes_str,
                    events_str
                ));
                summary_parts.push(format!(
                    "**{} {}**：{}\n• 待办节点：{}\n• 近期动态：{}",
                    c.matter_code,
                    c.matter_title,
                    if c.stage_summary.is_empty() { "推进中" } else { &c.stage_summary },
                    nodes_str,
                    events_str
                ));
            }

            let fallback = if summary_parts.is_empty() {
                format!("未在在办案件、排期节点或沟通动态中命中「{q_clone}」的直接记录，可尝试输入案号/专利号/客户简称，或按 ⌘J 打开 AI 助手深度检索。")
            } else {
                summary_parts.join("\n\n")
            };
            Ok((candidates, blocks.join("\n\n"), fallback))
        })
        .await??;

    if !config.is_ai_ready() || context_block.trim().is_empty() {
        return Ok(QuickQueryAnswer {
            query: trimmed,
            answer: fallback_answer,
            related_matters: candidates,
            ai_used: false,
        });
    }

    let today_str = today_date().format("%Y-%m-%d").to_string();
    let prompt = format!(
        "今天是 {today_str}。请仅依据下列真实案卷记录回答律师问题，严禁编造未出现的案号、日期或裁定。\n问题：{trimmed}\n\n案卷检索上下文：\n{context_block}\n\n请用中文分点作答，总字数控制在 220 字以内，先给结论再列具体日期与节点代码。"
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(18))
        .build()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是严谨的中国专利与知产诉讼助理，严格依据本地台账实录作答。"},
                {"role": "user", "content": prompt}
            ]),
            0.1,
            360,
        ))
        .send()
        .await;

    if let Ok(r) = resp {
        if r.status().is_success() {
            if let Ok(val) = crate::config::parse_json_response(r).await {
                if let Some(txt) = val["choices"][0]["message"]["content"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Ok(QuickQueryAnswer {
                        query: trimmed,
                        answer: txt.to_string(),
                        related_matters: candidates,
                        ai_used: true,
                    });
                }
            }
        }
    }

    Ok(QuickQueryAnswer {
        query: trimmed,
        answer: fallback_answer,
        related_matters: candidates,
        ai_used: false,
    })
}

pub fn submit_universal_input(
    pepin: &Connection,
    wb: &Connection,
    input: UniversalSubmitInput,
) -> Result<UniversalSubmitResult> {
    let today = today_date();
    let title = input.title.trim();
    if title.is_empty() {
        anyhow::bail!("请输入内容后再提交");
    }

    let intent = input.intent.trim();
    let matter_code = input.matter_code.trim().to_string();

    if intent == "schedule_node" && !matter_code.is_empty() {
        let mut target_matters = vec![matter_code.clone()];
        for sib in &input.sibling_matter_codes {
            let s = sib.trim();
            if !s.is_empty() && !target_matters.contains(&s.to_string()) {
                target_matters.push(s.to_string());
            }
        }
        let template = CreateNodeInput {
            matter_code: matter_code.clone(),
            title: title.to_string(),
            node_kind: Some(if input.node_kind.trim().is_empty() {
                "内部任务".into()
            } else {
                input.node_kind.trim().to_string()
            }),
            date_certainty: Some(if input.due_date.trim().is_empty() {
                "待通知".into()
            } else {
                "正式日期".into()
            }),
            due_date: if input.due_date.trim().is_empty() {
                None
            } else {
                Some(input.due_date.trim().to_string())
            },
            due_time: if input.due_time.trim().is_empty() {
                None
            } else {
                Some(input.due_time.trim().to_string())
            },
            next_action: if input.detail.trim().is_empty() {
                None
            } else {
                Some(input.detail.trim().to_string())
            },
            status: Some(if input.due_date.trim().is_empty() {
                "待通知".into()
            } else {
                "未开始".into()
            }),
            review_status: Some(if input.due_date.trim().is_empty() {
                "🔍 待人工核对".into()
            } else {
                "✅ 已核对".into()
            }),
            ..Default::default()
        };

        let created = if target_matters.len() > 1 {
            create_nodes_batch(
                pepin,
                today,
                CreateNodeBatchInput {
                    matter_codes: target_matters,
                    template,
                },
            )?
        } else {
            vec![create_node(pepin, today, template)?]
        };

        let codes: Vec<String> = created.iter().map(|n| n.node_code.clone()).collect();
        if input.pin_today {
            if let Some(first_code) = codes.first() {
                let _ = toggle_daily_pin(
                    wb,
                    pepin,
                    &today.format("%Y-%m-%d").to_string(),
                    first_code,
                );
            }
        }
        return Ok(UniversalSubmitResult {
            kind: "schedule_node".into(),
            created_todo_id: None,
            created_node_codes: codes.clone(),
            created_event_id: None,
            matter_code,
            summary: format!("已建入排期节点 {}", codes.join(" / ")),
        });
    }

    if intent == "process_event" && !matter_code.is_empty() {
        let mut target_matters = vec![matter_code.clone()];
        for sib in &input.sibling_matter_codes {
            let trimmed = sib.trim();
            if !trimmed.is_empty() && !target_matters.iter().any(|x| x == trimmed) {
                target_matters.push(trimmed.to_string());
            }
        }
        let clean_detail = crate::agent::tools::sanitize_human_legal_note(input.detail.trim());
        let category_str = if input.event_category.trim().is_empty() {
            "沟通记录".to_string()
        } else {
            input.event_category.trim().to_string()
        };
        let mut first_ev_id: Option<i64> = None;
        for mc in &target_matters {
            let ev = create_event(
                pepin,
                today,
                CreateEventInput {
                    matter_code: mc.clone(),
                    event_date: None,
                    category: Some(category_str.clone()),
                    title: title.to_string(),
                    detail: if clean_detail.is_empty() {
                        None
                    } else {
                        Some(clean_detail.clone())
                    },
                    source_channel: Some("casy-pocket".into()),
                    importance: Some("normal".into()),
                    ..Default::default()
                },
            )?;
            if first_ev_id.is_none() {
                first_ev_id = Some(ev.id);
            }
            if input.sync_stage_summary {
                let summary_txt = format!("{}：{title}", today.format("%m/%d"));
                let _ = update_matter(
                    pepin,
                    today,
                    mc,
                    UpdateMatterInput {
                        stage_summary: Some(summary_txt),
                        ..Default::default()
                    },
                );
            }
        }
        return Ok(UniversalSubmitResult {
            kind: "process_event".into(),
            created_todo_id: None,
            created_node_codes: Vec::new(),
            created_event_id: first_ev_id,
            matter_code: matter_code.clone(),
            summary: if target_matters.len() > 1 {
                format!("已同步记入 {} 沟通动态", target_matters.join(" / "))
            } else {
                format!("已记入 {matter_code} 沟通动态")
            },
        });
    }

    // Default: fast lightweight QuickTodo
    let todo = create_quick_todo(wb, title, &matter_code, input.due_date.trim())?;
    Ok(UniversalSubmitResult {
        kind: "todo".into(),
        created_todo_id: Some(todo.id),
        created_node_codes: Vec::new(),
        created_event_id: None,
        matter_code,
        summary: format!("已收录随手待办：{}", todo.title),
    })
}

pub fn execute_pocket_plan_with_connections(
    pepin: &Connection,
    wb: &Connection,
    rules: &PocketRuleConfig,
    commits: &[PocketCommitItem],
) -> Result<PocketCommitResult> {
    if commits.is_empty() {
        anyhow::bail!("请至少选择一份待归位文件");
    }
    let batch_id = format!("pkt-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let today = today_date();
    let now = now_iso();
    let all_matters = crate::db::list_matters(pepin, today, None, None, true).unwrap_or_default();

    let mut moved_count = 0usize;
    let mut copied_count = 0usize;
    let mut indexed_count = 0usize;
    let mut final_paths = Vec::new();
    let mut errors = Vec::new();
    let mut completable_nodes: Vec<CompletableNodeHint> = Vec::new();
    let mut seen_hints: HashSet<String> = HashSet::new();
    let mut created_event_ids: Vec<i64> = Vec::new();

    for c in commits {
        let src = Path::new(c.original_path.trim());
        if !src.exists() || !src.is_file() {
            errors.push(format!("源文件不存在：{}", c.original_path));
            continue;
        }
        let size = fs::metadata(src).map(|m| m.len() as i64).unwrap_or(0);
        let sha = file_sha256_bounded(src, size);
        let ext = src
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        let safe_stage = clamp_canonical_stage(&c.stage_folder);
        let valid_date = parse_valid_ymd(&c.doc_date).unwrap_or_default();
        let matched_matter = all_matters.iter().find(|m| m.matter_code == c.matter_code);

        let final_path = if c.action_mode == "index_only" {
            indexed_count += 1;
            src.to_string_lossy().to_string()
        } else {
            let dest_dir = render_destination_folder(rules, matched_matter, &safe_stage);
            if let Err(e) = fs::create_dir_all(&dest_dir) {
                errors.push(format!("创建目标目录失败：{} ({e})", dest_dir.display()));
                continue;
            }
            let stem = render_file_stem(
                rules,
                &c.matter_code,
                &c.party_role,
                &c.evidence_no,
                &c.canonical_title,
                &valid_date,
            );
            let (target, same_hash_exists) = resolve_noclobber_path(&dest_dir, &stem, &ext, &sha);
            if !same_hash_exists {
                if let Err(e) = fs::copy(src, &target) {
                    errors.push(format!("复制文件失败：{} -> {} ({e})", src.display(), target.display()));
                    continue;
                }
                // Verify target byte length & sha before optional source removal
                let copied_len = fs::metadata(&target).map(|m| m.len() as i64).unwrap_or(-1);
                if copied_len != size {
                    let _ = fs::remove_file(&target);
                    errors.push(format!("复制完整性校验失败：{}", target.display()));
                    continue;
                }
            }
            if c.action_mode == "move" && src != target {
                if let Err(e) = fs::remove_file(src) {
                    errors.push(format!("已安全复制到目标，但移除原文件失败：{e}"));
                } else {
                    moved_count += 1;
                }
            } else {
                copied_count += 1;
            }
            target.to_string_lossy().to_string()
        };

        let created_event_id: Option<i64> =
            if !c.matter_code.trim().is_empty() && c.record_event.unwrap_or(true) {
                let category = match safe_stage.as_str() {
                    "01 官方文书" => "送达/官文",
                    "02 我方与对方文书" => "文书递交",
                    "03 证据材料" => "证据归档",
                    "04 检测与技术分析" => "证据/鉴定",
                    "05 沟通与底稿" => "沟通记录",
                    _ => "文书归档",
                }
                .to_string();
                let is_key_doc = safe_stage == "01 官方文书"
                    || contains_any(
                        &c.canonical_title,
                        &["传票", "裁定", "判决", "决定", "受理通知", "口头审理", "听证", "应诉通知"],
                    );
                let clean_doc_title = if c.canonical_title.trim().is_empty() {
                    Path::new(&final_path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("案件文件")
                        .to_string()
                } else {
                    c.canonical_title.trim().to_string()
                };
                let event_title = if safe_stage == "01 官方文书" {
                    format!("收到官方文书：{clean_doc_title}")
                } else {
                    format!("归档案件材料：{clean_doc_title}")
                };
                let mut detail_parts = vec![format!("归档阶段：{safe_stage}")];
                if !c.party_role.trim().is_empty() {
                    detail_parts.push(format!("主体/角色：{}", c.party_role.trim()));
                }
                if !c.evidence_no.trim().is_empty() {
                    detail_parts.push(format!("编号/文号：{}", c.evidence_no.trim()));
                }
                if let Some(note) = c.event_note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    detail_parts.push(format!("补充说明：{note}"));
                }
                if !c.evidence_quote.trim().is_empty() {
                    detail_parts.push(format!("文书摘要：{}", c.evidence_quote.trim()));
                }
                match create_event(
                    pepin,
                    today,
                    CreateEventInput {
                        matter_code: c.matter_code.trim().to_string(),
                        node_id: None,
                        event_date: if valid_date.is_empty() {
                            None
                        } else {
                            Some(valid_date.clone())
                        },
                        category: Some(category),
                        title: event_title,
                        detail: Some(detail_parts.join("\n")),
                        source_channel: Some("omni-pocket".into()),
                        importance: Some(if is_key_doc { "key".into() } else { "normal".into() }),
                        local_file_path: Some(final_path.clone()),
                    },
                ) {
                    Ok(ev) => {
                        created_event_ids.push(ev.id);
                        Some(ev.id)
                    }
                    Err(_) => None,
                }
            } else {
                None
            };

        let _ = wb.execute(
            "INSERT INTO pocket_operations (
                batch_id, action_mode, original_path, final_path, sha256,
                matter_code, stage_folder, evidence_quote, created_event_id, undone, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10)",
            params![
                batch_id,
                c.action_mode,
                c.original_path,
                final_path,
                sha,
                c.matter_code,
                safe_stage,
                c.evidence_quote,
                created_event_id,
                now
            ],
        );

        let _ = register_external_files(
            wb,
            Some(pepin),
            &[final_path.clone()],
            &c.matter_code,
            Some(&safe_stage),
        );

        // Enrich dossier entry metadata directly
        if let Ok(entries) = list_dossier_entries(wb, None, None, None, None, None, None) {
            if let Some(entry) = entries.into_iter().find(|e| e.full_path == final_path) {
                let _ = dossier::update_dossier_entry(
                    wb,
                    Some(pepin),
                    entry.id,
                    dossier::UpdateDossierInput {
                        matter_code: Some(c.matter_code.clone()),
                        stage_folder: Some(safe_stage.clone()),
                        party_role: if c.party_role.trim().is_empty() {
                            None
                        } else {
                            Some(c.party_role.trim().to_string())
                        },
                        evidence_no: if c.evidence_no.trim().is_empty() {
                            None
                        } else {
                            Some(c.evidence_no.trim().to_string())
                        },
                        doc_date: if valid_date.is_empty() {
                            None
                        } else {
                            Some(valid_date.clone())
                        },
                        notes: if c.evidence_quote.trim().is_empty() {
                            None
                        } else {
                            Some(format!("大口袋依据：{}", c.evidence_quote.trim()))
                        },
                        ..Default::default()
                    },
                );
            }
        }

        for hint in find_completable_nodes(pepin, &c.matter_code, &c.canonical_title, &safe_stage) {
            if seen_hints.insert(hint.node_code.clone()) {
                completable_nodes.push(hint);
            }
        }

        final_paths.push(final_path);
    }

    Ok(PocketCommitResult {
        batch_id,
        committed_count: final_paths.len(),
        moved_count,
        copied_count,
        indexed_count,
        primary_final_path: final_paths.first().cloned(),
        primary_matter_code: commits
            .first()
            .map(|c| c.matter_code.trim().to_string())
            .filter(|s| !s.is_empty()),
        final_paths,
        errors,
        completable_nodes,
        created_event_ids,
    })
}

pub fn undo_pocket_batch(
    wb: &Connection,
    pepin: Option<&Connection>,
    batch_id: &str,
) -> Result<PocketUndoResult> {
    let mut stmt = wb.prepare(
        "SELECT id, action_mode, original_path, final_path, created_event_id, undone
         FROM pocket_operations
         WHERE batch_id = ?1
         ORDER BY id DESC",
    )?;
    let rows = stmt
        .query_map(params![batch_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, i64>(5)? != 0,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut restored_count = 0usize;
    let mut warnings = Vec::new();

    for (id, mode, orig, fin, created_event_id, already_undone) in rows {
        if already_undone {
            continue;
        }
        let orig_p = Path::new(&orig);
        let fin_p = Path::new(&fin);

        if mode == "move" && fin != orig {
            if fin_p.exists() && !orig_p.exists() {
                if let Some(par) = orig_p.parent() {
                    let _ = fs::create_dir_all(par);
                }
                match fs::copy(fin_p, orig_p) {
                    Ok(_) => {
                        let _ = fs::remove_file(fin_p);
                        let _ = wb.execute(
                            "UPDATE dossier_entries SET full_path = ?1 WHERE full_path = ?2",
                            params![orig, fin],
                        );
                        restored_count += 1;
                    }
                    Err(e) => warnings.push(format!("还原移动失败（{fin}）：{e}")),
                }
            } else {
                warnings.push(format!("无法还原路径（目标缺失或原位置已存在）：{orig}"));
            }
        } else if mode == "copy" && fin != orig {
            if fin_p.exists() {
                let _ = fs::remove_file(fin_p);
            }
            let _ = wb.execute("DELETE FROM dossier_entries WHERE full_path = ?1", params![fin]);
            restored_count += 1;
        } else {
            let _ = wb.execute("DELETE FROM dossier_entries WHERE full_path = ?1", params![fin]);
            restored_count += 1;
        }

        if let (Some(eid), Some(pepin_conn)) = (created_event_id, pepin) {
            let _ = crate::db::delete_event(pepin_conn, eid);
        }

        let _ = wb.execute(
            "UPDATE pocket_operations SET undone = 1 WHERE id = ?1",
            params![id],
        );
    }

    Ok(PocketUndoResult {
        batch_id: batch_id.to_string(),
        restored_count,
        warnings,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedTaskDraft {
    pub title: String,
    pub matter_codes: Vec<String>,
    pub node_kind: String,
    pub date_certainty: String,
    pub start_date: String,
    pub due_date: String,
    pub window_label: String,
    pub status: String,
    pub next_action: String,
    pub source_ref: String,
}

fn english_month_number(raw: &str) -> Option<u32> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "january" | "jan" => Some(1),
        "february" | "feb" => Some(2),
        "march" | "mar" => Some(3),
        "april" | "apr" => Some(4),
        "may" => Some(5),
        "june" | "jun" => Some(6),
        "july" | "jul" => Some(7),
        "august" | "aug" => Some(8),
        "september" | "sept" | "sep" => Some(9),
        "october" | "oct" => Some(10),
        "november" | "nov" => Some(11),
        "december" | "dec" => Some(12),
        _ => None,
    }
}

fn add_working_days(base: NaiveDate, working_days: i64) -> NaiveDate {
    let mut d = base;
    let mut added = 0i64;
    while added < working_days {
        d += Duration::days(1);
        let wd = d.weekday().num_days_from_monday();
        if wd < 5 {
            added += 1;
        }
    }
    d
}

fn push_unique_date(found: &mut Vec<(String, String)>, ymd: String, raw_hint: String) {
    if !ymd.is_empty() && !found.iter().any(|(d, _)| d == &ymd) {
        found.push((ymd, raw_hint));
    }
}

fn extract_all_dates_in_segment(segment: &str, today: NaiveDate) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();

    if let Ok(re_iso) = Regex::new(r"\b(20\d{2})[-/](\d{1,2})[-/](\d{1,2})\b") {
        for cap in re_iso.captures_iter(segment) {
            if let (Ok(y), Ok(m), Ok(d)) = (
                cap[1].parse::<i32>(),
                cap[2].parse::<u32>(),
                cap[3].parse::<u32>(),
            ) {
                if let Some(nd) = NaiveDate::from_ymd_opt(y, m, d) {
                    push_unique_date(&mut found, nd.format("%Y-%m-%d").to_string(), cap[0].to_string());
                }
            }
        }
    }

    if let Ok(re_en) = Regex::new(
        r"(?i)\b(January|Jan|February|Feb|March|Mar|April|Apr|May|June|Jun|July|Jul|August|Aug|September|Sept|Sep|October|Oct|November|Nov|December|Dec)\.?\s+(\d{1,2})(?:st|nd|rd|th)?(?:\s*,?\s*(20\d{2}))?\b",
    ) {
        for cap in re_en.captures_iter(segment) {
            if let (Some(m), Ok(d)) = (
                english_month_number(&cap[1]),
                cap[2].parse::<u32>(),
            ) {
                let explicit_y = cap.get(3).and_then(|g| g.as_str().parse::<i32>().ok());
                let y = explicit_y.unwrap_or_else(|| {
                    if let Some(cand) = NaiveDate::from_ymd_opt(today.year(), m, d) {
                        if (today - cand).num_days() > 60 {
                            today.year() + 1
                        } else {
                            today.year()
                        }
                    } else {
                        today.year()
                    }
                });
                if let Some(nd) = NaiveDate::from_ymd_opt(y, m, d) {
                    push_unique_date(&mut found, nd.format("%Y-%m-%d").to_string(), cap[0].to_string());
                }
            }
        }
    }

    if let Ok(re_cn) = Regex::new(r"(?:(20\d{2})\s*年\s*)?(\d{1,2})\s*月\s*(\d{1,2})\s*日?") {
        for cap in re_cn.captures_iter(segment) {
            if let (Ok(m), Ok(d)) = (cap[2].parse::<u32>(), cap[3].parse::<u32>()) {
                let y = cap
                    .get(1)
                    .and_then(|g| g.as_str().parse::<i32>().ok())
                    .unwrap_or_else(|| {
                        if m + 2 < today.month() {
                            today.year() + 1
                        } else {
                            today.year()
                        }
                    });
                if let Some(nd) = NaiveDate::from_ymd_opt(y, m, d) {
                    push_unique_date(&mut found, nd.format("%Y-%m-%d").to_string(), cap[0].to_string());
                }
            }
        }
    }

    if found.is_empty() {
        if let Ok(re_wkdays) = Regex::new(r"(?i)(?:within|in)\s+(\d{1,2})\s+(?:working|business)\s+days?|(\d{1,2})\s*个?工作日内") {
            for cap in re_wkdays.captures_iter(segment) {
                let n_opt = cap
                    .get(1)
                    .or_else(|| cap.get(2))
                    .and_then(|g| g.as_str().parse::<i64>().ok());
                if let Some(n) = n_opt {
                    if n > 0 && n <= 45 {
                        let target = add_working_days(today, n);
                        push_unique_date(&mut found, target.format("%Y-%m-%d").to_string(), cap[0].to_string());
                    }
                }
            }
        }
    }

    if found.is_empty() {
        let (cn_d, _) = parse_natural_cn_datetime(segment, today);
        if !cn_d.is_empty() {
            push_unique_date(&mut found, cn_d, "自然日期".into());
        }
    }

    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn match_matter_codes_in_text(
    matters: &[Matter],
    segment: &str,
    global_text: &str,
    default_codes: &[String],
) -> Vec<String> {
    let seg_lower = segment.to_ascii_lowercase();
    let glob_lower = global_text.to_ascii_lowercase();

    let find_in_haystack = |haystack_raw: &str, haystack_lower: &str| -> Vec<String> {
        let mut matched: Vec<String> = Vec::new();
        for m in matters {
            let code_lower = m.matter_code.to_ascii_lowercase();
            let hit_code = !code_lower.is_empty() && haystack_lower.contains(&code_lower);
            let suffix_hit = m
                .matter_code
                .rsplit('-')
                .next()
                .filter(|s| s.len() >= 3 && s.chars().all(|c| c.is_ascii_digit()))
                .map(|digits| {
                    Regex::new(&format!(r"\b{digits}\b"))
                        .map(|re| re.is_match(haystack_raw))
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            let docket_hit = !m.docket_no.trim().is_empty()
                && haystack_raw.contains(m.docket_no.trim());
            let patent_hit = !m.patent_no.trim().is_empty()
                && haystack_lower.contains(&m.patent_no.trim().to_ascii_lowercase());
            let client_hit = m.client_group.trim().len() >= 2
                && haystack_lower.contains(&m.client_group.trim().to_ascii_lowercase());
            if hit_code || suffix_hit || docket_hit || patent_hit {
                if !matched.contains(&m.matter_code) {
                    matched.push(m.matter_code.clone());
                }
            } else if client_hit && matched.is_empty() {
                if !matched.contains(&m.matter_code) {
                    matched.push(m.matter_code.clone());
                }
            }
        }
        matched
    };

    let seg_hits = find_in_haystack(segment, &seg_lower);
    if !seg_hits.is_empty() {
        return seg_hits;
    }
    let glob_hits = find_in_haystack(global_text, &glob_lower);
    if !glob_hits.is_empty() {
        return glob_hits;
    }
    default_codes
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn split_multi_task_blocks(text: &str) -> Vec<(String, String)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return vec![];
    }

    let re_roman = Regex::new(
        r"^(I{1,3}|IV|V|VI{0,3}|IX|X)\s*[.、)]\s+(.+)$",
    )
    .ok();
    let re_cn = Regex::new(r"^(?:[一二三四五六七八九十]+、|（[一二三四五六七八九十]+）)\s*(.+)$").ok();
    let re_num = Regex::new(r"^(\d{1,2})\s*[.、)]\s+(.+)$").ok();
    let re_bullet = Regex::new(r"^[-*•·]\s+(.+)$").ok();

    let mut sections: Vec<(String, Vec<String>)> = Vec::new();

    for raw_line in trimmed.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let lower_line = line.to_ascii_lowercase();
        if lower_line.starts_with("best regards") || lower_line.starts_with("sincerely") || line == "--" {
            break;
        }
        let heading = re_roman
            .as_ref()
            .and_then(|re| re.captures(line).and_then(|c| c.get(2).map(|m| m.as_str().trim().to_string())))
            .or_else(|| {
                re_cn
                    .as_ref()
                    .and_then(|re| re.captures(line).and_then(|c| c.get(1).map(|m| m.as_str().trim().to_string())))
            })
            .or_else(|| {
                re_num
                    .as_ref()
                    .and_then(|re| re.captures(line).and_then(|c| c.get(2).map(|m| m.as_str().trim().to_string())))
            });

        if let Some(h) = heading {
            sections.push((h, vec![line.to_string()]));
        } else if let Some((_, body_lines)) = sections.last_mut() {
            body_lines.push(line.to_string());
        }
    }

    if sections.len() >= 1 {
        return sections
            .into_iter()
            .filter_map(|(h, body)| {
                let joined = body.join("\n");
                let lower = h.to_ascii_lowercase();
                if lower.starts_with("best regards") || lower.starts_with("sincerely") {
                    None
                } else {
                    Some((h, joined))
                }
            })
            .collect();
    }

    // Fallback: bullets or non-trivial paragraphs
    let mut bullet_items: Vec<(String, String)> = Vec::new();
    for raw_line in trimmed.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(cap) = re_bullet.as_ref().and_then(|re| re.captures(line)) {
            let item = cap[1].trim().to_string();
            bullet_items.push((item.clone(), item));
        }
    }
    if !bullet_items.is_empty() {
        return bullet_items;
    }

    trimmed
        .split("\n\n")
        .map(str::trim)
        .filter(|p| {
            let l = p.to_ascii_lowercase();
            !p.is_empty()
                && !l.starts_with("dear ")
                && !l.starts_with("best regards")
                && !l.starts_with("sincerely")
                && p.chars().count() >= 6
        })
        .map(|p| {
            let first = p.lines().next().unwrap_or(p).trim().to_string();
            (first, p.to_string())
        })
        .collect()
}

pub fn extract_tasks_deterministic_with_matters(
    matters: &[Matter],
    text: &str,
    default_matter_codes: &[String],
    today: NaiveDate,
) -> Vec<ExtractedTaskDraft> {
    let today_str = today.format("%Y-%m-%d").to_string();
    let global_codes = match_matter_codes_in_text(matters, text, text, default_matter_codes);
    let blocks = split_multi_task_blocks(text);
    let mut out = Vec::new();

    for (heading, body) in blocks {
        let lower = body.to_ascii_lowercase();
        let dates = extract_all_dates_in_segment(&body, today);
        let due_date = dates
            .last()
            .map(|(d, _)| d.clone())
            .unwrap_or_else(|| {
                if lower.contains("as soon as possible")
                    || lower.contains("asap")
                    || body.contains("尽快")
                {
                    (today + Duration::days(3)).format("%Y-%m-%d").to_string()
                } else {
                    String::new()
                }
            });

        let item_codes =
            match_matter_codes_in_text(matters, &body, text, &global_codes);
        let final_codes = if item_codes.is_empty() {
            global_codes.clone()
        } else {
            item_codes
        };

        let is_court = lower.contains("court")
            || lower.contains("submit to the court")
            || body.contains("法院")
            || body.contains("国知局")
            || body.contains("法定期限");
        let is_hearing =
            lower.contains("hearing") || body.contains("开庭") || body.contains("口审") || body.contains("听证");
        let is_client_gate = lower.contains("confirm")
            || lower.contains("review")
            || lower.contains("feedback")
            || lower.contains("comments")
            || lower.contains("could you please")
            || body.contains("确认")
            || body.contains("反馈")
            || body.contains("意见");

        let node_kind = if is_hearing {
            "开庭/口审"
        } else if is_court {
            "法定期限"
        } else if is_client_gate {
            "待客户决策"
        } else {
            "内部任务"
        }
        .to_string();

        let status = if is_client_gate && !is_court {
            "待客户确认"
        } else {
            "进行中"
        }
        .to_string();

        let date_certainty = if due_date.is_empty() {
            "待通知"
        } else if is_court || is_hearing {
            "正式日期"
        } else {
            "客户约定"
        }
        .to_string();

        let window_label = if dates.len() > 1 {
            dates
                .iter()
                .map(|(d, hint)| format!("{}({})", d.get(5..).unwrap_or(d), hint))
                .collect::<Vec<_>>()
                .join(" → ")
        } else if lower.contains("as soon as possible") || body.contains("尽快") {
            "需尽快推进".to_string()
        } else {
            String::new()
        };

        let clean_title: String = heading
            .replace('\n', " ")
            .trim()
            .chars()
            .take(56)
            .collect();
        let next_action: String = body
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .chars()
            .take(160)
            .collect();

        out.push(ExtractedTaskDraft {
            title: if clean_title.is_empty() {
                "待拆解事项".into()
            } else {
                clean_title
            },
            matter_codes: final_codes,
            node_kind,
            date_certainty,
            start_date: today_str.clone(),
            due_date,
            window_label,
            status,
            next_action: if next_action.is_empty() {
                body.chars().take(140).collect()
            } else {
                next_action
            },
            source_ref: "邮件/纪要智能拆解".into(),
        });
    }

    out
}

pub async fn extract_tasks_from_text(
    config: &AppConfig,
    text: &str,
    default_matter_codes: &[String],
) -> Result<Vec<ExtractedTaskDraft>> {
    let today = today_date();
    let cfg_clone = config.clone();
    let text_clone = text.to_string();
    let defaults_clone = default_matter_codes.to_vec();

    let (matters, base_drafts) = tokio::task::spawn_blocking(
        move || -> Result<(Vec<Matter>, Vec<ExtractedTaskDraft>)> {
            let matters = if cfg_clone.db_path.exists() {
                open_conn(&cfg_clone.db_path)
                    .and_then(|conn| crate::db::list_matters(&conn, today, None, None, false))
                    .unwrap_or_default()
            } else {
                vec![]
            };
            let drafts = extract_tasks_deterministic_with_matters(
                &matters,
                &text_clone,
                &defaults_clone,
                today,
            );
            Ok((matters, drafts))
        },
    )
    .await??;

    if !config.is_ai_ready() || config.sandbox_mode || text.trim().is_empty() {
        return Ok(base_drafts);
    }

    let today_str = today.format("%Y-%m-%d").to_string();
    let matter_digest = matters
        .iter()
        .filter(|m| !m.archived)
        .take(30)
        .map(|m| format!("{} | {} | {}", m.matter_code, m.client_group, m.title))
        .collect::<Vec<_>>()
        .join("\n");

    let prompt = format!(
        "请从以下工作邮件、会议纪要或长段文字中拆解出所有具体待办/排期任务，返回严格 JSON 数组（不要 Markdown 代码块）。
今天日期：{today_str}
默认关联案件：{:?}
活跃案件索引（matterCode | clientGroup | title）：
{}

每条数组元素格式：
{{
  \"title\": \"简洁中文任务名称（<=36字，如英文原文请翻译提炼为清晰中文）\",
  \"matterCodes\": [\"关联的 matterCode 数组，可多选，例如多个平行案\"],
  \"nodeKind\": \"内部任务 | 待客户决策 | 法定期限 | 开庭/口审 | 待澄清事项 | WBS工作项\",
  \"dateCertainty\": \"正式日期 | 客户约定 | 内部目标 | 预计窗口 | 待通知\",
  \"startDate\": \"{today_str}\",
  \"dueDate\": \"YYYY-MM-DD（若含多阶段时间点如12/8初稿、12/14意见、12/17递交，选核心截止日，中间节点写入 windowLabel）\",
  \"windowLabel\": \"中间里程碑或时间说明（无则空字符串）\",
  \"status\": \"进行中 | 待客户确认 | 未开始 | 待召开 | 待核验\",
  \"nextAction\": \"下一步具体行动指引或关键技术/程序要点（中文，<=100字）\",
  \"sourceRef\": \"邮件/纪要来源摘要\"
}}

原文如下：
{}",
        default_matter_codes,
        if matter_digest.is_empty() { "(无案件库)" } else { &matter_digest },
        text.trim()
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(28))
        .build()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            json!([
                {"role": "system", "content": "你是严谨的知识产权与诉讼排期拆解助手，能把英文或中文工作邮件准确拆分为结构化 JSON 任务列表，且绝不编造不存在的案号。"},
                {"role": "user", "content": prompt}
            ]),
            0.1,
            2400,
        ))
        .send()
        .await;

    if let Ok(r) = resp {
        if r.status().is_success() {
            if let Ok(val) = crate::config::parse_json_response(r).await {
                let content = val["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .trim();
                let json_slice = content
                    .find('[')
                    .and_then(|s| content.rfind(']').map(|e| &content[s..=e]))
                    .unwrap_or(content);
                if let Ok(mut parsed) = serde_json::from_str::<Vec<ExtractedTaskDraft>>(json_slice) {
                    parsed.retain(|d| !d.title.trim().is_empty());
                    if !parsed.is_empty() {
                        for d in &mut parsed {
                            if d.start_date.trim().is_empty() {
                                d.start_date = today_str.clone();
                            }
                            if d.matter_codes.is_empty() && !default_matter_codes.is_empty() {
                                d.matter_codes = default_matter_codes.to_vec();
                            }
                            if d.due_date.trim().is_empty() {
                                d.date_certainty = "待通知".into();
                            } else if d.date_certainty.trim().is_empty() {
                                d.date_certainty = "客户约定".into();
                            }
                            if d.node_kind.trim().is_empty() {
                                d.node_kind = "内部任务".into();
                            }
                            if d.status.trim().is_empty() {
                                d.status = "进行中".into();
                            }
                        }
                        return Ok(parsed);
                    }
                }
            }
        }
    }

    Ok(base_drafts)
}

pub fn list_recent_operations(wb: &Connection, limit: usize) -> Result<Vec<PocketOperationRecord>> {
    let mut stmt = wb.prepare(
        "SELECT id, batch_id, action_mode, original_path, final_path, matter_code,
                stage_folder, evidence_quote, undone, created_at
         FROM pocket_operations
         ORDER BY id DESC
         LIMIT ?1",
    )?;
    let list = stmt
        .query_map(params![limit as i64], |r| {
            Ok(PocketOperationRecord {
                id: r.get(0)?,
                batch_id: r.get(1)?,
                action_mode: r.get(2)?,
                original_path: r.get(3)?,
                final_path: r.get(4)?,
                matter_code: r.get(5)?,
                stage_folder: r.get(6)?,
                evidence_quote: r.get(7)?,
                undone: r.get::<_, i64>(8)? != 0,
                created_at: r.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use tempfile::TempDir;

    fn seed_sample_civil_case(conn: &Connection) {
        conn.execute(
            "INSERT INTO matters (
                matter_code, client_group, case_type, title, docket_no, patent_no,
                forum, parties, health_status, stage_summary, archived, created_at, updated_at
             ) VALUES ('C-101', '甲科技', '民事诉讼', '101号专利侵权民事诉讼 VS 乙制造', '（2026）示例民初101号', 'ZL202210000101.X', '示例中院', 'ALPHA', '推进中', '', 0, '2026-12-01', '2026-12-01')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn test_pocket_opaque_file_routes_by_body_text_and_supports_move_and_undo() {
        let (_ptmp, pepin) = setup_test_db();
        seed_sample_civil_case(&pepin);
        let tmp = TempDir::new().unwrap();
        let wb = open_workbench_conn(&tmp.path().join("wb.db")).unwrap();

        let src_file = tmp.path().join("scan_wechat_01.txt");
        fs::write(
            &src_file,
            "案号：（2026）示例民初101号\n原告委托第三方金相实验室出具检测报告\n报告日期：2026年11月20日",
        )
        .unwrap();

        let mut rules = PocketRuleConfig::default_for_machine();
        rules.archive_root = tmp.path().join("casy_archive").to_string_lossy().to_string();
        rules.default_action = "move".into();

        let head = extract_doc_head_text(&src_file);
        let plan = build_routing_plan(
            &pepin,
            Some(&wb),
            &rules,
            &[],
            &src_file,
            &head,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(plan.matter_code, "C-101");
        assert_eq!(plan.stage_folder, "04 检测与技术分析");
        assert_eq!(plan.doc_date, "2026-11-20");

        let commit_res = execute_pocket_plan_with_connections(
            &pepin,
            &wb,
            &rules,
            &[PocketCommitItem {
                original_path: plan.original_path.clone(),
                action_mode: "move".into(),
                matter_code: plan.matter_code.clone(),
                stage_folder: plan.stage_folder.clone(),
                party_role: plan.party_role.clone(),
                evidence_no: plan.evidence_no.clone(),
                canonical_title: plan.canonical_title.clone(),
                doc_date: plan.doc_date.clone(),
                evidence_quote: plan.evidence_quote.clone(),
                record_event: Some(true),
                event_note: None,
            }],
        )
        .unwrap();

        assert_eq!(commit_res.moved_count, 1);
        assert_eq!(commit_res.created_event_ids.len(), 1);
        let events_after_commit = crate::db::list_events(&pepin, Some("C-101"), 20).unwrap();
        assert!(events_after_commit
            .iter()
            .any(|e| e.id == commit_res.created_event_ids[0]));
        assert!(!src_file.exists(), "original should have moved");
        let moved_path = PathBuf::from(commit_res.final_paths[0].clone());
        assert!(moved_path.exists());
        assert!(moved_path.to_string_lossy().contains("04 检测与技术分析"));

        let undo_res = undo_pocket_batch(&wb, Some(&pepin), &commit_res.batch_id).unwrap();
        assert_eq!(undo_res.restored_count, 1);
        assert!(src_file.exists(), "undo should restore original file");
        assert!(!moved_path.exists());
        let events_after_undo = crate::db::list_events(&pepin, Some("C-101"), 20).unwrap();
        assert!(
            !events_after_undo
                .iter()
                .any(|e| e.id == commit_res.created_event_ids[0]),
            "undo should delete auto-created pocket event"
        );
    }

    #[test]
    fn test_pocket_noclobber_never_overwrites_existing_file() {
        let tmp = TempDir::new().unwrap();
        let existing = tmp.path().join("C-101_测试报告.txt");
        fs::write(&existing, b"version-1-bytes").unwrap();

        let (p1, dup1) = resolve_noclobber_path(tmp.path(), "C-101_测试报告", "txt", "different-hash");
        assert!(!dup1);
        assert!(p1.to_string_lossy().ends_with("C-101_测试报告_2.txt"));

        let sha1 = file_sha256_bounded(&existing, 15);
        let (p2, dup2) = resolve_noclobber_path(tmp.path(), "C-101_测试报告", "txt", &sha1);
        assert!(dup2);
        assert_eq!(p2, existing);
    }

    #[test]
    fn test_two_round_retrieval_resolves_partial_clues_across_events_and_stage_summary() {
        let (_ptmp, pepin) = setup_test_db();
        seed_sample_civil_case(&pepin);
        pepin
            .execute(
                "INSERT INTO matters (
                    matter_code, client_group, case_type, title, docket_no, patent_no,
                    forum, parties, health_status, stage_summary, archived, created_at, updated_at
                 ) VALUES ('T-102', '甲科技', '诉前技术研判', '涉案样品材料侵害专利排查', '', '', '示例知产法院', 'ALPHA VS 乙制造', '推进中', '双方已于12/01会签协议，进入晶界显影实验室筛选', 0, '2026-12-01', '2026-12-01')",
                [],
            )
            .unwrap();

        // Add process event mentioning 张法官 exclusively on C-101
        create_event(
            &pepin,
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
            CreateEventInput {
                matter_code: "C-101".into(),
                category: Some("沟通记录".into()),
                title: "与张法官电话沟通听证安排".into(),
                detail: Some("张法官确认下周安排现场证据核对".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let tmp = TempDir::new().unwrap();
        let wb = open_workbench_conn(&tmp.path().join("wb.db")).unwrap();

        // Opaque file with ZERO case number / patent number / client name — only "晶界显影"
        let opaque = tmp.path().join("微信图片_scan_9981.txt");
        fs::write(
            &opaque,
            "委托测试样品前处理记录\n实验采用化学腐蚀法进行晶界显影对比分析\n日期：2026-12-02",
        )
        .unwrap();

        let mut rules = PocketRuleConfig::default_for_machine();
        rules.archive_root = tmp.path().join("arc").to_string_lossy().to_string();

        let head = extract_doc_head_text(&opaque);
        let plan = build_routing_plan(
            &pepin,
            Some(&wb),
            &rules,
            &[],
            &opaque,
            &head,
            None,
            None,
            None,
            None,
        )
        .unwrap();

        assert_eq!(plan.matter_code, "T-102");
        assert!(
            plan.retrieval_hits
                .iter()
                .any(|h| h.source == "案件进展" && h.matched_clue.contains("晶界显影")),
            "expected stage_summary retrieval hit, got: {:?}",
            plan.retrieval_hits
        );
        assert!(
            plan.candidate_matters
                .iter()
                .any(|c| c.matter_code == "T-102")
        );

        // Input mentioning only 张法官 resolves to C-101 via process_events retrieval!
        let judge_preview =
            preview_universal_input(&pepin, Some(&wb), "明天上午十点与张法官开庭沟通", None).unwrap();
        assert_eq!(judge_preview.matter_code, "C-101");
        assert_eq!(judge_preview.intent, "schedule_node");
        assert_eq!(judge_preview.due_time, "10:00");
        assert!(judge_preview
            .retrieval_hits
            .iter()
            .any(|h| h.source == "沟通动态"));
    }

    #[test]
    fn test_universal_input_intent_classification_and_submit() {
        let (_ptmp, pepin) = setup_test_db();
        seed_sample_civil_case(&pepin);
        let tmp = TempDir::new().unwrap();
        let wb = open_workbench_conn(&tmp.path().join("wb.db")).unwrap();

        // 1. General casual todo without matter clues -> clean todo without forcing any matter
        let p1 = preview_universal_input(&pepin, Some(&wb), "下午买两箱A4打印纸", None).unwrap();
        assert_eq!(p1.intent, "todo");
        assert!(p1.matter_code.is_empty());

        let r1 = submit_universal_input(
            &pepin,
            &wb,
            UniversalSubmitInput {
                intent: p1.intent.clone(),
                title: p1.clean_title.clone(),
                detail: String::new(),
                matter_code: p1.matter_code.clone(),
                sibling_matter_codes: vec![],
                due_date: p1.due_date.clone(),
                due_time: p1.due_time.clone(),
                node_kind: p1.node_kind.clone(),
                event_category: p1.event_category.clone(),
                pin_today: false,
                sync_stage_summary: false,
            },
        )
        .unwrap();
        assert!(r1.created_todo_id.is_some());

        // 2. Court SMS detection routes to court_sms intent cleanly
        let sms_prev = preview_universal_input(
            &pepin,
            Some(&wb),
            "【示例中院】案号(2026)示例民初101号电子送达，请点击 https://zxfw.court.gov.cn/sdxx?qdbh=1234 查看，验证码9876",
            None,
        )
        .unwrap();
        assert_eq!(sms_prev.intent, "court_sms");
        assert_eq!(sms_prev.matter_code, "C-101");

        // 3. Process event submit logs event & can update stage_summary
        let r3 = submit_universal_input(
            &pepin,
            &wb,
            UniversalSubmitInput {
                intent: "process_event".into(),
                title: "已收到对方书面管辖异议".into(),
                detail: String::new(),
                matter_code: "C-101".into(),
                sibling_matter_codes: vec![],
                due_date: String::new(),
                due_time: String::new(),
                node_kind: String::new(),
                event_category: "官文/法院沟通".into(),
                pin_today: false,
                sync_stage_summary: true,
            },
        )
        .unwrap();
        assert!(r3.created_event_id.is_some());
    }

    #[test]
    fn test_multiformat_docx_xlsx_ofd_zip_folder_and_reverse_node_checkoff() {
        use std::io::Write;
        let (_ptmp, pepin) = setup_test_db();
        seed_sample_civil_case(&pepin);

        // Add an open defense node to test reverse checkoff after deliverable commit
        crate::db::create_node(
            &pepin,
            NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(),
            CreateNodeInput {
                matter_code: "C-101".into(),
                title: "提交民事一审答辩状与证据清单".into(),
                node_kind: Some("法定期限".into()),
                due_date: Some("2026-12-20".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let tmp = TempDir::new().unwrap();
        let wb = open_workbench_conn(&tmp.path().join("wb.db")).unwrap();
        let folder = tmp.path().join("batch_folder");
        fs::create_dir_all(&folder).unwrap();

        // 1. Minimal pure-Rust .docx containing defense pleading text
        let docx_path = folder.join("未命名答辩草稿.docx");
        {
            let f = File::create(&docx_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default();
            zw.start_file("word/document.xml", opts).unwrap();
            zw.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?><w:document><w:body><w:p><w:r><w:t>(2026)示例民初101号 民事答辩状 专利ZL202210000202.X 2026年12月03日</w:t></w:r></w:p></w:body></w:document>"#.as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let docx_text = extract_doc_head_text(&docx_path);
        assert!(docx_text.contains("民事答辩状"), "docx extract failed: {docx_text}");

        // 2. Minimal .xlsx
        let xlsx_path = folder.join("证据核对表.xlsx");
        {
            let f = File::create(&xlsx_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default();
            zw.start_file("xl/workbook.xml", opts).unwrap();
            zw.write_all(r#"<workbook><sheets><sheet name="金相测试结果" sheetId="1"/></sheets></workbook>"#.as_bytes())
                .unwrap();
            zw.start_file("xl/sharedStrings.xml", opts).unwrap();
            zw.write_all(r#"<sst><si><t>样品A 晶界密度达标</t></si></sst>"#.as_bytes())
                .unwrap();
            zw.finish().unwrap();
        }
        let xlsx_text = extract_doc_head_text(&xlsx_path);
        assert!(xlsx_text.contains("金相测试结果") && xlsx_text.contains("晶界密度达标"));

        // 3. Minimal .ofd
        let ofd_path = folder.join("法院电子票据.ofd");
        {
            let f = File::create(&ofd_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default();
            zw.start_file("Doc_0/Pages/Page_0/Content.xml", opts).unwrap();
            zw.write_all(r#"<ofd:Page><ofd:TextCode>示例市中级人民法院受理费收据 101号</ofd:TextCode></ofd:Page>"#.as_bytes())
                .unwrap();
            zw.finish().unwrap();
        }
        let ofd_text = extract_doc_head_text(&ofd_path);
        assert!(ofd_text.contains("示例市中级人民法院受理费收据"));

        // 4. Minimal .eml with RFC2047 UTF-8 Base64 subject
        let eml_path = folder.join("送达邮件.eml");
        fs::write(
            &eml_path,
            "Subject: =?UTF-8?B?5pS25Yiw5rOV6Zmi5Lyg56Wo?= (2026)示例民初101号\r\nFrom: clerk@court.gov.cn\r\n\r\n请查收举证通知书。",
        )
        .unwrap();
        let eml_text = extract_doc_head_text(&eml_path);
        assert!(eml_text.contains("收到法院传票"));

        // 5. Zip containing another file + folder expansion
        let zip_path = tmp.path().join("evidence_pack.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default();
            zw.start_file("inner/补充说明.txt", opts).unwrap();
            zw.write_all("补充证据说明 ZL202210000202.X".as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        let expanded = expand_input_paths_into(
            &[
                folder.to_string_lossy().to_string(),
                zip_path.to_string_lossy().to_string(),
            ],
            &tmp.path().join("staging"),
        );
        assert_eq!(expanded.len(), 5);

        // 6. Reverse node checkoff during pocket commit
        let mut rules = PocketRuleConfig::default_for_machine();
        rules.archive_root = tmp.path().join("arc").to_string_lossy().to_string();
        let plan = build_routing_plan(
            &pepin,
            Some(&wb),
            &rules,
            &[],
            &docx_path,
            &docx_text,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(plan.matter_code, "C-101");
        assert!(
            !plan.completable_nodes.is_empty(),
            "expected reverse completable node hint for defense brief"
        );
        let commit = execute_pocket_plan_with_connections(
            &pepin,
            &wb,
            &rules,
            &[PocketCommitItem {
                original_path: plan.original_path.clone(),
                action_mode: "copy".into(),
                matter_code: plan.matter_code.clone(),
                stage_folder: plan.stage_folder.clone(),
                party_role: plan.party_role.clone(),
                evidence_no: plan.evidence_no.clone(),
                canonical_title: "民事一审答辩状".into(),
                doc_date: plan.doc_date.clone(),
                evidence_quote: plan.evidence_quote.clone(),
                record_event: None,
                event_note: None,
            }],
        )
        .unwrap();
        assert!(!commit.completable_nodes.is_empty());

        // 7. Inline deadline_calc + new_case + ask_ai previews + clipboard PNG save
        let calc_prev = preview_universal_input(
            &pepin,
            Some(&wb),
            "2026-12-03 收到涉外答辩期怎么算？",
            None,
        )
        .unwrap();
        assert_eq!(calc_prev.intent, "deadline_calc");
        assert!(calc_prev.deadline_preview.is_some());

        let new_case_prev =
            preview_universal_input(&pepin, Some(&wb), "立案: 甲科技诉乙制造专利行政裁决", None)
                .unwrap();
        assert_eq!(new_case_prev.intent, "new_case");

        let ask_prev =
            preview_universal_input(&pepin, Some(&wb), "C-101 下周开庭安排是什么？", None).unwrap();
        assert_eq!(ask_prev.intent, "ask_ai");

        let mut cfg = AppConfig::load();
        cfg.workbench_db_path = tmp.path().join("wb2.db");
        let saved_png = save_clipboard_image_png(&cfg, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==").unwrap();
        assert!(Path::new(&saved_png).exists());
    }

    #[test]
    fn test_extract_tasks_from_text_deterministic_roman_email() {
        let (_ptmp, pepin) = setup_test_db();
        for (code, title) in [
            ("M-404", "晨星材料专利侵权民事案一"),
            ("M-405", "晨星材料专利侵权民事案二"),
        ] {
            pepin
                .execute(
                    "INSERT INTO matters (
                        matter_code, client_group, case_type, title, docket_no, patent_no,
                        forum, parties, health_status, stage_summary, archived, created_at, updated_at
                     ) VALUES (?1, '晨星材料', '民事诉讼', ?2, '', '', '示例高院', '晨星 VS 乙制造', '推进中', '', 0, '2026-12-01', '2026-12-01')",
                    rusqlite::params![code, title],
                )
                .unwrap();
        }
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let matters = crate::db::list_matters(&pepin, today, None, None, false).unwrap();
        let email = r#"Dear Ms. Lin and Team,

Following the December 3 court hearing for 404 and 405, please find below four follow-up action items:

I. Industry Background Statement
Please review and supplement the industry background statement for the court as soon as possible.

II. Post-Withdrawal Media Articles and Timestamped Evidence
Please confirm the timestamped article list and large-file transfer channel.

III. Proposed Judicial Appraisal Plan
We will share our draft on December 8, expect client comments by December 14, and must submit to the court by December 17 (within 10 working days).

IV. Elemental Testing Methods Comparison
Please provide feedback on ICP-AES vs IMR OES before December 8.

Best regards,
Counsel"#;

        let drafts = extract_tasks_deterministic_with_matters(&matters, email, &[], today);
        assert_eq!(drafts.len(), 4, "expected 4 roman sections, got {:?}", drafts);
        for d in &drafts {
            assert_eq!(
                d.matter_codes,
                vec!["M-404".to_string(), "M-405".to_string()],
                "should match both M-404 and M-405 from '404 and 405'"
            );
        }
        assert_eq!(drafts[2].due_date, "2026-12-17");
        assert!(
            drafts[2].window_label.contains("12-08") && drafts[2].window_label.contains("12-14"),
            "expected multi-date milestone windowLabel, got: {}",
            drafts[2].window_label
        );
        assert_eq!(drafts[3].due_date, "2026-12-08");
        assert_eq!(drafts[3].status, "待客户确认");
    }

    #[test]
    fn test_build_event_draft_heuristic_and_followups() {
        let (_ptmp, pepin) = setup_test_db();
        seed_sample_civil_case(&pepin);
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let (preview, _ctx) = build_event_draft_heuristic(
            &pepin,
            None,
            &EventAiDraftInput {
                matter_code: "C-101".into(),
                raw_text: "昨天收到示例知产法院电子送达的举证通知书，需在15日内提交补充证据".into(),
                event_date: None,
                file_paths: None,
            },
            today,
        )
        .unwrap();
        assert_eq!(preview.matter_code, "C-101");
        assert_eq!(preview.event_date, "2026-12-05");
        assert_eq!(preview.category, "送达/官文");
        assert_eq!(preview.importance, "key");
        assert!(preview.detail.contains("C-101"));
        assert!(preview.suggested_due_date.is_some());
    }

    #[test]
    fn test_build_stage_summary_heuristic_offline() {
        let (_ptmp, pepin) = setup_test_db();
        seed_sample_civil_case(&pepin);
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();

        create_event(
            &pepin,
            today,
            CreateEventInput {
                matter_code: "C-101".into(),
                event_date: Some("2026-12-05".into()),
                category: Some("庭审纪要".into()),
                title: "完成一审证据交换".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let (prev, ctx) = build_stage_summary_heuristic(
            &pepin,
            &StageSummaryAiInput {
                matter_code: "C-101".into(),
                short_note: Some("客户已确认补充比对思路".into()),
                current_stage: Some("待举证".into()),
            },
            today,
        )
        .unwrap();

        assert!(!prev.ai_used);
        assert_eq!(prev.current_stage, "待举证");
        assert!(prev.stage_summary.contains("客户已确认补充比对思路"));
        assert!(prev.stage_summary.contains("完成一审证据交换"));
        assert!(prev.referenced_count >= 1);
        assert!(ctx.contains("C-101"));
    }

    #[test]
    fn test_build_journal_draft_heuristic_offline() {
        let prev = build_journal_draft_heuristic(&JournalDraftAiInput {
            kind: "evening".into(),
            date: "2026-12-06".into(),
            completed_titles: vec!["提交答辩状初稿".into()],
            event_titles: vec!["与客户确认和解范围".into()],
            pending_titles: vec!["核对口审通知书".into()],
            short_note: Some("今日重点推进技术比对".into()),
        });
        assert!(!prev.ai_used);
        assert_eq!(prev.title, "2026-12-06 晚间工作小结");
        assert!(prev.draft_markdown.contains("提交答辩状初稿"));
        assert!(prev.draft_markdown.contains("与客户确认和解范围"));
        assert!(prev.draft_markdown.contains("核对口审通知书"));
        assert_eq!(prev.next_focus, vec!["核对口审通知书".to_string()]);
    }

    #[test]
    fn test_render_file_stem_strips_duplicate_trailing_date() {
        let rules = PocketRuleConfig::default_for_machine();
        let stem = render_file_stem(
            &rules,
            "",
            "",
            "",
            "（2026）京0491民初1号_管辖权异议申请书_20261207",
            "2026-12-07",
        );
        assert_eq!(stem, "（2026）京0491民初1号_管辖权异议申请书_2026-12-07");
        assert!(!stem.contains("20261207"));

        let stem2 = render_file_stem(
            &rules,
            "M-101",
            "被告",
            "",
            "管辖权异议申请书_2026-12-07",
            "2026-12-07",
        );
        assert_eq!(stem2, "M-101_被告_管辖权异议申请书_2026-12-07");
    }
}
