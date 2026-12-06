use crate::config::AppConfig;
use crate::db::{now_iso, open_conn};
use crate::workbench_db::open_workbench_conn;
use anyhow::{anyhow, Result};
use chrono::{DateTime, Local};
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use walkdir::WalkDir;

pub const CANONICAL_STAGE_FOLDERS: [&str; 6] = [
    "01 官方文书",
    "02 代理文书",
    "03 证据材料",
    "04 检测与技术分析",
    "05 合同与委托手续",
    "06 往来函件与底稿",
];

pub const PIN_LABELS: [&str; 5] = [
    "庭审必带",
    "定稿提交",
    "核心争点",
    "待核质证",
    "原貌保护",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierRoot {
    pub id: i64,
    pub label: String,
    pub root_path: String,
    pub kind: String,
    pub default_matter_code: String,
    pub enabled: bool,
    pub online: bool,
    pub last_scanned_at: String,
    #[serde(default)]
    pub entry_count: i64,
    #[serde(default)]
    pub sync_key: String,
    #[serde(default)]
    pub cloud_provider: String,
    #[serde(default)]
    pub last_sync_summary_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierEntry {
    pub id: i64,
    pub source_kind: String,
    pub pepin_file_id: Option<i64>,
    pub root_id: Option<i64>,
    pub full_path: String,
    pub parent_rel_dir: String,
    pub original_name: String,
    pub ext: String,
    pub size_bytes: i64,
    pub file_mtime: String,
    pub sha256: String,
    pub matter_code: String,
    pub secondary_matters: String,
    pub stage_folder: String,
    pub party_role: String,
    pub evidence_no: String,
    pub evidence_sort_num: i64,
    pub doc_reference_no: String,
    pub form_tags: String,
    pub doc_date: String,
    pub starred: bool,
    pub notes: String,
    pub path_online: bool,
    pub updated_at: String,
    #[serde(default)]
    pub pin_label: String,
    #[serde(default)]
    pub family_key: String,
    #[serde(default)]
    pub version_label: String,
    #[serde(default)]
    pub family_detached: bool,
    #[serde(default)]
    pub lang_variant: String,
    #[serde(default)]
    pub audience_scope: String,
    #[serde(default)]
    pub counterpart_key: String,
    #[serde(default)]
    pub translation_status: String,
    // Enriched fields
    pub shared_count: i64,
    pub shared_matters: Vec<String>,
    pub standard_name_proposal: String,
    #[serde(default)]
    pub family_count: usize,
    #[serde(default)]
    pub family_exts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub family_members: Vec<DossierEntry>,
    #[serde(default)]
    pub counterpart_entry_id: Option<i64>,
    #[serde(default)]
    pub counterpart_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderCount {
    pub folder: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinCount {
    pub label: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatterDossierCount {
    pub matter_code: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierCollectionSummary {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub matter_code: String,
    pub note: String,
    pub item_count: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceCollectionItem {
    pub collection_id: i64,
    pub entry_id: i64,
    pub snapshot_name: String,
    pub snapshot_path: String,
    pub snapshot_sha256: String,
    pub party_role: String,
    pub evidence_no: String,
    pub evidence_content: String,
    pub proof_purpose: String,
    pub source_label: String,
    pub page_count: i64,
    pub page_range: String,
    pub sort_order: i64,
    pub added_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCollectionItemInput {
    pub party_role: Option<String>,
    pub evidence_no: Option<String>,
    pub evidence_content: Option<String>,
    pub proof_purpose: Option<String>,
    pub source_label: Option<String>,
    pub page_count: Option<i64>,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierSavedView {
    pub id: i64,
    pub name: String,
    pub query_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubfolderStat {
    pub rel_dir: String,
    pub name: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierSummary {
    pub total_count: i64,
    pub unfiled_count: i64,
    pub evidence_count: i64,
    pub starred_count: i64,
    pub shared_hash_count: i64,
    pub offline_count: i64,
    #[serde(default)]
    pub pinned_count: i64,
    #[serde(default)]
    pub family_count: i64,
    #[serde(default)]
    pub bilingual_gap_count: i64,
    #[serde(default)]
    pub en_count: i64,
    pub folder_counts: Vec<FolderCount>,
    pub roots: Vec<DossierRoot>,
    #[serde(default)]
    pub pin_counts: Vec<PinCount>,
    #[serde(default)]
    pub matter_counts: Vec<MatterDossierCount>,
    #[serde(default)]
    pub collections: Vec<DossierCollectionSummary>,
    #[serde(default)]
    pub saved_views: Vec<DossierSavedView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DossierQueryRequest {
    pub matter_code: Option<String>,
    pub root_id: Option<i64>,
    pub rel_dir_prefix: Option<String>,
    pub stage_folder: Option<String>,
    pub party_role: Option<String>,
    pub pin_label: Option<String>,
    pub collection_id: Option<i64>,
    pub ext_filter: Option<String>,
    pub lang_filter: Option<String>,
    pub smart_view: Option<String>,
    pub search: Option<String>,
    pub sort_by: Option<String>,
    pub group_by_family: Option<bool>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierPageResult {
    pub items: Vec<DossierEntry>,
    pub total_matched: usize,
    pub total_families: usize,
    pub has_more: bool,
    pub subfolders: Vec<SubfolderStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZipEntryInfo {
    pub name: String,
    pub size_bytes: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierInspectResult {
    pub exists: bool,
    pub ext: String,
    pub size_bytes: i64,
    pub sha256: String,
    pub preview_kind: String, // "pdf" | "image" | "text" | "zip" | "binary" | "missing"
    pub text_preview: Option<String>,
    pub zip_entries: Vec<ZipEntryInfo>,
    pub standard_name_proposal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDossierInput {
    pub matter_code: Option<String>,
    pub secondary_matters: Option<String>,
    pub stage_folder: Option<String>,
    pub party_role: Option<String>,
    pub evidence_no: Option<String>,
    pub form_tags: Option<String>,
    pub doc_date: Option<String>,
    pub starred: Option<bool>,
    pub notes: Option<String>,
    pub pin_label: Option<String>,
    pub version_label: Option<String>,
    pub family_detached: Option<bool>,
    pub lang_variant: Option<String>,
    pub audience_scope: Option<String>,
    pub counterpart_key: Option<String>,
    pub translation_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BatchUpdateDossierInput {
    pub entry_ids: Vec<i64>,
    pub matter_code: Option<String>,
    pub stage_folder: Option<String>,
    pub party_role: Option<String>,
    pub starred: Option<bool>,
    pub pin_label: Option<String>,
    pub lang_variant: Option<String>,
    pub audience_scope: Option<String>,
    pub translation_status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedLegalMeta {
    pub matter_code: String,
    pub secondary_matters: String,
    pub stage_folder: String,
    pub party_role: String,
    pub evidence_no: String,
    pub evidence_sort_num: i64,
    pub doc_reference_no: String,
    pub form_tags: String,
    pub doc_date: String,
}

#[derive(Debug, Clone)]
pub struct MatterPatternEntry {
    pub matter_code: String,
    pub client_group: String,
    pub case_type: String,
    pub docket_no: String,
    pub patent_no: String,
    pub internal_docket_no: String,
    pub title: String,
    pub archived: bool,
    pub tokens: Vec<(String, i32, bool)>, // (token_lower, weight, is_shared)
}

#[derive(Debug, Clone, Default)]
pub struct MatterMatcher {
    entries: Vec<MatterPatternEntry>,
}

fn normalize_legal_text(s: &str) -> String {
    s.replace('（', "(")
        .replace('）', ")")
        .replace('〔', "[")
        .replace('〕', "]")
        .replace('【', "[")
        .replace('】', "]")
        .replace('　', " ")
        .to_lowercase()
}

fn is_ascii_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn contains_token_boundary(hay_lower: &str, token_lower: &str) -> bool {
    if token_lower.is_empty() {
        return false;
    }
    let tok_bytes = token_lower.as_bytes();
    let check_left = tok_bytes.first().copied().is_some_and(is_ascii_word_char);
    let check_right = tok_bytes.last().copied().is_some_and(is_ascii_word_char);
    let hay_bytes = hay_lower.as_bytes();
    let mut start = 0;
    while let Some(rel) = hay_lower[start..].find(token_lower) {
        let idx = start + rel;
        let end = idx + token_lower.len();
        let left_ok = !check_left || idx == 0 || !is_ascii_word_char(hay_bytes[idx - 1]);
        let right_ok =
            !check_right || end == hay_bytes.len() || !is_ascii_word_char(hay_bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
        while start < hay_lower.len() && !hay_lower.is_char_boundary(start) {
            start += 1;
        }
    }
    false
}

fn infer_generic_matter_code(hay: &str) -> String {
    if let Ok(re) = Regex::new(r"(?i)(?:^|[^A-Za-z0-9])([A-Z]{1,5}-\d+[A-Za-z0-9]*)(?:$|[^A-Za-z0-9])") {
        if let Some(caps) = re.captures(hay) {
            if let Some(m) = caps.get(1) {
                return m.as_str().to_uppercase();
            }
        }
    }
    String::new()
}

fn push_candidate_token(dst: &mut Vec<(String, i32)>, raw: &str, weight: i32) {
    let tok = normalize_legal_text(raw).trim().to_string();
    if tok.chars().count() < 3 {
        return;
    }
    const STOPLIST: &[&str] = &[
        "pdf", "docx", "doc", "xlsx", "xls", "pptx", "zip", "txt", "eml", "msg",
        "专利", "侵权", "无效", "行政", "民事",
        "原告", "被告", "第三人", "申请人", "被请求人", "专利权人", "请求人", "其他", "文件", "证据",
        "决定书", "通知书", "裁决", "起诉", "一审", "二审", "合并审理", "优审",
    ];
    if STOPLIST.contains(&tok.as_str()) {
        return;
    }
    if let Some(existing) = dst.iter_mut().find(|(t, _)| t == &tok) {
        if weight > existing.1 {
            existing.1 = weight;
        }
    } else {
        dst.push((tok, weight));
    }
}

impl MatterMatcher {
    pub fn from_conn(pepin: &Connection) -> Result<Self> {
        let mut stmt = pepin.prepare(
            "SELECT matter_code, client_group, case_type, title, docket_no, patent_no,
                    internal_docket_no, jinzhuli_no, stage_summary, archived
             FROM matters",
        )?;
        struct RawMatterRow {
            matter_code: String,
            client_group: String,
            case_type: String,
            title: String,
            docket_no: String,
            patent_no: String,
            internal_docket_no: String,
            jinzhuli_no: String,
            stage_summary: String,
            archived: bool,
        }
        let rows = stmt
            .query_map([], |r| {
                Ok(RawMatterRow {
                    matter_code: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    client_group: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    case_type: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    title: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    docket_no: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    patent_no: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                    internal_docket_no: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    jinzhuli_no: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                    stage_summary: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                    archived: r.get::<_, Option<i64>>(9)?.unwrap_or(0) != 0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let re_cn_docket = Regex::new(
            r"(?:[(（]20\d{2}[)）][^\s,，;；（）()]{1,12}\d+号|[\[〔]20\d{2}[\]〕]\d+号|[^\s,，;；/、]{2,8}[字裁决][\[〔]20\d{2}[\]〕]\d+号|第\d{5,}号)",
        )
        .unwrap();
        let re_code_token = Regex::new(
            r"(?i)\b(?:[45]W\d{5,}|CN\d{6,}[AB]?|ZL\d{8,}(?:\.[\dX])?|\d{8,12}\.[\dX]|[A-Z]{2,5}\d{5,}[A-Z0-9]*)\b",
        )
        .unwrap();
        let re_title_case = Regex::new(r"([^\s｜|（()）]{2,6}\d+号案?)").unwrap();

        let mut raw_entries: Vec<(RawMatterRow, Vec<(String, i32)>)> = Vec::with_capacity(rows.len());
        let mut token_df: HashMap<String, usize> = HashMap::new();

        for row in rows {
            let mut cands: Vec<(String, i32)> = Vec::new();
            // 1. Exact matter_code + structured suffix patterns derived generically
            push_candidate_token(&mut cands, &row.matter_code, 120);
            if let Some((_, suffix)) = row.matter_code.split_once('-') {
                let s_trim = suffix.trim();
                let char_count = s_trim.chars().count();
                if char_count >= 2 {
                    push_candidate_token(&mut cands, &format!("{s_trim}案"), 98);
                    push_candidate_token(&mut cands, &format!("case {s_trim}"), 95);
                    push_candidate_token(&mut cands, &format!("{s_trim}-"), 92);
                    push_candidate_token(&mut cands, &format!("{s_trim}号"), 92);
                    let has_alpha = s_trim.chars().any(|c| c.is_ascii_alphabetic());
                    let all_digits = s_trim.chars().all(|c| c.is_ascii_digit());
                    if (has_alpha && char_count >= 3) || (all_digits && char_count >= 4) {
                        push_candidate_token(&mut cands, s_trim, 95);
                    }
                }
            }

            // 2. Specific docket_no / internal_docket_no / jinzhuli_no
            for (field, w) in [
                (&row.docket_no, 115),
                (&row.internal_docket_no, 110),
                (&row.jinzhuli_no, 105),
            ] {
                for part in field.split(|c: char| matches!(c, '/' | ';' | '；' | ',' | '，' | '|')) {
                    let trimmed = part.trim();
                    if trimmed.chars().count() >= 5 {
                        push_candidate_token(&mut cands, trimmed, w);
                    }
                }
                for m in re_cn_docket.find_iter(field) {
                    push_candidate_token(&mut cands, m.as_str(), w);
                }
                for m in re_code_token.find_iter(field) {
                    push_candidate_token(&mut cands, m.as_str(), w - 5);
                }
            }

            // 3. Extract formal bracketed dockets mentioned in stage_summary (e.g. 〔2026〕001号)
            for m in re_cn_docket.find_iter(&row.stage_summary) {
                push_candidate_token(&mut cands, m.as_str(), 100);
            }
            for m in re_code_token.find_iter(&row.stage_summary) {
                push_candidate_token(&mut cands, m.as_str(), 90);
            }

            // 4. Title-specific client case phrases (e.g. 甲案001 / 示例车型) & embedded patent/code tokens
            for m in re_code_token.find_iter(&row.title) {
                push_candidate_token(&mut cands, m.as_str(), 85);
            }
            for caps in re_title_case.captures_iter(&row.title) {
                if let Some(m) = caps.get(1) {
                    let phrase = m.as_str();
                    push_candidate_token(&mut cands, phrase, 80);
                    if let Some(stripped) = phrase.strip_suffix('案') {
                        push_candidate_token(&mut cands, stripped, 78);
                    }
                }
            }

            // 5. Patent numbers (lower base weight; shared patents become sibling indicators via DF)
            for m in re_code_token.find_iter(&row.patent_no) {
                let s = m.as_str();
                push_candidate_token(&mut cands, s, 45);
                if let Some(stem) = s.strip_prefix("ZL").or_else(|| s.strip_prefix("zl")) {
                    push_candidate_token(&mut cands, stem, 42);
                }
            }

            for (tok, _) in &cands {
                *token_df.entry(tok.clone()).or_insert(0) += 1;
            }
            raw_entries.push((row, cands));
        }

        let mut entries = Vec::with_capacity(raw_entries.len());
        for (row, cands) in raw_entries {
            let mut weighted = Vec::new();
            for (tok, base_w) in cands {
                let df = *token_df.get(&tok).unwrap_or(&1);
                let (w, is_shared) = if df > 1 {
                    (((base_w as f64) / (df as f64)).round() as i32, true)
                } else {
                    (base_w, false)
                };
                if w >= 10 {
                    weighted.push((tok, w, is_shared));
                }
            }
            entries.push(MatterPatternEntry {
                matter_code: row.matter_code,
                client_group: row.client_group,
                case_type: row.case_type,
                docket_no: row.docket_no,
                patent_no: row.patent_no,
                internal_docket_no: row.internal_docket_no,
                title: row.title,
                archived: row.archived,
                tokens: weighted,
            });
        }

        Ok(Self { entries })
    }

    pub fn match_text(&self, raw_text: &str) -> (String, Vec<String>) {
        if self.entries.is_empty() {
            return (infer_generic_matter_code(raw_text), Vec::new());
        }
        let hay_norm = normalize_legal_text(raw_text);
        let mut scored: Vec<(i32, bool, String)> = Vec::new();

        for entry in &self.entries {
            let mut best_unique = 0i32;
            let mut sum_shared = 0i32;
            let mut bonus_hits = 0i32;
            for (tok, w, is_shared) in &entry.tokens {
                if contains_token_boundary(&hay_norm, tok) {
                    if *is_shared {
                        sum_shared = (sum_shared + *w).min(45);
                    } else {
                        if *w > best_unique {
                            best_unique = *w;
                        }
                        bonus_hits += 5;
                    }
                }
            }
            let total = best_unique + sum_shared + bonus_hits.min(15);
            if total >= 25 {
                scored.push((total, entry.archived, entry.matter_code.clone()));
            }
        }

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));

        let Some(top) = scored.first() else {
            return (String::new(), Vec::new());
        };
        if top.0 < 35 {
            return (String::new(), Vec::new());
        }

        let primary = top.2.clone();
        let secondary: Vec<String> = scored
            .iter()
            .skip(1)
            .filter(|(score, _, _)| *score >= 30 || (top.0 >= 80 && *score >= 25))
            .map(|(_, _, mc)| mc.clone())
            .take(5)
            .collect();

        (primary, secondary)
    }

    pub fn entries(&self) -> &[MatterPatternEntry] {
        &self.entries
    }
}

pub fn parse_legal_filename(full_path: &str, original_name: &str) -> ParsedLegalMeta {
    parse_legal_filename_with_matcher(full_path, original_name, None)
}

pub fn parse_legal_filename_with_matcher(
    full_path: &str,
    original_name: &str,
    matcher: Option<&MatterMatcher>,
) -> ParsedLegalMeta {
    let hay = format!("{full_path}\n{original_name}");
    let lower = hay.to_lowercase();

    // 1. Infer primary + sibling matter codes dynamically from DB matcher (or generic code fallback)
    let (matter_code, secondary_list) = if let Some(m) = matcher {
        m.match_text(&hay)
    } else {
        (infer_generic_matter_code(&hay), Vec::new())
    };
    let secondary_matters = secondary_list.join(", ");

    // 2. Party role
    let party_role = if hay.contains("原告") || lower.contains("plaintiff") {
        "原告"
    } else if hay.contains("被告") || lower.contains("defendant") {
        "被告"
    } else if hay.contains("第三人") {
        "第三人"
    } else if hay.contains("专利权人") {
        "专利权人"
    } else if hay.contains("请求人") {
        "请求人"
    } else {
        ""
    }
    .to_string();

    // 3. Evidence No & natural numeric sort order
    let mut evidence_no = String::new();
    let mut evidence_sort_num = 999_999i64;
    if let Ok(re) = Regex::new(r"(?:补充)?(证据|反证)\s*(\d+(?:[-－.]\d+)?)") {
        if let Some(caps) = re.captures(original_name) {
            let kind = caps.get(1).map(|m| m.as_str()).unwrap_or("证据");
            let num_raw = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            evidence_no = format!("{kind}{num_raw}");
            let major: i64 = num_raw
                .split(['-', '－', '.'])
                .next()
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(999);
            let minor: i64 = num_raw
                .split(['-', '－', '.'])
                .nth(1)
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            evidence_sort_num = major * 1000 + minor;
        }
    }
    if evidence_no.is_empty() {
        if let Ok(re_ex) = Regex::new(r"(?i)Exhibit\s+([A-Z0-9]+)") {
            if let Some(caps) = re_ex.captures(original_name) {
                let code = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                evidence_no = format!("Exhibit {code}");
                evidence_sort_num = 500_000;
            }
        }
    }

    // 4. Canonical stage folder
    let stage_folder = if hay.contains("通知书")
        || hay.contains("决定书")
        || hay.contains("裁定")
        || hay.contains("判决")
        || hay.contains("传票")
    {
        if !evidence_no.is_empty() {
            "03 证据材料"
        } else {
            "01 官方文书"
        }
    } else if hay.contains("Agreement")
        || hay.contains("Proposal")
        || hay.contains("Engagement")
        || hay.contains("合同")
        || hay.contains("报价")
        || hay.contains("委托书")
        || hay.contains("POA")
    {
        "05 合同与委托手续"
    } else if hay.contains("检测报告")
        || hay.contains("鉴定意见")
        || hay.contains("Reporting")
        || hay.contains("PEM_")
        || hay.contains("侵权分析")
    {
        if !evidence_no.is_empty() {
            "03 证据材料"
        } else {
            "04 检测与技术分析"
        }
    } else if !evidence_no.is_empty()
        || hay.contains("公证书")
        || hay.contains("证据合并")
        || hay.contains("公开文本")
        || hay.contains("口审笔录")
        || hay.contains("GB-T")
        || hay.contains("ASTM")
        || hay.contains("教科书")
    {
        "03 证据材料"
    } else if hay.contains("答复")
        || hay.contains("意见陈述")
        || hay.contains("Application")
        || hay.contains("Brief")
        || hay.contains("Response")
        || hay.contains("代理词")
        || hay.contains("起诉状")
    {
        "02 代理文书"
    } else {
        "06 往来函件与底稿"
    }
    .to_string();

    // 5. Reference No (Court/CNIPA/Appraisal/Patent no)
    let mut refs = Vec::new();
    if let Ok(re_ref) = Regex::new(
        r"(?:\(20\d{2}\)[^\s/()]{2,14}\d+号|（20\d{2}）[^\s/（）]{2,14}\d+号|〔20\d{2}〕\d+号|4W\d{5,8}|第\d{5,7}号|HBL-[0-9-]+|CN\d{6,}[A-Z]?)",
    ) {
        for m in re_ref.find_iter(original_name) {
            let s = m.as_str().to_string();
            if !refs.contains(&s) {
                refs.push(s);
            }
            if refs.len() >= 2 {
                break;
            }
        }
    }
    let doc_reference_no = refs.join(" · ");

    // 6. Form tags (representation/state tags — never fabricated!)
    let mut tags = Vec::new();
    if original_name.contains("已签章") || lower.contains("executed") || lower.contains("signed") {
        tags.push("已签署");
    }
    if original_name.contains("公证书") {
        tags.push("公证");
    }
    if original_name.contains("中文译文") {
        tags.push("附译文");
    }
    if original_name.contains("含封存样品") {
        tags.push("含实物封存");
    }
    if original_name.contains("检测报告") {
        tags.push("检测报告");
    }
    if original_name.contains("鉴定意见") {
        tags.push("鉴定意见");
    }
    if original_name.contains("合并") {
        tags.push("合订本");
    }
    if lower.contains("cn-en") {
        tags.push("中英双语");
    }
    let form_tags = tags.join(", ");

    // 7. Strict explicit YYYY-MM-DD / YYYYMMDD date in filename ONLY (never mtime!)
    let mut doc_date = String::new();
    if let Ok(re_iso) = Regex::new(r"(20\d{2})-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])") {
        if let Some(m) = re_iso.find(original_name) {
            doc_date = m.as_str().to_string();
        }
    }
    if doc_date.is_empty() {
        if let Ok(re_compact) =
            Regex::new(r"(?:^|[^0-9])(20\d{2})(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])(?:[^0-9]|$)")
        {
            if let Some(caps) = re_compact.captures(original_name) {
                doc_date = format!(
                    "{}-{}-{}",
                    caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                    caps.get(2).map(|m| m.as_str()).unwrap_or(""),
                    caps.get(3).map(|m| m.as_str()).unwrap_or(""),
                );
            }
        }
    }

    ParsedLegalMeta {
        matter_code,
        secondary_matters,
        stage_folder,
        party_role,
        evidence_no,
        evidence_sort_num,
        doc_reference_no,
        form_tags,
        doc_date,
    }
}

pub fn build_standard_name_proposal(entry: &DossierEntry) -> String {
    let mut parts = Vec::new();
    if !entry.matter_code.is_empty() {
        parts.push(entry.matter_code.clone());
    }
    if !entry.party_role.is_empty() {
        parts.push(entry.party_role.clone());
    }
    if !entry.evidence_no.is_empty() {
        parts.push(entry.evidence_no.clone());
    }
    let stem = Path::new(&entry.original_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| entry.original_name.clone());
    parts.push(stem);
    if !entry.doc_date.is_empty() && !entry.original_name.contains(&entry.doc_date) {
        parts.push(entry.doc_date.clone());
    }
    let ext = if entry.ext.is_empty() {
        String::new()
    } else {
        format!(".{}", entry.ext)
    };
    format!("{}{}", parts.join(" · "), ext)
}

pub fn compute_sha256_bounded(path: &Path, size_bytes: i64) -> String {
    if size_bytes < 0 || size_bytes > 32 * 1024 * 1024 {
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
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn file_mtime_iso(meta: &fs::Metadata) -> String {
    meta.modified()
        .ok()
        .map(|st| {
            let dt: DateTime<Local> = st.into();
            dt.format("%Y-%m-%d %H:%M").to_string()
        })
        .unwrap_or_default()
}

const DOSSIER_SELECT_COLS: &str =
    "id, source_kind, pepin_file_id, root_id, full_path, parent_rel_dir, original_name,
     ext, size_bytes, file_mtime, sha256, matter_code, secondary_matters, stage_folder,
     party_role, evidence_no, evidence_sort_num, doc_reference_no, form_tags, doc_date,
     starred, notes, path_online, updated_at, pin_label, family_key, version_label, family_detached,
     lang_variant, audience_scope, counterpart_key, translation_status";

pub fn infer_lang_and_audience(original_name: &str) -> (String, String) {
    static RE_BI: OnceLock<Regex> = OnceLock::new();
    let re_bi = RE_BI.get_or_init(|| {
        Regex::new(r"(?i)中英|双语|cn[\-_]en|zh[\-_]en|bilingual").unwrap()
    });
    static RE_EN_EXPLICIT: OnceLock<Regex> = OnceLock::new();
    let re_en_explicit = RE_EN_EXPLICIT.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[_\-\s])(en|eng|english)(?:[_\-\s\.]|$)|英文版?").unwrap()
    });
    static RE_EN_DOC: OnceLock<Regex> = OnceLock::new();
    let re_en_doc = RE_EN_DOC.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[_\-\s])(brief|report|memo|motion|exhibit|response|opinion|summary)(?:[_\-\s\.]|$)").unwrap()
    });
    static RE_CLIENT: OnceLock<Regex> = OnceLock::new();
    let re_client = RE_CLIENT.get_or_init(|| {
        Regex::new(r"(?i)客户汇报|客户确认|客户版|英文版|双周报|client[_\-\s]?(?:report|brief|memo|pack)|(?:^|[_\-\s])en(?:[_\-\s\.]|$)").unwrap()
    });
    static RE_INTERNAL: OnceLock<Regex> = OnceLock::new();
    let re_internal = RE_INTERNAL.get_or_init(|| {
        Regex::new(r"(?i)内部|底稿|草稿|笔记|工作底稿|(?:^|[_\-\s])draft(?:[_\-\s\.]|$)").unwrap()
    });

    let cjk_count = original_name
        .chars()
        .filter(|&c| ('\u{4e00}'..='\u{9fff}').contains(&c))
        .count();
    let ascii_letters = original_name
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .count();

    let lang = if re_bi.is_match(original_name) {
        "BI".to_string()
    } else if re_en_explicit.is_match(original_name)
        || (cjk_count <= 2 && re_en_doc.is_match(original_name))
        || (cjk_count == 0 && ascii_letters >= 4)
        || (cjk_count <= 2 && ascii_letters >= 12)
    {
        "EN".to_string()
    } else {
        "ZH".to_string()
    };

    let audience = if re_internal.is_match(original_name) {
        "internal".to_string()
    } else if re_client.is_match(original_name) || lang == "EN" || lang == "BI" {
        "client".to_string()
    } else {
        "official".to_string()
    };

    (lang, audience)
}

pub fn extract_version_label(original_name: &str) -> String {
    static RE_VER: OnceLock<Regex> = OnceLock::new();
    let re_ver = RE_VER.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^a-z0-9])(r?v\d+(?:\.\d+)?|_r\d+|第\d+版)(?:$|[^a-z0-9])").unwrap()
    });
    let lower = original_name.to_lowercase();
    let mut labels: Vec<String> = Vec::new();
    if let Some(caps) = re_ver.captures(original_name) {
        if let Some(m) = caps.get(1) {
            let norm = m.as_str().trim_start_matches('_').to_uppercase();
            if !norm.is_empty() {
                labels.push(norm);
            }
        }
    }
    for (needle, label) in [
        ("已签章", "签章扫描"),
        ("签章扫描", "签章扫描"),
        ("签字扫描", "签章扫描"),
        ("盖章", "签章扫描"),
        ("countersigned", "签章扫描"),
        ("signed", "签章扫描"),
        ("sealed", "签章扫描"),
        ("清洁版", "清洁版"),
        ("clean", "清洁版"),
        ("修订版", "修订对照"),
        ("redline", "修订对照"),
        ("marked", "修订对照"),
        ("可搜索", "OCR可搜索"),
        ("searchable", "OCR可搜索"),
        ("(ocr)", "OCR可搜索"),
        ("_ocr", "OCR可搜索"),
        ("扫描件", "扫描件"),
        ("副本", "副本"),
    ] {
        if (original_name.contains(needle) || lower.contains(needle))
            && !labels.iter().any(|l| l == label)
        {
            labels.push(label.to_string());
        }
        if labels.len() >= 3 {
            break;
        }
    }
    labels.join(" · ")
}

pub fn compute_family_key(
    entry_id: Option<i64>,
    family_detached: bool,
    matter_code: &str,
    doc_reference_no: &str,
    original_name: &str,
) -> String {
    if family_detached {
        if let Some(id) = entry_id {
            return format!("detached:{id}");
        }
    }
    static RE_NOISE: OnceLock<Vec<Regex>> = OnceLock::new();
    let regexes = RE_NOISE.get_or_init(|| {
        vec![
            Regex::new(r"(?i)[（(]\s*(?:\d+|ocr)\s*[）)]$").unwrap(),
            Regex::new(
                r"(?i)(?:[_.\-\s]*(?:searchable|ocr|clean|redline|marked|countersigned|signed|sealed|final|draft|r?v\d+(?:\.\d+)?|_?r\d+|第\d+版|可搜索版?|签字扫描件?|签章扫描件?|盖章扫描件?|签字版?|签章版?|已签章|扫描件|打印版|电子版|清洁版|定稿版|修订版|修改版|批注版|核对版|副本))+$",
            )
            .unwrap(),
            Regex::new(r"(?:[_.\-\s]*20\d{2}[-_]?(?:0[1-9]|1[0-2])[-_]?(?:0[1-9]|[12]\d|3[01]))+$")
                .unwrap(),
        ]
    });

    let raw_stem = Path::new(original_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| original_name.to_string());
    let mut core = normalize_legal_text(&raw_stem).trim().to_string();
    for _ in 0..3 {
        let prev = core.clone();
        for re in regexes {
            core = re.replace(&core, "").trim().to_string();
        }
        core = core
            .trim_matches(|c: char| matches!(c, '_' | '-' | '.' | ' ' | '·'))
            .to_string();
        if core == prev || core.is_empty() {
            break;
        }
    }
    if core.is_empty() {
        core = normalize_legal_text(&raw_stem).trim().to_string();
    }
    let mc = matter_code.trim();
    if !mc.is_empty() {
        format!("{mc}::{core}")
    } else if doc_reference_no.trim().chars().count() >= 6 {
        format!("ref:{}::{core}", doc_reference_no.trim())
    } else {
        format!("doc::{core}")
    }
}

fn map_dossier_row(r: &Row<'_>) -> rusqlite::Result<DossierEntry> {
    let id: i64 = r.get(0)?;
    let original_name: String = r.get(6)?;
    let matter_code: String = r.get(11)?;
    let doc_reference_no: String = r.get(17)?;
    let family_detached: bool = r.get::<_, i64>(27)? != 0;
    let raw_family: String = r.get(25)?;
    let raw_version: String = r.get(26)?;
    let version_label = if raw_version.is_empty() {
        extract_version_label(&original_name)
    } else {
        raw_version
    };
    let family_key = if family_detached {
        format!("detached:{id}")
    } else if raw_family.is_empty() {
        compute_family_key(Some(id), false, &matter_code, &doc_reference_no, &original_name)
    } else {
        raw_family
    };
    let raw_lang: String = r.get(28)?;
    let raw_audience: String = r.get(29)?;
    let (inf_lang, inf_aud) = infer_lang_and_audience(&original_name);
    let lang_variant = if raw_lang.is_empty() { inf_lang } else { raw_lang };
    let audience_scope = if raw_audience.is_empty() {
        inf_aud
    } else {
        raw_audience
    };

    let mut e = DossierEntry {
        id,
        source_kind: r.get(1)?,
        pepin_file_id: r.get(2)?,
        root_id: r.get(3)?,
        full_path: r.get(4)?,
        parent_rel_dir: r.get(5)?,
        original_name,
        ext: r.get(7)?,
        size_bytes: r.get(8)?,
        file_mtime: r.get(9)?,
        sha256: r.get(10)?,
        matter_code,
        secondary_matters: r.get(12)?,
        stage_folder: r.get(13)?,
        party_role: r.get(14)?,
        evidence_no: r.get(15)?,
        evidence_sort_num: r.get(16)?,
        doc_reference_no,
        form_tags: r.get(18)?,
        doc_date: r.get(19)?,
        starred: r.get::<_, i64>(20)? != 0,
        notes: r.get(21)?,
        path_online: r.get::<_, i64>(22)? != 0,
        updated_at: r.get(23)?,
        pin_label: r.get(24)?,
        family_key,
        version_label,
        family_detached,
        lang_variant,
        audience_scope,
        counterpart_key: r.get(30)?,
        translation_status: r.get(31)?,
        shared_count: 1,
        shared_matters: Vec::new(),
        standard_name_proposal: String::new(),
        family_count: 1,
        family_exts: Vec::new(),
        family_members: Vec::new(),
        counterpart_entry_id: None,
        counterpart_name: String::new(),
    };
    e.standard_name_proposal = build_standard_name_proposal(&e);
    Ok(e)
}

pub fn backfill_family_and_version_if_empty(wb: &Connection) -> Result<usize> {
    let needs: Option<i64> = wb
        .query_row(
            "SELECT 1 FROM dossier_entries WHERE family_key = '' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if needs.is_none() {
        return Ok(0);
    }
    let rows = {
        let mut stmt = wb.prepare(
            "SELECT id, matter_code, doc_reference_no, original_name, version_label, family_detached
             FROM dossier_entries WHERE family_key = ''",
        )?;
        let collected = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)? != 0,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        collected
    };
    let count = rows.len();
    let tx = wb.unchecked_transaction()?;
    {
        let mut upd = tx.prepare(
            "UPDATE dossier_entries SET family_key = ?1, version_label = ?2 WHERE id = ?3",
        )?;
        for (id, mc, doc_ref, orig, cur_ver, detached) in rows {
            let fk = compute_family_key(Some(id), detached, &mc, &doc_ref, &orig);
            let vl = if cur_ver.is_empty() {
                extract_version_label(&orig)
            } else {
                cur_ver
            };
            upd.execute(params![fk, vl, id])?;
        }
    }
    tx.commit()?;
    Ok(count)
}

pub fn list_roots(wb: &Connection) -> Result<Vec<DossierRoot>> {
    let mut stmt = wb.prepare(
        "SELECT r.id, r.label, r.root_path, r.kind, r.default_matter_code, r.enabled, r.last_scanned_at,
                (SELECT COUNT(*) FROM dossier_entries e WHERE e.root_id = r.id) AS entry_count,
                r.sync_key, r.cloud_provider, r.last_sync_summary_json
         FROM dossier_roots r ORDER BY r.id ASC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            let root_path: String = r.get(2)?;
            let online = Path::new(&root_path).exists();
            Ok(DossierRoot {
                id: r.get(0)?,
                label: r.get(1)?,
                root_path,
                kind: r.get(3)?,
                default_matter_code: r.get(4)?,
                enabled: r.get::<_, i64>(5)? != 0,
                online,
                last_scanned_at: r.get(6)?,
                entry_count: r.get(7)?,
                sync_key: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                cloud_provider: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                last_sync_summary_json: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn upsert_dossier_entry_from_disk(
    wb: &Connection,
    source_kind: &str,
    pepin_file_id: Option<i64>,
    root_id: Option<i64>,
    full_path: &str,
    parent_rel_dir: &str,
    original_name: &str,
    default_matter_code: &str,
    pepin_category_hint: Option<&str>,
    pepin_notes_hint: Option<&str>,
    matcher: Option<&MatterMatcher>,
) -> Result<()> {
    let p = Path::new(full_path);
    let path_online = p.exists();
    let ext = p
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let (size_bytes, mtime) = if let Ok(md) = fs::metadata(p) {
        (md.len() as i64, file_mtime_iso(&md))
    } else {
        (0, String::new())
    };

    let existing: Option<(i64, i64, String, String, String, String, bool)> = wb
        .query_row(
            "SELECT id, size_bytes, file_mtime, sha256, matter_code, secondary_matters, family_detached FROM dossier_entries WHERE full_path = ?1",
            params![full_path],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get::<_, i64>(6)? != 0,
                ))
            },
        )
        .optional()?;

    let sha256 = if let Some((_, old_size, old_mtime, old_sha, _, _, _)) = &existing {
        if *old_size == size_bytes && *old_mtime == mtime && !old_sha.is_empty() {
            old_sha.clone()
        } else if path_online {
            compute_sha256_bounded(p, size_bytes)
        } else {
            old_sha.clone()
        }
    } else if path_online {
        compute_sha256_bounded(p, size_bytes)
    } else {
        String::new()
    };

    let mut parsed = parse_legal_filename_with_matcher(full_path, original_name, matcher);
    if parsed.matter_code.is_empty() && !default_matter_code.is_empty() {
        parsed.matter_code = default_matter_code.to_string();
    }
    let version_label = extract_version_label(original_name);

    let now = now_iso();
    if let Some((id, _, _, _, cur_matter, cur_secondary, detached)) = existing {
        let next_matter = if cur_matter.trim().is_empty() && !parsed.matter_code.is_empty() {
            parsed.matter_code
        } else {
            cur_matter
        };
        let next_secondary = if cur_secondary.trim().is_empty() && !parsed.secondary_matters.is_empty() {
            parsed.secondary_matters
        } else {
            cur_secondary
        };
        let family_key = compute_family_key(
            Some(id),
            detached,
            &next_matter,
            &parsed.doc_reference_no,
            original_name,
        );
        wb.execute(
            "UPDATE dossier_entries SET
                source_kind = COALESCE(NULLIF(?1, ''), source_kind),
                pepin_file_id = COALESCE(?2, pepin_file_id),
                root_id = COALESCE(?3, root_id),
                parent_rel_dir = ?4,
                size_bytes = CASE WHEN ?5 > 0 THEN ?5 ELSE size_bytes END,
                file_mtime = CASE WHEN ?6 != '' THEN ?6 ELSE file_mtime END,
                sha256 = CASE WHEN ?7 != '' THEN ?7 ELSE sha256 END,
                path_online = ?8,
                matter_code = ?9,
                secondary_matters = ?10,
                family_key = ?11,
                version_label = CASE WHEN version_label = '' THEN ?12 ELSE version_label END,
                updated_at = ?13
             WHERE id = ?14",
            params![
                source_kind,
                pepin_file_id,
                root_id,
                parent_rel_dir,
                size_bytes,
                mtime,
                sha256,
                if path_online { 1 } else { 0 },
                next_matter,
                next_secondary,
                family_key,
                version_label,
                now,
                id
            ],
        )?;
        return Ok(());
    }

    if let Some(cat) = pepin_category_hint {
        if cat == "合同与报价" {
            parsed.stage_folder = "05 合同与委托手续".into();
        } else if cat == "官方文书" {
            parsed.stage_folder = "01 官方文书".into();
        } else if cat == "代理文书" {
            parsed.stage_folder = "02 代理文书".into();
        } else if cat == "检测报告" {
            parsed.stage_folder = "04 检测与技术分析".into();
        }
    }

    let family_key = compute_family_key(
        None,
        false,
        &parsed.matter_code,
        &parsed.doc_reference_no,
        original_name,
    );
    let (inf_lang, inf_audience) = infer_lang_and_audience(original_name);

    wb.execute(
        "INSERT INTO dossier_entries (
            source_kind, pepin_file_id, root_id, full_path, parent_rel_dir, original_name, ext,
            size_bytes, file_mtime, sha256, matter_code, secondary_matters, stage_folder,
            party_role, evidence_no, evidence_sort_num, doc_reference_no, form_tags, doc_date,
            starred, notes, path_online, updated_at, pin_label, family_key, version_label, family_detached,
            lang_variant, audience_scope
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7,
            ?8, ?9, ?10, ?11, ?12, ?13,
            ?14, ?15, ?16, ?17, ?18, ?19,
            0, ?20, ?21, ?22, '', ?23, ?24, 0,
            ?25, ?26
        )",
        params![
            source_kind,
            pepin_file_id,
            root_id,
            full_path,
            parent_rel_dir,
            original_name,
            ext,
            size_bytes,
            mtime,
            sha256,
            parsed.matter_code,
            parsed.secondary_matters,
            parsed.stage_folder,
            parsed.party_role,
            parsed.evidence_no,
            parsed.evidence_sort_num,
            parsed.doc_reference_no,
            parsed.form_tags,
            parsed.doc_date,
            pepin_notes_hint.unwrap_or(""),
            if path_online { 1 } else { 0 },
            now,
            family_key,
            version_label,
            inf_lang,
            inf_audience
        ],
    )?;
    Ok(())
}

fn load_root_manifest_sha(base: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for cand in [
        base.join(".卷宗控制").join("manifest.jsonl"),
        base.join("manifest.jsonl"),
    ] {
        let Ok(file) = File::open(&cand) else {
            continue;
        };
        let reader = BufReader::new(file);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };
            let sha = v
                .get("sha256")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if sha.len() < 16 {
                continue;
            }
            for k in ["rel_path", "current_path", "path"] {
                if let Some(p) = v.get(k).and_then(|s| s.as_str()) {
                    let norm = p.trim().replace('\\', "/");
                    if !norm.is_empty() {
                        map.insert(norm, sha.clone());
                    }
                }
            }
        }
        if !map.is_empty() {
            break;
        }
    }
    map
}

fn compute_sha256_up_to(path: &Path, size_bytes: i64, limit_bytes: i64) -> String {
    if size_bytes < 0 || size_bytes > limit_bytes {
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
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

pub fn sync_with_connections(
    wb: &Connection,
    pepin: &Connection,
    default_root: Option<&Path>,
    pepin_files_dir: &Path,
) -> Result<DossierSummary> {
    // 1. Auto-register local MynaLibrary subdirectories on first launch if present
    if let Some(def_root) = default_root {
        if def_root.exists() {
            let mut registered_child = false;
            if let Ok(rd) = fs::read_dir(def_root) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if p.is_dir() {
                        let name = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .trim();
                        if !name.is_empty() && !name.starts_with('.') {
                            let label = format!("本地证据库 ({name})");
                            let root_str = p.to_string_lossy().to_string();
                            wb.execute(
                                "INSERT OR IGNORE INTO dossier_roots (label, root_path, kind, default_matter_code, enabled, last_scanned_at)
                                 VALUES (?1, ?2, 'registered', '', 1, '')",
                                params![label, root_str],
                            )?;
                            registered_child = true;
                        }
                    }
                }
            }
            if !registered_child {
                let root_str = def_root.to_string_lossy().to_string();
                wb.execute(
                    "INSERT OR IGNORE INTO dossier_roots (label, root_path, kind, default_matter_code, enabled, last_scanned_at)
                     VALUES ('本地证据库 (MynaLibrary)', ?1, 'registered', '', 1, '')",
                    params![root_str],
                )?;
            }
        }
    }

    let matcher = MatterMatcher::from_conn(pepin).ok();

    // 2. Sync Pepin's matter_files
    {
        let mut stmt = pepin.prepare(
            "SELECT f.id, m.matter_code, f.category, f.original_name, f.stored_rel_path, f.external_path, f.notes
             FROM matter_files f JOIN matters m ON m.id = f.matter_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        for r in rows {
            let (fid, mc, cat, orig, rel, ext_path, notes) = r?;
            let resolved = if !ext_path.trim().is_empty() {
                ext_path
            } else if !rel.trim().is_empty() {
                pepin_files_dir.join(rel).to_string_lossy().to_string()
            } else {
                continue;
            };
            upsert_dossier_entry_from_disk(
                wb,
                "pepin",
                Some(fid),
                None,
                &resolved,
                "",
                &orig,
                &mc,
                Some(&cat),
                Some(&notes),
                matcher.as_ref(),
            )?;
        }
    }

    // 3. Walk all enabled registered external roots (transactional, zero-copy, NAS-offline safe)
    let roots = list_roots(wb)?;
    for root in roots {
        if !root.enabled {
            continue;
        }
        if !root.online {
            // Preserve all catalog metadata, stars, pins, and collections when NAS is disconnected!
            wb.execute(
                "UPDATE dossier_entries SET path_online = 0 WHERE root_id = ?1 AND path_online != 0",
                params![root.id],
            )?;
            continue;
        }

        struct CachedRootEntry {
            id: i64,
            rel_dir: String,
            size_bytes: i64,
            file_mtime: String,
            sha256: String,
            matter_code: String,
            secondary_matters: String,
            path_online: bool,
            family_key: String,
            family_detached: bool,
        }

        let mut existing_map: HashMap<String, CachedRootEntry> = HashMap::new();
        {
            let mut stmt = wb.prepare(
                "SELECT id, full_path, parent_rel_dir, size_bytes, file_mtime, sha256,
                        matter_code, secondary_matters, path_online, family_key, family_detached
                 FROM dossier_entries WHERE root_id = ?1",
            )?;
            let rows = stmt.query_map(params![root.id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, i64>(8)? != 0,
                    r.get::<_, String>(9)?,
                    r.get::<_, i64>(10)? != 0,
                ))
            })?;
            for r in rows {
                let (id, full_path, rel_dir, size_bytes, file_mtime, sha256, matter_code, secondary_matters, path_online, family_key, family_detached) = r?;
                existing_map.insert(
                    full_path,
                    CachedRootEntry {
                        id,
                        rel_dir,
                        size_bytes,
                        file_mtime,
                        sha256,
                        matter_code,
                        secondary_matters,
                        path_online,
                        family_key,
                        family_detached,
                    },
                );
            }
        }

        let base = Path::new(&root.root_path);
        let manifest_shas = load_root_manifest_sha(base);
        let now = now_iso();
        let mut seen_paths: HashSet<String> = HashSet::new();

        let tx = wb.unchecked_transaction()?;
        {
            let mut stmt_ins = tx.prepare(
                "INSERT INTO dossier_entries (
                    source_kind, pepin_file_id, root_id, full_path, parent_rel_dir, original_name, ext,
                    size_bytes, file_mtime, sha256, matter_code, secondary_matters, stage_folder,
                    party_role, evidence_no, evidence_sort_num, doc_reference_no, form_tags, doc_date,
                    starred, notes, path_online, updated_at, pin_label, family_key, version_label, family_detached,
                    lang_variant, audience_scope
                 ) VALUES (
                    'root', NULL, ?1, ?2, ?3, ?4, ?5,
                    ?6, ?7, ?8, ?9, ?10, ?11,
                    ?12, ?13, ?14, ?15, ?16, ?17,
                    0, '', 1, ?18, '', ?19, ?20, 0,
                    ?21, ?22
                 )
                 ON CONFLICT(full_path) DO UPDATE SET
                    root_id = excluded.root_id,
                    parent_rel_dir = excluded.parent_rel_dir,
                    size_bytes = excluded.size_bytes,
                    file_mtime = excluded.file_mtime,
                    sha256 = CASE WHEN excluded.sha256 != '' THEN excluded.sha256 ELSE dossier_entries.sha256 END,
                    path_online = 1,
                    updated_at = excluded.updated_at",
            )?;
            let mut stmt_upd = tx.prepare(
                "UPDATE dossier_entries SET
                    parent_rel_dir = ?1,
                    size_bytes = ?2,
                    file_mtime = ?3,
                    sha256 = ?4,
                    path_online = 1,
                    matter_code = ?5,
                    secondary_matters = ?6,
                    family_key = ?7,
                    version_label = CASE WHEN version_label = '' THEN ?8 ELSE version_label END,
                    updated_at = ?9
                 WHERE id = ?10",
            )?;

            for entry in WalkDir::new(base)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| {
                    let name = e.file_name().to_string_lossy();
                    e.depth() == 0 || !name.starts_with('.')
                })
                .take(50_000)
            {
                let Ok(de) = entry else {
                    continue;
                };
                if !de.file_type().is_file() {
                    continue;
                }
                let p = de.path();
                let orig = de.file_name().to_string_lossy().to_string();
                let rel_parent = p
                    .parent()
                    .and_then(|par| par.strip_prefix(base).ok())
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let rel_full = p
                    .strip_prefix(base)
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let full = p.to_string_lossy().to_string();
                seen_paths.insert(full.clone());

                let (size_bytes, mtime) = if let Ok(md) = fs::metadata(p) {
                    (md.len() as i64, file_mtime_iso(&md))
                } else {
                    (0, String::new())
                };

                if let Some(cached) = existing_map.get(&full) {
                    let unchanged = cached.size_bytes == size_bytes
                        && cached.file_mtime == mtime
                        && cached.path_online
                        && cached.rel_dir == rel_parent
                        && !cached.family_key.is_empty();
                    if unchanged {
                        continue;
                    }
                    let manifest_sha = manifest_shas
                        .get(&rel_full)
                        .or_else(|| manifest_shas.get(&full))
                        .cloned();
                    let sha = if let Some(ms) = manifest_sha {
                        ms
                    } else if cached.size_bytes == size_bytes
                        && cached.file_mtime == mtime
                        && !cached.sha256.is_empty()
                    {
                        cached.sha256.clone()
                    } else {
                        compute_sha256_up_to(p, size_bytes, 4 * 1024 * 1024)
                    };
                    let mut parsed = parse_legal_filename_with_matcher(&full, &orig, matcher.as_ref());
                    if parsed.matter_code.is_empty() && !root.default_matter_code.is_empty() {
                        parsed.matter_code = root.default_matter_code.clone();
                    }
                    let next_mc = if cached.matter_code.trim().is_empty() {
                        parsed.matter_code
                    } else {
                        cached.matter_code.clone()
                    };
                    let next_sec = if cached.secondary_matters.trim().is_empty() {
                        parsed.secondary_matters
                    } else {
                        cached.secondary_matters.clone()
                    };
                    let fk = if cached.family_detached {
                        format!("detached:{}", cached.id)
                    } else if cached.family_key.is_empty() {
                        compute_family_key(Some(cached.id), false, &next_mc, &parsed.doc_reference_no, &orig)
                    } else {
                        cached.family_key.clone()
                    };
                    let vl = extract_version_label(&orig);
                    let _ = stmt_upd.execute(params![
                        rel_parent,
                        size_bytes,
                        mtime,
                        sha,
                        next_mc,
                        next_sec,
                        fk,
                        vl,
                        now,
                        cached.id
                    ]);
                } else {
                    let ext = p
                        .extension()
                        .map(|s| s.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    let sha = manifest_shas
                        .get(&rel_full)
                        .or_else(|| manifest_shas.get(&full))
                        .cloned()
                        .unwrap_or_else(|| compute_sha256_up_to(p, size_bytes, 4 * 1024 * 1024));
                    let mut parsed = parse_legal_filename_with_matcher(&full, &orig, matcher.as_ref());
                    if parsed.matter_code.is_empty() && !root.default_matter_code.is_empty() {
                        parsed.matter_code = root.default_matter_code.clone();
                    }
                    let fk = compute_family_key(
                        None,
                        false,
                        &parsed.matter_code,
                        &parsed.doc_reference_no,
                        &orig,
                    );
                    let vl = extract_version_label(&orig);
                    let (inf_lang, inf_aud) = infer_lang_and_audience(&orig);
                    let _ = stmt_ins.execute(params![
                        root.id,
                        full,
                        rel_parent,
                        orig,
                        ext,
                        size_bytes,
                        mtime,
                        sha,
                        parsed.matter_code,
                        parsed.secondary_matters,
                        parsed.stage_folder,
                        parsed.party_role,
                        parsed.evidence_no,
                        parsed.evidence_sort_num,
                        parsed.doc_reference_no,
                        parsed.form_tags,
                        parsed.doc_date,
                        now,
                        fk,
                        vl,
                        inf_lang,
                        inf_aud
                    ]);
                }
            }

            // Mark entries missing from this online root as offline without destroying user annotations
            let mut stmt_miss =
                tx.prepare("UPDATE dossier_entries SET path_online = 0 WHERE id = ?1")?;
            for (old_path, cached) in existing_map {
                if !seen_paths.contains(&old_path) && cached.path_online {
                    let _ = stmt_miss.execute(params![cached.id]);
                }
            }
        }
        tx.execute(
            "UPDATE dossier_roots SET last_scanned_at = ?1 WHERE id = ?2",
            params![now, root.id],
        )?;
        tx.commit()?;
    }

    get_dossier_summary(wb)
}

pub fn sync_all_dossier_sources(config: &AppConfig) -> Result<DossierSummary> {
    let wb = open_workbench_conn(&config.workbench_db_path)?;
    let pepin = open_conn(&config.db_path)?;
    let pepin_files = config.db_path.parent().unwrap_or(&config.pepin_root).join("files");
    sync_with_connections(
        &wb,
        &pepin,
        Some(&config.myna_library_root),
        &pepin_files,
    )
}

pub fn normalize_rel_dir(raw: &str) -> String {
    raw.trim()
        .replace('\\', "/")
        .trim_matches('/')
        .to_string()
}

fn matches_ext_filter(ext: &str, ext_filter: &str) -> bool {
    match ext_filter {
        "" | "all" => true,
        "pdf" => ext == "pdf",
        "word" => matches!(ext, "doc" | "docx" | "rtf"),
        "sheet_slide" => matches!(ext, "xls" | "xlsx" | "csv" | "ppt" | "pptx"),
        "archive" => matches!(ext, "zip" | "rar" | "7z" | "tar" | "gz"),
        "image" => matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "tif" | "tiff"),
        other => ext.eq_ignore_ascii_case(other),
    }
}

fn load_shared_sha_map(wb: &Connection) -> Result<HashMap<String, (i64, Vec<String>)>> {
    let mut raw: HashMap<String, Vec<String>> = HashMap::new();
    let mut stmt = wb.prepare(
        "SELECT sha256, matter_code
         FROM dossier_entries
         WHERE sha256 IN (
             SELECT sha256 FROM dossier_entries
             WHERE sha256 != ''
             GROUP BY sha256
             HAVING COUNT(*) > 1
         )",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for r in rows {
        let (sha, mc) = r?;
        raw.entry(sha)
            .or_default()
            .push(if mc.trim().is_empty() {
                "未归案".into()
            } else {
                mc
            });
    }
    let mut out = HashMap::with_capacity(raw.len());
    for (sha, list) in raw {
        let count = list.len() as i64;
        let mut uniq = list;
        uniq.sort();
        uniq.dedup();
        out.insert(sha, (count, uniq));
    }
    Ok(out)
}

fn apply_shared_sha_info(entries: &mut [DossierEntry], shared_map: &HashMap<String, (i64, Vec<String>)>) {
    for e in entries.iter_mut() {
        if let Some((cnt, matters)) = shared_map.get(&e.sha256) {
            e.shared_count = *cnt;
            e.shared_matters = matters.clone();
        }
    }
}

fn sort_dossier_slice(entries: &mut [DossierEntry], sort_by: &str) {
    match sort_by {
        "recent" => entries.sort_by(|a, b| {
            b.file_mtime
                .cmp(&a.file_mtime)
                .then_with(|| a.original_name.cmp(&b.original_name))
        }),
        "name" => entries.sort_by(|a, b| a.original_name.cmp(&b.original_name)),
        "size" => entries.sort_by(|a, b| {
            b.size_bytes
                .cmp(&a.size_bytes)
                .then_with(|| a.original_name.cmp(&b.original_name))
        }),
        _ => entries.sort_by(|a, b| {
            a.matter_code
                .cmp(&b.matter_code)
                .then_with(|| a.party_role.cmp(&b.party_role))
                .then_with(|| a.evidence_sort_num.cmp(&b.evidence_sort_num))
                .then_with(|| a.original_name.cmp(&b.original_name))
        }),
    }
}

fn family_rep_score(e: &DossierEntry) -> i32 {
    let mut s = 0i32;
    if e.pin_label == "定稿提交" {
        s += 200;
    }
    if e.starred {
        s += 120;
    }
    if !e.pin_label.is_empty() {
        s += 80;
    }
    if e.path_online {
        s += 50;
    }
    if e.ext == "pdf" {
        s += 40;
    } else if matches!(e.ext.as_str(), "docx" | "doc") {
        s += 25;
    }
    if e.version_label.contains("签章") || e.version_label.contains("清洁版") {
        s += 15;
    }
    s
}

fn matches_tokens(e: &DossierEntry, tokens: &[String]) -> bool {
    if tokens.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} {} {} {} {} {} {} {} {} {} {} {}",
        e.original_name,
        e.matter_code,
        e.secondary_matters,
        e.evidence_no,
        e.doc_reference_no,
        e.form_tags,
        e.party_role,
        e.pin_label,
        e.version_label,
        e.lang_variant,
        e.audience_scope,
        e.notes,
        e.parent_rel_dir
    )
    .to_lowercase();
    tokens.iter().all(|tok| hay.contains(tok))
}

fn enrich_counterparts(wb: &Connection, entries: &mut [DossierEntry]) -> Result<()> {
    let keys: Vec<String> = entries
        .iter()
        .map(|e| e.counterpart_key.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if keys.is_empty() {
        return Ok(());
    }

    #[derive(Clone)]
    struct PairRow {
        id: i64,
        original_name: String,
        lang_variant: String,
        file_mtime: String,
    }

    let mut by_key: HashMap<String, Vec<PairRow>> = HashMap::new();
    {
        let mut stmt = wb.prepare(
            "SELECT id, counterpart_key, original_name, lang_variant, file_mtime
             FROM dossier_entries
             WHERE counterpart_key != ''",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        for r in rows {
            let (id, key, orig, lang, mtime) = r?;
            if keys.iter().any(|k| k == &key) {
                by_key.entry(key).or_default().push(PairRow {
                    id,
                    original_name: orig,
                    lang_variant: lang,
                    file_mtime: mtime,
                });
            }
        }
    }

    let mut auto_outdated_ids: Vec<i64> = Vec::new();
    for e in entries.iter_mut() {
        if e.counterpart_key.trim().is_empty() {
            continue;
        }
        if let Some(group) = by_key.get(&e.counterpart_key) {
            if let Some(twin) = group.iter().find(|p| p.id != e.id) {
                e.counterpart_entry_id = Some(twin.id);
                e.counterpart_name = twin.original_name.clone();
                // If this entry is an EN counterpart marked 'synced' and its ZH source is strictly newer, flag outdated.
                if (e.lang_variant == "EN" || twin.lang_variant == "ZH")
                    && !twin.file_mtime.is_empty()
                    && !e.file_mtime.is_empty()
                    && twin.file_mtime > e.file_mtime
                    && e.translation_status == "synced"
                {
                    e.translation_status = "outdated".to_string();
                    auto_outdated_ids.push(e.id);
                }
            }
        }
    }

    if !auto_outdated_ids.is_empty() {
        for eid in auto_outdated_ids {
            let _ = wb.execute(
                "UPDATE dossier_entries SET translation_status = 'outdated' WHERE id = ?1 AND translation_status = 'synced'",
                params![eid],
            );
        }
    }
    Ok(())
}

pub fn link_bilingual_pair(wb: &Connection, zh_entry_id: i64, en_entry_id: i64) -> Result<String> {
    if zh_entry_id == en_entry_id {
        return Err(anyhow!("请选择两份不同的文件进行中英对照关联"));
    }
    let zh = get_entry_by_id(wb, zh_entry_id)?;
    let en = get_entry_by_id(wb, en_entry_id)?;
    let pair_key = format!(
        "pair-{}-{}",
        zh_entry_id.min(en_entry_id),
        zh_entry_id.max(en_entry_id)
    );
    let outdated = !zh.file_mtime.is_empty()
        && !en.file_mtime.is_empty()
        && zh.file_mtime > en.file_mtime;
    let status = if outdated { "outdated" } else { "synced" };
    let now = now_iso();

    wb.execute(
        "UPDATE dossier_entries
         SET counterpart_key = ?1,
             lang_variant = CASE WHEN lang_variant = '' THEN 'ZH' ELSE lang_variant END,
             translation_status = ?2,
             updated_at = ?3
         WHERE id = ?4",
        params![pair_key, status, now, zh_entry_id],
    )?;
    wb.execute(
        "UPDATE dossier_entries
         SET counterpart_key = ?1,
             lang_variant = 'EN',
             audience_scope = CASE WHEN audience_scope = 'internal' THEN audience_scope ELSE 'client' END,
             translation_status = ?2,
             updated_at = ?3
         WHERE id = ?4",
        params![pair_key, status, now, en_entry_id],
    )?;
    Ok(pair_key)
}

pub fn unlink_bilingual_pair(wb: &Connection, entry_id: i64) -> Result<()> {
    let cur_key: String = wb
        .query_row(
            "SELECT counterpart_key FROM dossier_entries WHERE id = ?1",
            params![entry_id],
            |r| r.get(0),
        )
        .unwrap_or_default();
    let now = now_iso();
    if !cur_key.trim().is_empty() {
        wb.execute(
            "UPDATE dossier_entries
             SET counterpart_key = '',
                 translation_status = CASE WHEN translation_status IN ('synced', 'outdated') THEN '' ELSE translation_status END,
                 updated_at = ?1
             WHERE counterpart_key = ?2",
            params![now, cur_key],
        )?;
    } else {
        wb.execute(
            "UPDATE dossier_entries SET counterpart_key = '', updated_at = ?1 WHERE id = ?2",
            params![now, entry_id],
        )?;
    }
    Ok(())
}

pub fn list_dossier_entries(
    wb: &Connection,
    matter_code: Option<&str>,
    stage_folder: Option<&str>,
    party_role: Option<&str>,
    smart_view: Option<&str>, // "all" | "unfiled" | "evidence" | "starred" | "pinned" | "shared" | "offline"
    search: Option<&str>,
    sort_by: Option<&str>, // "evidence" | "recent" | "name" | "size"
) -> Result<Vec<DossierEntry>> {
    let _ = backfill_family_and_version_if_empty(wb);
    let sql = format!("SELECT {DOSSIER_SELECT_COLS} FROM dossier_entries");
    let mut stmt = wb.prepare(&sql)?;
    let mut entries: Vec<DossierEntry> = stmt
        .query_map([], map_dossier_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let shared_map = load_shared_sha_map(wb)?;
    apply_shared_sha_info(&mut entries, &shared_map);
    let _ = enrich_counterparts(wb, &mut entries);

    let tokens: Vec<String> = search
        .unwrap_or("")
        .split_whitespace()
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut filtered: Vec<DossierEntry> = entries
        .into_iter()
        .filter(|e| {
            if let Some(mc) = matter_code {
                if !mc.is_empty() && e.matter_code != mc && !e.secondary_matters.contains(mc) {
                    return false;
                }
            }
            if let Some(sf) = stage_folder {
                if !sf.is_empty() && e.stage_folder != sf {
                    return false;
                }
            }
            if let Some(pr) = party_role {
                if !pr.is_empty() && e.party_role != pr {
                    return false;
                }
            }
            match smart_view.unwrap_or("all") {
                "unfiled" if !e.matter_code.is_empty() => return false,
                "evidence" if e.evidence_no.is_empty() && e.stage_folder != "03 证据材料" => {
                    return false
                }
                "starred" if !e.starred => return false,
                "pinned" if e.pin_label.is_empty() => return false,
                "shared" if e.shared_count <= 1 => return false,
                "offline" if e.path_online => return false,
                "bilingual_gap"
                    if e.translation_status != "needed" && e.translation_status != "outdated" =>
                {
                    return false
                }
                _ => {}
            }
            matches_tokens(e, &tokens)
        })
        .collect();

    sort_dossier_slice(&mut filtered, sort_by.unwrap_or("evidence"));
    Ok(filtered)
}

pub fn query_dossier_page(wb: &Connection, req: &DossierQueryRequest) -> Result<DossierPageResult> {
    let _ = backfill_family_and_version_if_empty(wb);
    let shared_map = load_shared_sha_map(wb)?;

    let collection_order: Option<HashMap<i64, i64>> = if let Some(cid) = req.collection_id {
        let mut cstmt = wb.prepare(
            "SELECT entry_id, sort_order FROM dossier_collection_items WHERE collection_id = ?1",
        )?;
        let rows = cstmt.query_map(params![cid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        let mut map = HashMap::new();
        for r in rows {
            let (eid, ord) = r?;
            map.insert(eid, ord);
        }
        Some(map)
    } else {
        None
    };

    // Build indexed SQL prefilter clauses (all values stay in bound params!)
    let mut clauses: Vec<&'static str> = Vec::new();
    let mut bound: Vec<rusqlite::types::Value> = Vec::new();

    if let Some(rid) = req.root_id {
        clauses.push("root_id = ?");
        bound.push(rid.into());
    }
    if let Some(ref sf) = req.stage_folder {
        if !sf.is_empty() {
            clauses.push("stage_folder = ?");
            bound.push(sf.clone().into());
        }
    }
    if let Some(ref pr) = req.party_role {
        if !pr.is_empty() {
            clauses.push("party_role = ?");
            bound.push(pr.clone().into());
        }
    }
    if let Some(ref pin) = req.pin_label {
        if !pin.is_empty() {
            clauses.push("pin_label = ?");
            bound.push(pin.clone().into());
        }
    }
    match req.smart_view.as_deref().unwrap_or("all") {
        "unfiled" => clauses.push("matter_code = ''"),
        "starred" => clauses.push("starred = 1"),
        "pinned" => clauses.push("pin_label != ''"),
        "offline" => clauses.push("path_online = 0"),
        "evidence" => clauses.push("(evidence_no != '' OR stage_folder = '03 证据材料')"),
        "bilingual_gap" => clauses.push("translation_status IN ('needed', 'outdated')"),
        _ => {}
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let sql = format!("SELECT {DOSSIER_SELECT_COLS} FROM dossier_entries{where_sql}");
    let mut stmt = wb.prepare(&sql)?;
    let mut candidates: Vec<DossierEntry> = stmt
        .query_map(rusqlite::params_from_iter(bound.iter()), map_dossier_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    apply_shared_sha_info(&mut candidates, &shared_map);
    let _ = enrich_counterparts(wb, &mut candidates);

    let mc_filter = req.matter_code.as_deref().unwrap_or("").trim();
    let ext_filter = req.ext_filter.as_deref().unwrap_or("").trim().to_lowercase();
    let lang_filter = req.lang_filter.as_deref().unwrap_or("").trim().to_uppercase();
    let smart_view = req.smart_view.as_deref().unwrap_or("all");
    let tokens: Vec<String> = req
        .search
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    // Filter everything except folder prefix first so subfolder counts reflect current filters!
    let mut scoped: Vec<DossierEntry> = candidates
        .into_iter()
        .filter(|e| {
            if let Some(ref c_map) = collection_order {
                if !c_map.contains_key(&e.id) {
                    return false;
                }
            }
            if !mc_filter.is_empty()
                && e.matter_code != mc_filter
                && !e.secondary_matters.contains(mc_filter)
            {
                return false;
            }
            if smart_view == "shared" && e.shared_count <= 1 {
                return false;
            }
            if !ext_filter.is_empty() && !matches_ext_filter(&e.ext, &ext_filter) {
                return false;
            }
            if !lang_filter.is_empty() && lang_filter != "ALL" && e.lang_variant != lang_filter {
                return false;
            }
            matches_tokens(e, &tokens)
        })
        .collect();

    let norm_prefix = normalize_rel_dir(req.rel_dir_prefix.as_deref().unwrap_or(""));
    let prefix_slash = if norm_prefix.is_empty() {
        String::new()
    } else {
        format!("{norm_prefix}/")
    };

    let mut folder_agg: BTreeMap<(String, String), usize> = BTreeMap::new();
    for e in &scoped {
        let norm_rel = normalize_rel_dir(&e.parent_rel_dir);
        if norm_prefix.is_empty() {
            if !norm_rel.is_empty() {
                if let Some(first) = norm_rel.split('/').next().filter(|s| !s.is_empty()) {
                    *folder_agg
                        .entry((first.to_string(), first.to_string()))
                        .or_insert(0) += 1;
                }
            }
        } else if let Some(rest) = norm_rel.strip_prefix(&prefix_slash) {
            if let Some(first) = rest.split('/').next().filter(|s| !s.is_empty()) {
                let child_rel = format!("{norm_prefix}/{first}");
                *folder_agg
                    .entry((child_rel, first.to_string()))
                    .or_insert(0) += 1;
            }
        }
    }
    let mut subfolders: Vec<SubfolderStat> = folder_agg
        .into_iter()
        .map(|((rel_dir, name), count)| SubfolderStat { rel_dir, name, count })
        .collect();
    subfolders.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));

    if !norm_prefix.is_empty() {
        scoped.retain(|e| {
            let norm_rel = normalize_rel_dir(&e.parent_rel_dir);
            norm_rel == norm_prefix || norm_rel.starts_with(&prefix_slash)
        });
    }

    if let Some(ref c_map) = collection_order {
        scoped.sort_by(|a, b| {
            let oa = c_map.get(&a.id).copied().unwrap_or(0);
            let ob = c_map.get(&b.id).copied().unwrap_or(0);
            oa.cmp(&ob).then_with(|| a.id.cmp(&b.id))
        });
    } else {
        sort_dossier_slice(&mut scoped, req.sort_by.as_deref().unwrap_or("evidence"));
    }

    let total_matched = scoped.len();

    let mut grouped: Vec<DossierEntry> = if req.group_by_family.unwrap_or(false) {
        let mut buckets: HashMap<String, Vec<DossierEntry>> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for e in scoped {
            let fkey = if e.family_key.is_empty() {
                format!("id:{}", e.id)
            } else {
                e.family_key.clone()
            };
            if !buckets.contains_key(&fkey) {
                order.push(fkey.clone());
            }
            buckets.entry(fkey).or_default().push(e);
        }
        let mut reps = Vec::with_capacity(order.len());
        for fkey in order {
            if let Some(mut members) = buckets.remove(&fkey) {
                let best_idx = members
                    .iter()
                    .enumerate()
                    .max_by_key(|(idx, m)| (family_rep_score(m), std::cmp::Reverse(*idx)))
                    .map(|(idx, _)| idx)
                    .unwrap_or(0);
                let mut exts: Vec<String> = members
                    .iter()
                    .filter(|m| !m.ext.is_empty())
                    .map(|m| m.ext.to_uppercase())
                    .collect();
                exts.sort();
                exts.dedup();
                let mut rep = members[best_idx].clone();
                rep.family_count = members.len();
                rep.family_exts = exts;
                if members.len() > 1 {
                    for m in &mut members {
                        m.family_members.clear();
                    }
                    rep.family_members = members;
                }
                reps.push(rep);
            }
        }
        if collection_order.is_none() {
            sort_dossier_slice(&mut reps, req.sort_by.as_deref().unwrap_or("evidence"));
        }
        reps
    } else {
        scoped
    };

    let total_families = grouped.len();
    let offset = req.offset.unwrap_or(0).min(total_families);
    let limit = req.limit.unwrap_or(500).max(1).min(5000);
    let end = offset.saturating_add(limit).min(total_families);
    let has_more = end < total_families;
    let items = grouped.drain(offset..end).collect();

    Ok(DossierPageResult {
        items,
        total_matched,
        total_families,
        has_more,
        subfolders,
    })
}

pub fn list_collections(wb: &Connection) -> Result<Vec<DossierCollectionSummary>> {
    let mut stmt = wb.prepare(
        "SELECT c.id, c.name, c.kind, c.matter_code, c.note, c.created_at,
                (SELECT COUNT(*) FROM dossier_collection_items ci WHERE ci.collection_id = c.id) AS item_count
         FROM dossier_collections c ORDER BY c.id DESC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(DossierCollectionSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                matter_code: r.get(3)?,
                note: r.get(4)?,
                created_at: r.get(5)?,
                item_count: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn create_collection(
    wb: &Connection,
    name: &str,
    kind: &str,
    matter_code: &str,
    note: &str,
    entry_ids: &[i64],
) -> Result<DossierCollectionSummary> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(anyhow!("批次名称不能为空"));
    }
    let now = now_iso();
    wb.execute(
        "INSERT INTO dossier_collections (name, kind, matter_code, note, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            clean,
            if kind.trim().is_empty() { "submission" } else { kind.trim() },
            matter_code.trim(),
            note.trim(),
            now
        ],
    )?;
    let cid = wb.last_insert_rowid();
    if !entry_ids.is_empty() {
        add_to_collection(wb, cid, entry_ids)?;
    }
    list_collections(wb)?
        .into_iter()
        .find(|c| c.id == cid)
        .ok_or_else(|| anyhow!("创建批次失败"))
}

pub fn add_to_collection(wb: &Connection, collection_id: i64, entry_ids: &[i64]) -> Result<usize> {
    let now = now_iso();
    let max_order: i64 = wb
        .query_row(
            "SELECT COALESCE(MAX(sort_order), 0) FROM dossier_collection_items WHERE collection_id = ?1",
            params![collection_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let mut added = 0usize;
    let tx = wb.unchecked_transaction()?;
    {
        let mut q = tx.prepare(
            "SELECT original_name, full_path, sha256, party_role, evidence_no
             FROM dossier_entries WHERE id = ?1",
        )?;
        let mut ins = tx.prepare(
            "INSERT OR IGNORE INTO dossier_collection_items
             (collection_id, entry_id, snapshot_name, snapshot_path, snapshot_sha256, party_role, evidence_no,
              evidence_content, proof_purpose, source_label, page_count, page_range, sort_order, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '', '', '原件', ?8, '', ?9, ?10)",
        )?;
        for (idx, eid) in entry_ids.iter().enumerate() {
            if let Ok(row) = q.query_row(params![eid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            }) {
                let pages = estimate_pdf_page_count(Path::new(&row.1)) as i64;
                let changed = ins.execute(params![
                    collection_id,
                    eid,
                    row.0,
                    row.1,
                    row.2,
                    row.3,
                    row.4,
                    pages,
                    max_order + (idx as i64) + 1,
                    now
                ])?;
                added += changed;
            }
        }
    }
    tx.commit()?;
    let _ = recompute_collection_page_ranges(wb, collection_id);
    Ok(added)
}

pub fn remove_from_collection(wb: &Connection, collection_id: i64, entry_ids: &[i64]) -> Result<usize> {
    let mut removed = 0usize;
    let tx = wb.unchecked_transaction()?;
    {
        let mut del = tx.prepare(
            "DELETE FROM dossier_collection_items WHERE collection_id = ?1 AND entry_id = ?2",
        )?;
        for eid in entry_ids {
            removed += del.execute(params![collection_id, eid])?;
        }
    }
    tx.commit()?;
    let _ = recompute_collection_page_ranges(wb, collection_id);
    Ok(removed)
}

/// Estimates PDF page count safely (bounded to <=120MB) by scanning leaf /Type /Page dictionaries.
pub fn estimate_pdf_page_count(path: &Path) -> usize {
    let is_pdf = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false);
    if !is_pdf || !path.is_file() {
        return 1;
    }
    let Ok(meta) = fs::metadata(path) else {
        return 1;
    };
    if meta.len() > 120 * 1024 * 1024 {
        return 1;
    }
    let Ok(bytes) = fs::read(path) else {
        return 1;
    };
    static PAGE_RE: OnceLock<Regex> = OnceLock::new();
    let re = PAGE_RE.get_or_init(|| Regex::new(r"/Type\s*/Page(?:\b|[^s])").unwrap());
    let text = String::from_utf8_lossy(&bytes);
    re.find_iter(&text).count().max(1)
}

pub fn recompute_collection_page_ranges(wb: &Connection, collection_id: i64) -> Result<()> {
    let mut stmt = wb.prepare(
        "SELECT entry_id, COALESCE(NULLIF(page_count, 0), 1)
         FROM dossier_collection_items
         WHERE collection_id = ?1
         ORDER BY sort_order ASC, entry_id ASC",
    )?;
    let rows: Vec<(i64, i64)> = stmt
        .query_map(params![collection_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut cur_page: i64 = 1;
    let tx = wb.unchecked_transaction()?;
    {
        let mut upd = tx.prepare(
            "UPDATE dossier_collection_items
             SET page_count = ?1, page_range = ?2
             WHERE collection_id = ?3 AND entry_id = ?4",
        )?;
        for (eid, raw_cnt) in rows {
            let cnt = raw_cnt.max(1);
            let start_p = cur_page;
            let end_p = cur_page + cnt - 1;
            let range = if start_p == end_p {
                format!("{start_p}")
            } else {
                format!("{start_p}-{end_p}")
            };
            upd.execute(params![cnt, range, collection_id, eid])?;
            cur_page = end_p + 1;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn list_collection_items_detailed(
    wb: &Connection,
    collection_id: i64,
) -> Result<Vec<EvidenceCollectionItem>> {
    let mut stmt = wb.prepare(
        "SELECT collection_id, entry_id, snapshot_name, snapshot_path, snapshot_sha256,
                party_role, evidence_no, evidence_content, proof_purpose, source_label,
                page_count, page_range, sort_order, added_at
         FROM dossier_collection_items
         WHERE collection_id = ?1
         ORDER BY sort_order ASC, entry_id ASC",
    )?;
    let rows = stmt
        .query_map(params![collection_id], |r| {
            Ok(EvidenceCollectionItem {
                collection_id: r.get(0)?,
                entry_id: r.get(1)?,
                snapshot_name: r.get(2)?,
                snapshot_path: r.get(3)?,
                snapshot_sha256: r.get(4)?,
                party_role: r.get(5)?,
                evidence_no: r.get(6)?,
                evidence_content: r.get(7)?,
                proof_purpose: r.get(8)?,
                source_label: r.get(9)?,
                page_count: r.get(10)?,
                page_range: r.get(11)?,
                sort_order: r.get(12)?,
                added_at: r.get(13)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn update_collection_item_meta(
    wb: &Connection,
    collection_id: i64,
    entry_id: i64,
    patch: UpdateCollectionItemInput,
) -> Result<Vec<EvidenceCollectionItem>> {
    let existing = list_collection_items_detailed(wb, collection_id)?
        .into_iter()
        .find(|i| i.entry_id == entry_id)
        .ok_or_else(|| anyhow!("批次中未找到文件 #{entry_id}"))?;

    wb.execute(
        "UPDATE dossier_collection_items
         SET party_role = ?1, evidence_no = ?2, evidence_content = ?3,
             proof_purpose = ?4, source_label = ?5, page_count = ?6, sort_order = ?7
         WHERE collection_id = ?8 AND entry_id = ?9",
        params![
            patch.party_role.unwrap_or(existing.party_role),
            patch.evidence_no.unwrap_or(existing.evidence_no),
            patch.evidence_content.unwrap_or(existing.evidence_content),
            patch.proof_purpose.unwrap_or(existing.proof_purpose),
            patch.source_label.unwrap_or(existing.source_label),
            patch.page_count.unwrap_or(existing.page_count).max(1),
            patch.sort_order.unwrap_or(existing.sort_order),
            collection_id,
            entry_id
        ],
    )?;
    recompute_collection_page_ranges(wb, collection_id)?;
    list_collection_items_detailed(wb, collection_id)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Generates a clean Chinese court-formatted Landscape A4 Word (.docx) evidence catalog.
pub fn export_collection_evidence_docx(
    wb: &Connection,
    pepin: Option<&Connection>,
    config: &AppConfig,
    collection_id: i64,
    custom_title: Option<&str>,
) -> Result<(String, usize)> {
    use std::io::Write;
    fs::create_dir_all(&config.reports_dir)?;
    let col = list_collections(wb)?
        .into_iter()
        .find(|c| c.id == collection_id)
        .ok_or_else(|| anyhow!("未找到提交批次 ID: {collection_id}"))?;
    recompute_collection_page_ranges(wb, collection_id)?;
    let items = list_collection_items_detailed(wb, collection_id)?;
    if items.is_empty() {
        return Err(anyhow!("当前批次内没有证据文件，无法导出法院证据目录"));
    }

    let matter_subtitle = if !col.matter_code.trim().is_empty() {
        if let Some(pconn) = pepin {
            pconn
                .query_row(
                    "SELECT title, docket_no FROM matters WHERE matter_code = ?1",
                    params![col.matter_code],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .ok()
                .map(|(title, docket)| {
                    if docket.trim().is_empty() {
                        format!("{}｜{}", col.matter_code, title)
                    } else {
                        format!("{}｜{}（{}）", col.matter_code, title, docket)
                    }
                })
                .unwrap_or_else(|| col.matter_code.clone())
        } else {
            col.matter_code.clone()
        }
    } else {
        col.name.clone()
    };

    let doc_title = custom_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("证 据 目 录");

    // Landscape A4 widths (total = 14500 dxa) matching court standard 6 columns
    let col_widths = [860usize, 2600, 3900, 4440, 1450, 1250];
    let make_cell = |text: &str, width: usize, is_header: bool, center: bool| -> String {
        let jc = if is_header || center { "center" } else { "left" };
        let shd = if is_header {
            r#"<w:shd w:val="clear" w:color="auto" w:fill="EDEDED"/>"#
        } else {
            ""
        };
        let bold = if is_header { "<w:b/>" } else { "" };
        let font_ea = if is_header { "黑体" } else { "仿宋" };
        let paragraphs: Vec<String> = text
            .split('\n')
            .map(|line| {
                format!(
                    r#"<w:p><w:pPr><w:spacing w:before="40" w:after="40" w:line="320" w:lineRule="auto"/><w:jc w:val="{jc}"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="{font_ea}"/>{bold}<w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                    xml_escape(line)
                )
            })
            .collect();
        let paras_xml = if paragraphs.is_empty() {
            "<w:p/>".to_string()
        } else {
            paragraphs.join("")
        };
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>{shd}<w:vAlign w:val="center"/></w:tcPr>{paras_xml}</w:tc>"#
        )
    };

    let mut rows_xml = String::new();
    let headers = ["编号", "证据名称", "证据内容", "证明目的", "证据来源", "页码"];
    let mut header_cells = String::new();
    for (i, h) in headers.iter().enumerate() {
        header_cells.push_str(&make_cell(h, col_widths[i], true, true));
    }
    rows_xml.push_str(&format!(
        r#"<w:tr><w:trPr><w:tblHeader/><w:trHeight w:val="460" w:hRule="atLeast"/></w:trPr>{header_cells}</w:tr>"#
    ));

    for (idx, item) in items.iter().enumerate() {
        let ev_no = if item.evidence_no.trim().is_empty() {
            format!("证据{}", idx + 1)
        } else {
            item.evidence_no.clone()
        };
        let content = if item.evidence_content.trim().is_empty() {
            item.snapshot_name.clone()
        } else {
            item.evidence_content.clone()
        };
        let vals = [
            ev_no,
            item.snapshot_name.clone(),
            content,
            item.proof_purpose.clone(),
            if item.source_label.trim().is_empty() {
                "原件".to_string()
            } else {
                item.source_label.clone()
            },
            item.page_range.clone(),
        ];
        let mut cells = String::new();
        for (i, v) in vals.iter().enumerate() {
            cells.push_str(&make_cell(v, col_widths[i], false, i == 0 || i == 4 || i == 5));
        }
        rows_xml.push_str(&format!(
            r#"<w:tr><w:trPr><w:trHeight w:val="640" w:hRule="atLeast"/></w:trPr>{cells}</w:tr>"#
        ));
    }

    let date_tag = Local::now().format("%Y-%m-%d").to_string();
    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:jc w:val="center"/><w:spacing w:before="0" w:after="100"/></w:pPr>
      <w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="黑体"/><w:b/><w:sz w:val="36"/><w:szCs w:val="36"/></w:rPr><w:t>{title}</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:jc w:val="center"/><w:spacing w:before="0" w:after="200"/></w:pPr>
      <w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="仿宋"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr><w:t>{sub}</w:t></w:r>
    </w:p>
    <w:tbl>
      <w:tblPr>
        <w:tblW w:w="14500" w:type="dxa"/>
        <w:tblBorders>
          <w:top w:val="single" w:sz="6" w:space="0" w:color="404040"/>
          <w:left w:val="single" w:sz="6" w:space="0" w:color="404040"/>
          <w:bottom w:val="single" w:sz="6" w:space="0" w:color="404040"/>
          <w:right w:val="single" w:sz="6" w:space="0" w:color="404040"/>
          <w:insideH w:val="single" w:sz="4" w:space="0" w:color="404040"/>
          <w:insideV w:val="single" w:sz="4" w:space="0" w:color="404040"/>
        </w:tblBorders>
        <w:tblCellMar>
          <w:top w:w="80" w:type="dxa"/><w:left w:w="110" w:type="dxa"/>
          <w:bottom w:w="80" w:type="dxa"/><w:right w:w="110" w:type="dxa"/>
        </w:tblCellMar>
      </w:tblPr>
      <w:tblGrid>
        <w:gridCol w:w="860"/><w:gridCol w:w="2600"/><w:gridCol w:w="3900"/>
        <w:gridCol w:w="4440"/><w:gridCol w:w="1450"/><w:gridCol w:w="1250"/>
      </w:tblGrid>
      {rows_xml}
    </w:tbl>
    <w:p>
      <w:pPr><w:jc w:val="right"/><w:spacing w:before="180" w:after="0"/></w:pPr>
      <w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="仿宋"/><w:sz w:val="21"/></w:rPr><w:t>批次：{colname} · 共 {cnt} 份 · 编制日期：{date_tag}</w:t></w:r>
    </w:p>
    <w:sectPr>
      <w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/>
      <w:pgMar w:top="1080" w:right="1160" w:bottom="1080" w:left="1160" w:header="720" w:footer="720" w:gutter="0"/>
    </w:sectPr>
  </w:body>
</w:document>"#,
        title = xml_escape(doc_title),
        sub = xml_escape(&matter_subtitle),
        colname = xml_escape(&col.name),
        cnt = items.len(),
    );

    let content_types_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;

    let root_rels_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    let safe_name: String = col
        .name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let out_path = config
        .reports_dir
        .join(format!("evidence-catalog-{collection_id}-{safe_name}-{date_tag}.docx"));

    let file = File::create(&out_path)?;
    let mut zw = zip::ZipWriter::new(file);
    let opts = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zw.start_file("[Content_Types].xml", opts)?;
    zw.write_all(content_types_xml.as_bytes())?;
    zw.start_file("_rels/.rels", opts)?;
    zw.write_all(root_rels_xml.as_bytes())?;
    zw.start_file("word/document.xml", opts)?;
    zw.write_all(document_xml.as_bytes())?;
    zw.finish()?;

    let bytes = fs::metadata(&out_path)?.len() as usize;
    Ok((out_path.to_string_lossy().to_string(), bytes))
}

pub fn delete_collection(wb: &Connection, collection_id: i64) -> Result<()> {
    wb.execute(
        "DELETE FROM dossier_collection_items WHERE collection_id = ?1",
        params![collection_id],
    )?;
    wb.execute(
        "DELETE FROM dossier_collections WHERE id = ?1",
        params![collection_id],
    )?;
    Ok(())
}

pub fn export_collection_catalog(
    wb: &Connection,
    config: &AppConfig,
    collection_id: i64,
) -> Result<(String, usize)> {
    fs::create_dir_all(&config.reports_dir)?;
    let col = list_collections(wb)?
        .into_iter()
        .find(|c| c.id == collection_id)
        .ok_or_else(|| anyhow!("未找到提交批次 ID: {collection_id}"))?;
    let mut stmt = wb.prepare(
        "SELECT snapshot_name, snapshot_path, snapshot_sha256, party_role, evidence_no, added_at
         FROM dossier_collection_items WHERE collection_id = ?1 ORDER BY sort_order ASC, entry_id ASC",
    )?;
    let items: Vec<(String, String, String, String, String, String)> = stmt
        .query_map(params![collection_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut rows_html = String::new();
    for (idx, (name, path, sha, party, ev, added)) in items.iter().enumerate() {
        let sha_short = if sha.is_empty() { "—" } else { &sha[..sha.len().min(12)] };
        rows_html.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td class='mono'>{}</td><td class='mono'>{}</td></tr>",
            idx + 1,
            html_escape(party),
            html_escape(ev),
            html_escape(name),
            html_escape(added.split('T').next().unwrap_or("")),
            html_escape(sha_short),
            html_escape(path)
        ));
    }
    let html = format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="UTF-8"/><title>冻结批次核对单 · {}</title>
<style>body{{font-family:-apple-system,'PingFang SC',sans-serif;padding:32px;color:#222;}}
h1{{font-family:'Songti SC',serif;color:#924536;border-bottom:2px solid #924536;padding-bottom:8px;}}
.meta{{font-size:12.5px;color:#555;margin-bottom:16px;}}
table{{width:100%;border-collapse:collapse;font-size:12px;}}
th,td{{border-bottom:1px solid #ddd;padding:7px 9px;text-align:left;vertical-align:top;}}
th{{background:#f6f1e6;}} .mono{{font-family:ui-monospace,Menlo,monospace;font-size:11px;word-break:break-all;}}</style></head><body>
<h1>《外发 / 提交批次冻结清点单》· {}</h1>
<div class="meta">类型：{} · 关联案号：{} · 共 {} 份冻结快照 · 备注：{}</div>
<table><thead><tr><th>#</th><th>当事方</th><th>证据/序号</th><th>冻结文件名</th><th>纳入日期</th><th>SHA-256</th><th>登记路径</th></tr></thead><tbody>{}</tbody></table>
</body></html>"#,
        html_escape(&col.name),
        html_escape(&col.name),
        html_escape(&col.kind),
        if col.matter_code.is_empty() { "跨案/通用" } else { &col.matter_code },
        items.len(),
        html_escape(&col.note),
        rows_html
    );
    let date_tag = Local::now().format("%Y-%m-%d").to_string();
    let out_path = config
        .reports_dir
        .join(format!("dossier-batch-{}-{}.html", collection_id, date_tag));
    fs::write(&out_path, html.as_bytes())?;
    Ok((out_path.to_string_lossy().to_string(), html.len()))
}

pub fn list_saved_views(wb: &Connection) -> Result<Vec<DossierSavedView>> {
    let mut stmt = wb.prepare(
        "SELECT id, name, query_json, created_at FROM dossier_saved_views ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(DossierSavedView {
                id: r.get(0)?,
                name: r.get(1)?,
                query_json: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn save_dossier_view(wb: &Connection, name: &str, query_json: &str) -> Result<DossierSavedView> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(anyhow!("视图名称不能为空"));
    }
    let now = now_iso();
    wb.execute(
        "INSERT INTO dossier_saved_views (name, query_json, created_at) VALUES (?1, ?2, ?3)",
        params![clean, query_json, now],
    )?;
    let id = wb.last_insert_rowid();
    Ok(DossierSavedView {
        id,
        name: clean.to_string(),
        query_json: query_json.to_string(),
        created_at: now,
    })
}

pub fn delete_dossier_view(wb: &Connection, view_id: i64) -> Result<()> {
    wb.execute(
        "DELETE FROM dossier_saved_views WHERE id = ?1",
        params![view_id],
    )?;
    Ok(())
}

pub fn relink_dossier_root(wb: &Connection, root_id: i64, new_root_path: &str) -> Result<DossierRoot> {
    let clean_new = new_root_path.trim().trim_end_matches(['/', '\\']).to_string();
    let new_base = Path::new(&clean_new);
    if !new_base.exists() || !new_base.is_dir() {
        return Err(anyhow!("目标重定位目录不存在或不可访问: {clean_new}"));
    }
    let old_root: String = wb
        .query_row(
            "SELECT root_path FROM dossier_roots WHERE id = ?1",
            params![root_id],
            |r| r.get(0),
        )
        .map_err(|_| anyhow!("未找到存储根 ID: {root_id}"))?;
    let old_prefix = old_root.trim_end_matches(['/', '\\']).to_string();

    let rows = {
        let mut stmt = wb.prepare(
            "SELECT id, full_path, parent_rel_dir, original_name FROM dossier_entries WHERE root_id = ?1",
        )?;
        let collected = stmt
            .query_map(params![root_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        collected
    };

    let now = now_iso();
    let tx = wb.unchecked_transaction()?;
    tx.execute(
        "UPDATE dossier_roots SET root_path = ?1 WHERE id = ?2",
        params![clean_new, root_id],
    )?;
    {
        let mut upd = tx.prepare(
            "UPDATE dossier_entries SET full_path = ?1, path_online = ?2, updated_at = ?3 WHERE id = ?4",
        )?;
        for (eid, old_full, rel_dir, orig) in rows {
            let next_path = if !rel_dir.trim().is_empty() {
                new_base
                    .join(rel_dir.trim_matches(['/', '\\']))
                    .join(&orig)
                    .to_string_lossy()
                    .to_string()
            } else if let Some(rest) = old_full.strip_prefix(&old_prefix) {
                format!("{clean_new}{rest}")
            } else {
                new_base.join(&orig).to_string_lossy().to_string()
            };
            let online = Path::new(&next_path).exists();
            let _ = upd.execute(params![next_path, if online { 1 } else { 0 }, now, eid]);
        }
    }
    tx.commit()?;

    list_roots(wb)?
        .into_iter()
        .find(|r| r.id == root_id)
        .ok_or_else(|| anyhow!("重定位根目录后读取失败"))
}

pub fn import_manifest_jsonl(
    wb: &Connection,
    pepin: Option<&Connection>,
    manifest_path: &str,
    virtual_root_path: &str,
    label: &str,
    default_matter_code: &str,
) -> Result<usize> {
    let mp = Path::new(manifest_path.trim());
    if !mp.exists() || !mp.is_file() {
        return Err(anyhow!("清单文件不存在: {manifest_path}"));
    }
    let clean_vroot = virtual_root_path.trim().trim_end_matches(['/', '\\']).to_string();
    if clean_vroot.is_empty() {
        return Err(anyhow!("必须提供对应存储根路径"));
    }
    let clean_label = if label.trim().is_empty() {
        Path::new(&clean_vroot)
            .file_name()
            .map(|s| format!("清单导入 ({})", s.to_string_lossy()))
            .unwrap_or_else(|| "离线清单卷宗根".into())
    } else {
        label.trim().to_string()
    };

    wb.execute(
        "INSERT INTO dossier_roots (label, root_path, kind, default_matter_code, enabled, last_scanned_at)
         VALUES (?1, ?2, 'manifest', ?3, 1, ?4)
         ON CONFLICT(root_path) DO UPDATE SET label = excluded.label, enabled = 1, last_scanned_at = excluded.last_scanned_at",
        params![clean_label, clean_vroot, default_matter_code.trim(), now_iso()],
    )?;
    let root_id: i64 = wb.query_row(
        "SELECT id FROM dossier_roots WHERE root_path = ?1",
        params![clean_vroot],
        |r| r.get(0),
    )?;

    let matcher = pepin.and_then(|p| MatterMatcher::from_conn(p).ok());
    let file = File::open(mp)?;
    let reader = BufReader::new(file);
    let now = now_iso();
    let vroot_online = Path::new(&clean_vroot).exists();
    let mut imported = 0usize;

    let tx = wb.unchecked_transaction()?;
    {
        let mut ins = tx.prepare(
            "INSERT INTO dossier_entries (
                source_kind, pepin_file_id, root_id, full_path, parent_rel_dir, original_name, ext,
                size_bytes, file_mtime, sha256, matter_code, secondary_matters, stage_folder,
                party_role, evidence_no, evidence_sort_num, doc_reference_no, form_tags, doc_date,
                starred, notes, path_online, updated_at, pin_label, family_key, version_label, family_detached,
                lang_variant, audience_scope
             ) VALUES (
                'root', NULL, ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15, ?16, ?17,
                0, '', ?18, ?19, '', ?20, ?21, 0,
                ?22, ?23
             )
             ON CONFLICT(full_path) DO UPDATE SET
                root_id = excluded.root_id,
                parent_rel_dir = excluded.parent_rel_dir,
                size_bytes = CASE WHEN excluded.size_bytes > 0 THEN excluded.size_bytes ELSE dossier_entries.size_bytes END,
                sha256 = CASE WHEN excluded.sha256 != '' THEN excluded.sha256 ELSE dossier_entries.sha256 END,
                path_online = excluded.path_online,
                updated_at = excluded.updated_at",
        )?;

        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };
            let rel_or_path = ["rel_path", "current_path", "path"]
                .iter()
                .find_map(|k| v.get(*k).and_then(|s| s.as_str()))
                .unwrap_or("")
                .trim()
                .replace('\\', "/");
            if rel_or_path.is_empty() {
                continue;
            }
            let (full_path, rel_dir) = if rel_or_path.starts_with('/') {
                let rel = rel_or_path
                    .strip_prefix(&clean_vroot)
                    .map(|r| r.trim_start_matches('/').to_string())
                    .unwrap_or_default();
                let par = Path::new(&rel)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                (rel_or_path.clone(), par)
            } else {
                let clean_rel = rel_or_path.trim_start_matches('/').to_string();
                let par = Path::new(&clean_rel)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                (format!("{clean_vroot}/{clean_rel}"), par)
            };
            let orig = Path::new(&full_path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| full_path.clone());
            let ext = Path::new(&orig)
                .extension()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let size_bytes = ["size_bytes", "size"]
                .iter()
                .find_map(|k| v.get(*k).and_then(|n| n.as_i64()))
                .unwrap_or(0);
            let mtime = v
                .get("mtime")
                .or_else(|| v.get("file_mtime"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            let sha = v
                .get("sha256")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let mut parsed = parse_legal_filename_with_matcher(&full_path, &orig, matcher.as_ref());
            if parsed.matter_code.is_empty() && !default_matter_code.is_empty() {
                parsed.matter_code = default_matter_code.trim().to_string();
            }
            let fk = compute_family_key(
                None,
                false,
                &parsed.matter_code,
                &parsed.doc_reference_no,
                &orig,
            );
            let vl = extract_version_label(&orig);
            let (inf_lang, inf_aud) = infer_lang_and_audience(&orig);
            let online = vroot_online && Path::new(&full_path).exists();
            let _ = ins.execute(params![
                root_id,
                full_path,
                rel_dir,
                orig,
                ext,
                size_bytes,
                mtime,
                sha,
                parsed.matter_code,
                parsed.secondary_matters,
                parsed.stage_folder,
                parsed.party_role,
                parsed.evidence_no,
                parsed.evidence_sort_num,
                parsed.doc_reference_no,
                parsed.form_tags,
                parsed.doc_date,
                if online { 1 } else { 0 },
                now,
                fk,
                vl,
                inf_lang,
                inf_aud
            ]);
            imported += 1;
        }
    }
    tx.commit()?;
    Ok(imported)
}

pub fn compute_missing_hashes(wb: &Connection, root_id: Option<i64>, max_mb: i64) -> Result<usize> {
    let max_bytes = max_mb.max(1).min(256) * 1024 * 1024;
    let rows = if let Some(rid) = root_id {
        let mut stmt = wb.prepare(
            "SELECT id, full_path, size_bytes FROM dossier_entries
             WHERE root_id = ?1 AND path_online = 1 AND sha256 = '' AND size_bytes <= ?2",
        )?;
        let collected = stmt
            .query_map(params![rid, max_bytes], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        collected
    } else {
        let mut stmt = wb.prepare(
            "SELECT id, full_path, size_bytes FROM dossier_entries
             WHERE path_online = 1 AND sha256 = '' AND size_bytes <= ?1",
        )?;
        let collected = stmt
            .query_map(params![max_bytes], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        collected
    };

    let mut hashed = 0usize;
    let tx = wb.unchecked_transaction()?;
    {
        let mut upd = tx.prepare("UPDATE dossier_entries SET sha256 = ?1 WHERE id = ?2")?;
        for (id, full_path, sz) in rows {
            let p = Path::new(&full_path);
            if p.exists() {
                let sha = compute_sha256_up_to(p, sz, max_bytes);
                if !sha.is_empty() {
                    let _ = upd.execute(params![sha, id]);
                    hashed += 1;
                }
            }
        }
    }
    tx.commit()?;
    Ok(hashed)
}

pub fn get_dossier_summary(wb: &Connection) -> Result<DossierSummary> {
    let _ = backfill_family_and_version_if_empty(wb);
    let (
        total_count,
        unfiled_count,
        evidence_count,
        starred_count,
        offline_count,
        pinned_count,
        family_count,
        bilingual_gap_count,
        en_count,
    ): (i64, i64, i64, i64, i64, i64, i64, i64, i64) = wb.query_row(
        "SELECT
            COUNT(*),
            COALESCE(SUM(CASE WHEN matter_code = '' THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN evidence_no != '' OR stage_folder = '03 证据材料' THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN starred = 1 THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN path_online = 0 THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN pin_label != '' THEN 1 ELSE 0 END), 0),
            COUNT(DISTINCT CASE WHEN family_key != '' THEN family_key ELSE 'id:' || CAST(id AS TEXT) END),
            COALESCE(SUM(CASE WHEN translation_status IN ('needed', 'outdated') THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN lang_variant IN ('EN', 'BI') THEN 1 ELSE 0 END), 0)
         FROM dossier_entries",
        [],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        },
    )?;

    let shared_hash_count: i64 = wb
        .query_row(
            "SELECT COALESCE(SUM(cnt), 0) FROM (
                SELECT COUNT(*) AS cnt FROM dossier_entries
                WHERE sha256 != ''
                GROUP BY sha256
                HAVING COUNT(*) > 1
             )",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    let mut folder_map: BTreeMap<String, i64> = BTreeMap::new();
    for f in CANONICAL_STAGE_FOLDERS {
        folder_map.insert(f.to_string(), 0);
    }
    {
        let mut stmt = wb.prepare("SELECT stage_folder, COUNT(*) FROM dossier_entries GROUP BY stage_folder")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for r in rows {
            let (sf, cnt) = r?;
            *folder_map.entry(sf).or_insert(0) += cnt;
        }
    }
    let folder_counts = folder_map
        .into_iter()
        .map(|(folder, count)| FolderCount { folder, count })
        .collect();

    let mut pin_map: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = wb.prepare(
            "SELECT pin_label, COUNT(*) FROM dossier_entries WHERE pin_label != '' GROUP BY pin_label",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for r in rows {
            let (lbl, cnt) = r?;
            pin_map.insert(lbl, cnt);
        }
    }
    let mut pin_counts: Vec<PinCount> = PIN_LABELS
        .iter()
        .map(|lbl| PinCount {
            label: (*lbl).to_string(),
            count: *pin_map.get(*lbl).unwrap_or(&0),
        })
        .collect();
    for (lbl, cnt) in pin_map {
        if !PIN_LABELS.contains(&lbl.as_str()) {
            pin_counts.push(PinCount { label: lbl, count: cnt });
        }
    }

    let mut matter_counts: Vec<MatterDossierCount> = Vec::new();
    {
        let mut stmt = wb.prepare(
            "SELECT matter_code, COUNT(*) FROM dossier_entries
             WHERE matter_code != ''
             GROUP BY matter_code
             ORDER BY COUNT(*) DESC, matter_code ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(MatterDossierCount {
                matter_code: r.get(0)?,
                count: r.get(1)?,
            })
        })?;
        for r in rows {
            matter_counts.push(r?);
        }
    }

    Ok(DossierSummary {
        total_count,
        unfiled_count,
        evidence_count,
        starred_count,
        shared_hash_count,
        offline_count,
        pinned_count,
        family_count,
        bilingual_gap_count,
        en_count,
        folder_counts,
        roots: list_roots(wb)?,
        pin_counts,
        matter_counts,
        collections: list_collections(wb)?,
        saved_views: list_saved_views(wb)?,
    })
}

fn decode_zip_filename(raw: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    let (decoded, _, _) = encoding_rs::GB18030.decode(raw);
    decoded.into_owned()
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = s[..end].to_string();
    out.push_str("\n\n…（预览已截断，完整正文请用原件打开）");
    out
}

fn unescape_xml_entities_preview(input: &str) -> String {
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

fn strip_xml_tags_preview(xml: &str, break_tags: &[&str], space_tags: &[&str]) -> String {
    let mut normalized = xml.to_string();
    for tag in break_tags {
        normalized = normalized.replace(tag, "\n");
    }
    for tag in space_tags {
        normalized = normalized.replace(tag, " ");
    }
    let mut out = String::with_capacity(normalized.len().min(32_768));
    let mut in_tag = false;
    for ch in normalized.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let unescaped = unescape_xml_entities_preview(&out);
    unescaped
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

const MAX_PREVIEW_XML_BYTES: u64 = 512 * 1024;
const MAX_OFD_TOTAL_XML_BYTES: usize = 2 * 1024 * 1024;

fn read_zip_entry_bounded<R: Read>(entry: R, max_bytes: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity((max_bytes as usize).min(65_536));
    entry.take(max_bytes).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn extract_docx_text_preview(path: &Path, max_bytes: usize) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut parts = Vec::new();
    for entry_name in ["word/header1.xml", "word/document.xml", "word/footer1.xml"] {
        if let Ok(entry) = archive.by_name(entry_name) {
            if let Some(buf) = read_zip_entry_bounded(entry, MAX_PREVIEW_XML_BYTES) {
                let raw = String::from_utf8_lossy(&buf);
                let txt = strip_xml_tags_preview(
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
    let joined = parts.join("\n");
    if joined.trim().is_empty() {
        None
    } else {
        Some(truncate_utf8_bytes(&joined, max_bytes))
    }
}

fn extract_xlsx_text_preview(path: &Path, max_bytes: usize) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut chunks = Vec::new();

    if let Ok(wb) = archive.by_name("xl/workbook.xml") {
        if let Some(buf) = read_zip_entry_bounded(wb, MAX_PREVIEW_XML_BYTES) {
            let xml = String::from_utf8_lossy(&buf);
            if let Ok(re) = Regex::new(r#"name="([^"]+)""#) {
                let sheets: Vec<String> = re
                    .captures_iter(&xml)
                    .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
                    .take(16)
                    .collect();
                if !sheets.is_empty() {
                    chunks.push(format!("[工作表: {}]", sheets.join(", ")));
                }
            }
        }
    }

    let has_shared = if let Ok(ss) = archive.by_name("xl/sharedStrings.xml") {
        if let Some(buf) = read_zip_entry_bounded(ss, MAX_PREVIEW_XML_BYTES) {
            let xml = String::from_utf8_lossy(&buf);
            let text = strip_xml_tags_preview(&xml, &["</si>", "</t>"], &[]);
            if !text.is_empty() {
                chunks.push(text);
            }
        }
        true
    } else {
        false
    };

    if !has_shared {
        for idx in 1..=3 {
            let name = format!("xl/worksheets/sheet{}.xml", idx);
            if let Ok(sh) = archive.by_name(&name) {
                if let Some(buf) = read_zip_entry_bounded(sh, MAX_PREVIEW_XML_BYTES) {
                    let xml = String::from_utf8_lossy(&buf);
                    let text = strip_xml_tags_preview(&xml, &["</row>"], &["</c>"]);
                    if !text.is_empty() {
                        chunks.push(text);
                    }
                }
            }
        }
    }

    let joined = chunks.join("\n");
    if joined.trim().is_empty() {
        None
    } else {
        Some(truncate_utf8_bytes(&joined, max_bytes))
    }
}

fn extract_ofd_text_preview(path: &Path, max_bytes: usize) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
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

    let re_text_code =
        Regex::new(r"(?s)<(?:ofd:)?TextCode\b[^>]*>(.*?)</(?:ofd:)?TextCode>").ok()?;

    let mut lines = Vec::new();
    let mut total_bytes_read = 0usize;
    for name in content_names.into_iter().take(12) {
        if total_bytes_read >= MAX_OFD_TOTAL_XML_BYTES {
            break;
        }
        let remaining = (MAX_OFD_TOTAL_XML_BYTES - total_bytes_read) as u64;
        let cap = MAX_PREVIEW_XML_BYTES.min(remaining);
        if let Ok(entry) = archive.by_name(&name) {
            if let Some(buf) = read_zip_entry_bounded(entry, cap) {
                total_bytes_read += buf.len();
                let xml = String::from_utf8_lossy(&buf);
                let mut page_tokens = Vec::new();
                for cap in re_text_code.captures_iter(&xml) {
                    if let Some(m) = cap.get(1) {
                        let t = unescape_xml_entities_preview(m.as_str()).trim().to_string();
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

    let joined = lines.join("\n");
    if joined.trim().is_empty() {
        None
    } else {
        Some(truncate_utf8_bytes(&joined, max_bytes))
    }
}

pub fn inspect_file_content(wb: Option<&Connection>, full_path: &str) -> Result<DossierInspectResult> {
    let p = Path::new(full_path);
    let ext = p
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let proposal = wb
        .and_then(|conn| {
            let sql = format!("SELECT {DOSSIER_SELECT_COLS} FROM dossier_entries WHERE full_path = ?1 LIMIT 1");
            conn.query_row(&sql, params![full_path], map_dossier_row)
                .ok()
                .map(|e| e.standard_name_proposal)
        })
        .unwrap_or_else(|| {
            p.file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        });

    if !p.exists() {
        return Ok(DossierInspectResult {
            exists: false,
            ext,
            size_bytes: 0,
            sha256: String::new(),
            preview_kind: "missing".into(),
            text_preview: None,
            zip_entries: Vec::new(),
            standard_name_proposal: proposal,
        });
    }

    let md = fs::metadata(p)?;
    let size_bytes = md.len() as i64;
    let sha256 = compute_sha256_bounded(p, size_bytes);

    let mut preview_kind = "binary".to_string();
    let mut text_preview = None;
    let mut zip_entries = Vec::new();

    if ext == "pdf" {
        preview_kind = "pdf".into();
    } else if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg") {
        preview_kind = "image".into();
    } else if matches!(ext.as_str(), "txt" | "md" | "csv" | "json" | "log" | "eml" | "yaml" | "yml" | "xml" | "html") {
        preview_kind = "text".into();
        if let Ok(mut f) = File::open(p) {
            let mut buf = vec![0u8; 24 * 1024];
            if let Ok(n) = f.read(&mut buf) {
                buf.truncate(n);
                text_preview = Some(String::from_utf8_lossy(&buf).to_string());
            }
        }
    } else if ext == "docx" {
        if let Some(txt) = extract_docx_text_preview(p, 24 * 1024) {
            preview_kind = "text".into();
            text_preview = Some(txt);
        }
    } else if ext == "xlsx" {
        if let Some(txt) = extract_xlsx_text_preview(p, 24 * 1024) {
            preview_kind = "text".into();
            text_preview = Some(txt);
        }
    } else if ext == "ofd" {
        if let Some(txt) = extract_ofd_text_preview(p, 24 * 1024) {
            preview_kind = "text".into();
            text_preview = Some(txt);
        }
    } else if ext == "zip" {
        preview_kind = "zip".into();
        if let Ok(f) = File::open(p) {
            if let Ok(mut archive) = zip::ZipArchive::new(f) {
                for i in 0..archive.len().min(80) {
                    if let Ok(item) = archive.by_index_raw(i) {
                        let name = decode_zip_filename(item.name_raw());
                        zip_entries.push(ZipEntryInfo {
                            is_dir: name.ends_with('/'),
                            name,
                            size_bytes: item.size(),
                        });
                    }
                }
            }
        }
    }

    Ok(DossierInspectResult {
        exists: true,
        ext,
        size_bytes,
        sha256,
        preview_kind,
        text_preview,
        zip_entries,
        standard_name_proposal: proposal,
    })
}

pub fn get_entry_by_id(wb: &Connection, entry_id: i64) -> Result<DossierEntry> {
    let sql = format!("SELECT {DOSSIER_SELECT_COLS} FROM dossier_entries WHERE id = ?1 LIMIT 1");
    let mut entry = wb
        .query_row(&sql, params![entry_id], map_dossier_row)
        .map_err(|_| anyhow!("未找到卷宗记录 ID: {entry_id}"))?;
    if !entry.sha256.is_empty() {
        let mut stmt = wb.prepare("SELECT matter_code FROM dossier_entries WHERE sha256 = ?1")?;
        let list: Vec<String> = stmt
            .query_map(params![entry.sha256], |r| {
                let mc: String = r.get(0)?;
                Ok(if mc.trim().is_empty() { "未归案".into() } else { mc })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if list.len() > 1 {
            entry.shared_count = list.len() as i64;
            let mut uniq = list;
            uniq.sort();
            uniq.dedup();
            entry.shared_matters = uniq;
        }
    }
    let mut single = vec![entry];
    let _ = enrich_counterparts(wb, &mut single);
    Ok(single.into_iter().next().unwrap())
}

pub fn update_dossier_entry(
    wb: &Connection,
    pepin: Option<&Connection>,
    entry_id: i64,
    patch: UpdateDossierInput,
) -> Result<DossierEntry> {
    let existing = get_entry_by_id(wb, entry_id)?;

    let next_matter = patch.matter_code.unwrap_or(existing.matter_code);
    let evidence_no = patch.evidence_no.unwrap_or(existing.evidence_no);
    let parsed_ev_sort = Regex::new(r"(\d+)")
        .ok()
        .and_then(|re| re.find(&evidence_no))
        .and_then(|m| m.as_str().parse::<i64>().ok())
        .map(|v| v * 1000)
        .unwrap_or(existing.evidence_sort_num);

    let new_notes = patch.notes.unwrap_or(existing.notes);
    let new_stage = patch.stage_folder.unwrap_or(existing.stage_folder);
    let new_pin = patch.pin_label.unwrap_or(existing.pin_label);
    let new_ver = patch.version_label.unwrap_or(existing.version_label);
    let new_detached = patch.family_detached.unwrap_or(existing.family_detached);
    let new_lang = patch.lang_variant.unwrap_or(existing.lang_variant);
    let new_audience = patch.audience_scope.unwrap_or(existing.audience_scope);
    let new_cp_key = patch.counterpart_key.unwrap_or(existing.counterpart_key);
    let new_trans_status = patch.translation_status.unwrap_or(existing.translation_status);
    let new_family_key = compute_family_key(
        Some(entry_id),
        new_detached,
        &next_matter,
        &existing.doc_reference_no,
        &existing.original_name,
    );
    let now = now_iso();

    wb.execute(
        "UPDATE dossier_entries SET
            matter_code = ?1,
            secondary_matters = ?2,
            stage_folder = ?3,
            party_role = ?4,
            evidence_no = ?5,
            evidence_sort_num = ?6,
            form_tags = ?7,
            doc_date = ?8,
            starred = ?9,
            notes = ?10,
            pin_label = ?11,
            version_label = ?12,
            family_detached = ?13,
            family_key = ?14,
            lang_variant = ?15,
            audience_scope = ?16,
            counterpart_key = ?17,
            translation_status = ?18,
            updated_at = ?19
         WHERE id = ?20",
        params![
            next_matter,
            patch.secondary_matters.unwrap_or(existing.secondary_matters),
            new_stage,
            patch.party_role.unwrap_or(existing.party_role),
            evidence_no,
            parsed_ev_sort,
            patch.form_tags.unwrap_or(existing.form_tags),
            patch.doc_date.unwrap_or(existing.doc_date),
            if patch.starred.unwrap_or(existing.starred) { 1 } else { 0 },
            new_notes,
            new_pin.trim(),
            new_ver.trim(),
            if new_detached { 1 } else { 0 },
            new_family_key,
            new_lang.trim(),
            new_audience.trim(),
            new_cp_key.trim(),
            new_trans_status.trim(),
            now,
            entry_id
        ],
    )?;

    if let (Some(p_conn), Some(pfid)) = (pepin, existing.pepin_file_id) {
        let _ = p_conn.execute(
            "UPDATE matter_files SET notes = ?1 WHERE id = ?2",
            params![new_notes, pfid],
        );
    }

    get_entry_by_id(wb, entry_id)
}

pub fn batch_update_entries(
    wb: &Connection,
    _pepin: Option<&Connection>,
    input: BatchUpdateDossierInput,
) -> Result<usize> {
    if input.entry_ids.is_empty() {
        return Ok(0);
    }
    let now = now_iso();
    let mut updated = 0usize;
    let tx = wb.unchecked_transaction()?;
    for eid in input.entry_ids {
        let Ok((cur_mc, cur_sf, cur_pr, cur_star, cur_pin, cur_ref, cur_orig, cur_det, cur_lang, cur_aud, cur_ts)) = tx.query_row(
            "SELECT matter_code, stage_folder, party_role, starred, pin_label, doc_reference_no, original_name, family_detached,
                    lang_variant, audience_scope, translation_status
             FROM dossier_entries WHERE id = ?1",
            params![eid],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)? != 0,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                ))
            },
        ) else {
            continue;
        };
        let next_mc = input.matter_code.clone().unwrap_or(cur_mc);
        let next_sf = input.stage_folder.clone().unwrap_or(cur_sf);
        let next_pr = input.party_role.clone().unwrap_or(cur_pr);
        let next_star = input.starred.unwrap_or(cur_star);
        let next_pin = input.pin_label.clone().unwrap_or(cur_pin);
        let next_lang = input.lang_variant.clone().unwrap_or(cur_lang);
        let next_aud = input.audience_scope.clone().unwrap_or(cur_aud);
        let next_ts = input.translation_status.clone().unwrap_or(cur_ts);
        let fk = compute_family_key(Some(eid), cur_det, &next_mc, &cur_ref, &cur_orig);
        let n = tx.execute(
            "UPDATE dossier_entries SET
                matter_code = ?1, stage_folder = ?2, party_role = ?3,
                starred = ?4, pin_label = ?5, family_key = ?6,
                lang_variant = ?7, audience_scope = ?8, translation_status = ?9, updated_at = ?10
             WHERE id = ?11",
            params![
                next_mc,
                next_sf,
                next_pr,
                if next_star { 1 } else { 0 },
                next_pin.trim(),
                fk,
                next_lang.trim(),
                next_aud.trim(),
                next_ts.trim(),
                now,
                eid
            ],
        )?;
        updated += n;
    }
    tx.commit()?;
    Ok(updated)
}

pub fn add_dossier_root(
    wb: &Connection,
    label: &str,
    root_path: &str,
    default_matter_code: &str,
) -> Result<DossierRoot> {
    let p = Path::new(root_path.trim());
    if !p.exists() || !p.is_dir() {
        return Err(anyhow!("目录不存在或无法访问: {root_path}"));
    }
    let clean_label = if label.trim().is_empty() {
        p.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "本地案卷目录".into())
    } else {
        label.trim().to_string()
    };

    wb.execute(
        "INSERT INTO dossier_roots (label, root_path, kind, default_matter_code, enabled, last_scanned_at)
         VALUES (?1, ?2, 'registered', ?3, 1, '')
         ON CONFLICT(root_path) DO UPDATE SET label = excluded.label, default_matter_code = excluded.default_matter_code, enabled = 1",
        params![clean_label, p.to_string_lossy().to_string(), default_matter_code.trim()],
    )?;

    list_roots(wb)?
        .into_iter()
        .find(|r| r.root_path == p.to_string_lossy())
        .ok_or_else(|| anyhow!("添加根目录后读取失败"))
}

pub fn remove_dossier_root(wb: &Connection, root_id: i64) -> Result<()> {
    wb.execute(
        "DELETE FROM dossier_entries WHERE root_id = ?1 AND source_kind = 'root'",
        params![root_id],
    )?;
    wb.execute("DELETE FROM dossier_roots WHERE id = ?1", params![root_id])?;
    Ok(())
}

pub fn register_external_files(
    wb: &Connection,
    pepin: Option<&Connection>,
    paths: &[String],
    matter_code: &str,
    stage_folder: Option<&str>,
) -> Result<usize> {
    let matcher = pepin.and_then(|p| MatterMatcher::from_conn(p).ok());
    let mut count = 0usize;
    for raw_p in paths {
        let p = Path::new(raw_p.trim());
        if !p.exists() || !p.is_file() {
            continue;
        }
        let orig = p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "未命名文件".into());
        let full_str = p.to_string_lossy().to_string();
        upsert_dossier_entry_from_disk(
            wb,
            "manual",
            None,
            None,
            &full_str,
            "",
            &orig,
            matter_code,
            stage_folder,
            None,
            matcher.as_ref(),
        )?;
        if let Some(sf) = stage_folder {
            if !sf.trim().is_empty() {
                let _ = wb.execute(
                    "UPDATE dossier_entries SET stage_folder = ?1 WHERE full_path = ?2",
                    params![sf.trim(), full_str],
                );
            }
        }
        let resolved_matter = if !matter_code.trim().is_empty() {
            matter_code.trim().to_string()
        } else {
            wb.query_row::<String, _, _>(
                "SELECT matter_code FROM dossier_entries WHERE full_path = ?1",
                params![full_str],
                |r| r.get(0),
            )
            .unwrap_or_default()
        };
        if let Some(p_conn) = pepin {
            if !resolved_matter.trim().is_empty() {
                if let Ok(mid) = p_conn.query_row::<i64, _, _>(
                    "SELECT id FROM matters WHERE matter_code = ?1",
                    params![resolved_matter.trim()],
                    |r| r.get(0),
                ) {
                    let exists: Option<i64> = p_conn
                        .query_row(
                            "SELECT id FROM matter_files WHERE external_path = ?1 AND matter_id = ?2",
                            params![full_str, mid],
                            |r| r.get(0),
                        )
                        .optional()
                        .unwrap_or(None);
                    if exists.is_none() {
                        let size = fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0);
                        let _ = p_conn.execute(
                            "INSERT INTO matter_files (matter_id, category, original_name, external_path, storage_mode, size_bytes, created_at)
                             VALUES (?1, ?2, ?3, ?4, 'reference', ?5, ?6)",
                            params![
                                mid,
                                stage_folder.unwrap_or("其他"),
                                orig,
                                full_str,
                                size,
                                now_iso()
                            ],
                        );
                    }
                }
            }
        }
        count += 1;
    }
    Ok(count)
}

pub fn rematch_dossier_entries(
    wb: &Connection,
    pepin: &Connection,
    only_unfiled: bool,
) -> Result<usize> {
    let matcher = MatterMatcher::from_conn(pepin)?;
    let mut stmt = wb.prepare(
        "SELECT id, full_path, original_name, matter_code, secondary_matters, doc_reference_no, form_tags, stage_folder
         FROM dossier_entries",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut updated = 0usize;
    let now = now_iso();
    for (id, full_path, orig, cur_mc, cur_sec, cur_ref, cur_tags, cur_stage) in rows {
        if only_unfiled && !cur_mc.trim().is_empty() {
            continue;
        }
        let parsed = parse_legal_filename_with_matcher(&full_path, &orig, Some(&matcher));
        let next_mc = if cur_mc.trim().is_empty() {
            parsed.matter_code
        } else {
            cur_mc
        };
        let next_sec = if cur_sec.trim().is_empty() {
            parsed.secondary_matters
        } else {
            cur_sec
        };
        let next_ref = if cur_ref.trim().is_empty() {
            parsed.doc_reference_no
        } else {
            cur_ref
        };
        let next_tags = if cur_tags.trim().is_empty() {
            parsed.form_tags
        } else {
            cur_tags
        };
        let next_stage = if cur_stage.trim().is_empty() || cur_stage == "08 其他归档" {
            parsed.stage_folder
        } else {
            cur_stage
        };
        if next_mc.trim().is_empty() && next_sec.trim().is_empty() {
            continue;
        }
        wb.execute(
            "UPDATE dossier_entries SET
                matter_code = ?1,
                secondary_matters = ?2,
                doc_reference_no = ?3,
                form_tags = ?4,
                stage_folder = ?5,
                updated_at = ?6
             WHERE id = ?7",
            params![next_mc, next_sec, next_ref, next_tags, next_stage, now, id],
        )?;
        updated += 1;
    }
    Ok(updated)
}

pub fn pick_macos_paths(directory: bool, multiple: bool) -> Result<Vec<String>> {
    let script = if directory {
        r#"POSIX path of (choose folder with prompt "选择要挂载到 Casy 卷宗库的案卷目录")"#
    } else if multiple {
        r#"set fs to (choose file with multiple selections allowed with prompt "选择要登记入卷的法律文件（原地索引，不复制原件）")
set out to {}
repeat with f in fs
  set end of out to POSIX path of f
end repeat
set AppleScript's text item delimiters to linefeed
return out as text"#
    } else {
        r#"POSIX path of (choose file with prompt "选择文件")"#
    };

    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .output()?;

    if !output.status.success() {
        // User clicked Cancel returns non-zero (-128); treat cleanly as empty selection
        return Ok(Vec::new());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let paths: Vec<String> = text
        .lines()
        .map(|l| l.trim().trim_end_matches('/').to_string())
        .filter(|l| !l.is_empty())
        .collect();
    Ok(paths)
}

pub fn export_dossier_catalog(
    wb: &Connection,
    config: &AppConfig,
    matter_code: Option<&str>,
    format: &str,
) -> Result<(String, usize)> {
    fs::create_dir_all(&config.reports_dir)?;
    let entries = list_dossier_entries(wb, matter_code, None, None, None, None, Some("evidence"))?;
    let label = matter_code.filter(|s| !s.is_empty()).unwrap_or("ALL");
    let date_tag = Local::now().format("%Y-%m-%d").to_string();

    let (content, ext) = match format {
        "csv" => {
            let mut out = String::from("\u{FEFF}序号,案号,目录阶段,当事方,证据号,名称,参考编号,形态标签,磁盘路径\n");
            for (idx, e) in entries.iter().enumerate() {
                let row = [
                    (idx + 1).to_string(),
                    e.matter_code.clone(),
                    e.stage_folder.clone(),
                    e.party_role.clone(),
                    e.evidence_no.clone(),
                    e.original_name.replace('"', "\"\""),
                    e.doc_reference_no.replace('"', "\"\""),
                    e.form_tags.replace('"', "\"\""),
                    e.full_path.replace('"', "\"\""),
                ];
                out.push_str(&format!("\"{}\"\n", row.join("\",\"")));
            }
            (out, "csv")
        }
        "html" => {
            let mut rows = String::new();
            for (idx, e) in entries.iter().enumerate() {
                rows.push_str(&format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    idx + 1,
                    html_escape(&e.matter_code),
                    html_escape(&e.stage_folder),
                    html_escape(&e.party_role),
                    html_escape(&e.evidence_no),
                    html_escape(&e.original_name),
                    html_escape(&e.doc_reference_no),
                ));
            }
            let html = format!(
                r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="UTF-8"/><title>卷宗与证据编目清单 ({label})</title>
<style>body{{font-family:-apple-system,'PingFang SC',sans-serif;padding:32px;color:#222;}}
h1{{font-family:'Songti SC',serif;color:#924536;border-bottom:2px solid #924536;padding-bottom:8px;}}
table{{width:100%;border-collapse:collapse;font-size:12.5px;margin-top:16px;}}
th,td{{border-bottom:1px solid #ddd;padding:8px 10px;text-align:left;}}
th{{background:#f6f1e6;}}</style></head><body>
<h1>《案件卷宗与证据编目清单》· {label}（{date_tag} · 共 {count} 项）</h1>
<table><thead><tr><th>#</th><th>案号</th><th>阶段分类</th><th>当事方</th><th>证据号</th><th>文件原名</th><th>关联案号/编号</th></tr></thead><tbody>{rows}</tbody></table>
</body></html>"#,
                count = entries.len()
            );
            (html, "html")
        }
        _ => {
            let mut md = format!("# 案件卷宗与证据编目清单 · {label} ({date_tag})\n\n共 **{count}** 份材料：\n\n", count = entries.len());
            md.push_str("| # | 案号 | 阶段目录 | 当事方 | 证据号 | 材料原名 | 编号/形态 |\n");
            md.push_str("|---:|---|---|---|---|---|---|\n");
            for (idx, e) in entries.iter().enumerate() {
                md.push_str(&format!(
                    "| {} | {} | {} | {} | {} | {} | {} |\n",
                    idx + 1,
                    if e.matter_code.is_empty() { "未归案" } else { &e.matter_code },
                    e.stage_folder,
                    if e.party_role.is_empty() { "—" } else { &e.party_role },
                    if e.evidence_no.is_empty() { "—" } else { &e.evidence_no },
                    e.original_name,
                    [e.doc_reference_no.as_str(), e.form_tags.as_str()]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ")
                ));
            }
            (md, "md")
        }
    };

    let safe_label: String = label
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let out_path = config
        .reports_dir
        .join(format!("dossier-{safe_label}-{date_tag}.{ext}"));
    fs::write(&out_path, content.as_bytes())?;
    Ok((out_path.to_string_lossy().to_string(), content.len()))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DossierEvidenceAiInput {
    #[serde(default)]
    pub entry_id: Option<i64>,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub matter_code: Option<String>,
    #[serde(default)]
    pub existing_name: Option<String>,
    #[serde(default)]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierEvidenceAiPreview {
    pub evidence_content: String,
    pub proof_purpose: String,
    pub source_label: String,
    pub stage_folder: String,
    pub party_role: String,
    pub abstract_text: String,
    pub ai_used: bool,
}

fn contains_any_kw(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|k| haystack.contains(k))
}

pub fn build_evidence_ai_heuristic(
    wb: Option<&Connection>,
    input: &DossierEvidenceAiInput,
) -> (DossierEvidenceAiPreview, String) {
    let entry_opt = input
        .entry_id
        .and_then(|eid| wb.and_then(|conn| get_entry_by_id(conn, eid).ok()));

    let effective_path = if !input.file_path.trim().is_empty() {
        input.file_path.trim().to_string()
    } else {
        entry_opt
            .as_ref()
            .map(|e| e.full_path.clone())
            .unwrap_or_default()
    };

    let existing_name = input
        .existing_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| entry_opt.as_ref().map(|e| e.original_name.clone()))
        .unwrap_or_else(|| {
            Path::new(&effective_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("未命名证据")
                .to_string()
        });

    let stem = Path::new(&existing_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&existing_name)
        .trim()
        .to_string();

    let head_text = if !effective_path.is_empty() && Path::new(&effective_path).is_file() {
        crate::recommender::extract_doc_head_text(Path::new(&effective_path))
    } else {
        String::new()
    };
    let head_clean: String = head_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(600)
        .collect();

    let matter_code = input
        .matter_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            entry_opt
                .as_ref()
                .map(|e| e.matter_code.clone())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default();

    let hint = input.hint.as_deref().map(str::trim).unwrap_or("");
    let combined = format!("{stem} {effective_path} {head_clean} {hint}");

    let stage_folder = if let Some(sf) = entry_opt
        .as_ref()
        .map(|e| e.stage_folder.trim())
        .filter(|s| !s.is_empty() && *s != "待归类")
    {
        sf.to_string()
    } else if contains_any_kw(
        &combined,
        &["传票", "裁定", "判决", "决定书", "通知书", "受理", "送达"],
    ) {
        "01 官方文书".to_string()
    } else if contains_any_kw(
        &combined,
        &["起诉状", "答辩状", "代理词", "陈述意见", "上诉状", "申请书", "无效请求"],
    ) {
        "02 代理文书".to_string()
    } else if contains_any_kw(&combined, &["公证书", "公证", "取证", "购买记录", "发票", "收据"]) {
        "03 证据材料".to_string()
    } else if contains_any_kw(
        &combined,
        &["检测", "鉴定", "实验", "比对", "测试", "谱图", "分析报告"],
    ) {
        "04 检测与技术分析".to_string()
    } else if contains_any_kw(&combined, &["合同", "协议", "委托", "授权", "报价"]) {
        "05 合同与委托手续".to_string()
    } else if contains_any_kw(&combined, &["函", "邮件", "记录", "底稿", "纪要"]) {
        "06 往来函件与底稿".to_string()
    } else {
        "03 证据材料".to_string()
    };

    let party_role = if let Some(pr) = entry_opt
        .as_ref()
        .map(|e| e.party_role.trim())
        .filter(|s| !s.is_empty())
    {
        pr.to_string()
    } else if contains_any_kw(&combined, &["被告", "被上诉人", "请求人", "对方"]) {
        "对方".to_string()
    } else if contains_any_kw(&combined, &["法院", "国知局", "合议组", "专利局", "仲裁"]) {
        "官方".to_string()
    } else if contains_any_kw(&combined, &["公证", "鉴定", "检测中心", "第三方"]) {
        "第三方".to_string()
    } else {
        "我方".to_string()
    };

    let source_label = if contains_any_kw(&combined, &["公证书", "公证", "时间戳"]) {
        "公证取证原件"
    } else if contains_any_kw(&combined, &["复印件", "扫描件"]) {
        "复印件（核对原件）"
    } else if contains_any_kw(&combined, &["邮件", "微信", "网页", "电子", "截图"]) {
        "电子数据 / 截屏"
    } else if contains_any_kw(&combined, &["检测", "鉴定", "实验"]) {
        "检测机构出具"
    } else if stage_folder == "01 官方文书" {
        "官方送达文书"
    } else if contains_any_kw(&combined, &["原件"]) {
        "原件"
    } else {
        "原件核对"
    }
    .to_string();

    let (evidence_content, mut proof_purpose) = if contains_any_kw(&combined, &["公证书", "公证", "购买", "取证"]) {
        (
            format!("{stem}（公证取证过程及封存物品/网页固定记录）"),
            "证明被诉侵权产品的公证购买/取证过程合法真实，及相关侵权行为与产品技术特征客观存在。".to_string(),
        )
    } else if contains_any_kw(&combined, &["合同", "协议", "订单"]) {
        (
            format!("{stem}（双方签署文本及履行约定条款）"),
            "证明双方合同关系成立、权利义务约定及实际履行情况。".to_string(),
        )
    } else if contains_any_kw(&combined, &["发票", "收据", "付款", "转账", "报价"]) {
        (
            format!("{stem}（交易票据、金额及开票明细）"),
            "证明相关交易金额、款项支付事实或维权合理开支数额。".to_string(),
        )
    } else if contains_any_kw(&combined, &["判决", "裁定", "决定书"]) {
        (
            format!("{stem}（生效/在先裁判或审查决定文书）"),
            "证明在先司法/行政程序认定事实、权利效力状态及相关法律依据。".to_string(),
        )
    } else if contains_any_kw(&combined, &["检测", "鉴定", "比对", "测试"]) {
        (
            format!("{stem}（技术检测数据及对比分析结论）"),
            "证明涉案产品或工艺的技术特征及其与权利要求/对比文件的对应关系。".to_string(),
        )
    } else if contains_any_kw(&combined, &["专利", "证书", "登记簿", "授权"]) {
        (
            format!("{stem}（权利权属及法律状态证明文件）"),
            "证明权利人享有合法有效的知识产权及权利保护范围。".to_string(),
        )
    } else if contains_any_kw(&combined, &["邮件", "微信", "沟通", "函"]) {
        (
            format!("{stem}（往来沟通记录及发送时间线）"),
            "证明各方意思表示、沟通协商经过及催告/通知送达事实。".to_string(),
        )
    } else {
        let content = if head_clean.is_empty() {
            stem.clone()
        } else {
            let short: String = head_clean.chars().take(72).collect();
            format!("{stem}（摘要：{short}）")
        };
        let purpose = if matter_code.is_empty() {
            "证明相关案件事实及我方主张依据。".to_string()
        } else {
            format!("证明 {matter_code} 案相关事实及我方主张依据。")
        };
        (content, purpose)
    };

    if !hint.is_empty() {
        proof_purpose = format!("{proof_purpose}（补充要点：{hint}）");
    }

    let abstract_text = format!("{evidence_content}；{proof_purpose}");
    let preview = DossierEvidenceAiPreview {
        evidence_content,
        proof_purpose,
        source_label,
        stage_folder,
        party_role,
        abstract_text,
        ai_used: false,
    };

    let ctx_summary = format!(
        "案件:{}\n文件名:{}\n补充提示:{}\n文档首部文本摘录:{}",
        if matter_code.is_empty() { "(未指定)" } else { &matter_code },
        existing_name,
        if hint.is_empty() { "(无)" } else { hint },
        if head_clean.is_empty() { "(无可提取文本)" } else { &head_clean }
    );

    (preview, ctx_summary)
}

pub async fn enrich_evidence_ai(
    config: AppConfig,
    input: DossierEvidenceAiInput,
) -> Result<DossierEvidenceAiPreview> {
    let cfg_db = config.clone();
    let input_clone = input.clone();
    let (mut base, ctx_summary) = tokio::task::spawn_blocking(move || {
        let wb = open_workbench_conn(&cfg_db.workbench_db_path).ok();
        build_evidence_ai_heuristic(wb.as_ref(), &input_clone)
    })
    .await?;

    if !config.is_ai_ready() {
        return Ok(base);
    }

    let prompt = format!(
        "请根据下方证据文件信息，提炼用于法院《证据目录》的规范字段，只返回 1 个 JSON 对象（勿带 Markdown 代码块），严禁编造未出现的事实：
{{
  \"evidenceContent\": \"证据内容简述（20-60字，概括文件核心载体与事实内容）\",
  \"proofPurpose\": \"证明目的（以「证明……」开头，法言法语、简明准确，30-90字）\",
  \"sourceLabel\": \"证据来源（如：原件核对 / 公证取证原件 / 电子数据 / 复印件（核对原件） / 检测机构出具 / 官方送达文书）\",
  \"stageFolder\": \"01 官方文书 | 02 代理文书 | 03 证据材料 | 04 检测与技术分析 | 05 合同与委托手续 | 06 往来函件与底稿\",
  \"partyRole\": \"我方 | 对方 | 官方 | 第三方\",
  \"abstractText\": \"一句话综合摘要\"
}}

证据上下文:
{ctx_summary}

本地规则初稿: 内容={} | 证明目的={} | 来源={}",
        base.evidence_content, base.proof_purpose, base.source_label
    );

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let resp = config
        .post_chat_completions(&client)
        .json(&config.fast_chat_payload(
            serde_json::json!([
                {"role": "system", "content": "你是中国知产诉讼律师助理，擅长依据证据原文提炼规范、克制的法院《证据目录》证据内容与证明目的。"},
                {"role": "user", "content": prompt}
            ]),
            0.15,
            420,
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
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(json_slice) {
                    if let Some(v) = parsed["evidenceContent"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.evidence_content = v.to_string();
                    }
                    if let Some(v) = parsed["proofPurpose"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.proof_purpose = v.to_string();
                    }
                    if let Some(v) = parsed["sourceLabel"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.source_label = v.to_string();
                    }
                    if let Some(v) = parsed["stageFolder"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        if CANONICAL_STAGE_FOLDERS.contains(&v) {
                            base.stage_folder = v.to_string();
                        }
                    }
                    if let Some(v) = parsed["partyRole"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.party_role = v.to_string();
                    }
                    if let Some(v) = parsed["abstractText"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        base.abstract_text = v.to_string();
                    } else {
                        base.abstract_text = format!("{}；{}", base.evidence_content, base.proof_purpose);
                    }
                    base.ai_used = true;
                }
            }
        }
    }

    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use tempfile::TempDir;

    fn insert_test_matter(
        conn: &Connection,
        matter_code: &str,
        docket_no: &str,
        patent_no: &str,
        internal_docket_no: &str,
        title: &str,
    ) {
        conn.execute(
            "INSERT INTO matters (
                matter_code, client_group, case_type, title, docket_no, patent_no,
                internal_docket_no, forum, parties, health_status, stage_summary,
                archived, created_at, updated_at
             ) VALUES (?1, '测试客户', '民事诉讼', ?2, ?3, ?4, ?5, '法院', '', '推进中', '', 0, '2026-12-01', '2026-12-01')",
            params![matter_code, title, docket_no, patent_no, internal_docket_no],
        )
        .unwrap();
    }

    #[test]
    fn test_parse_legal_filename_fictional_clients() {
        let (_ptmp, pepin) = setup_test_db();
        insert_test_matter(
            &pepin,
            "C-101",
            "（2026）示例民初101号",
            "ZL202210000101.X",
            "",
            "101号专利侵权民事诉讼",
        );
        insert_test_matter(
            &pepin,
            "B-202",
            "5W900202",
            "202220000202.4",
            "INT202330",
            "乙制造202号案｜光伏组件",
        );
        let matcher = MatterMatcher::from_conn(&pepin).unwrap();

        let meta = parse_legal_filename_with_matcher(
            "/tmp/library/Alpha/01-按号证据汇总/101案-被告/101案 - 被告 - 证据23 - 某第三方检验检测有限公司第TEST-2026-0001号检测报告.pdf",
            "101案 - 被告 - 证据23 - 某第三方检验检测有限公司第TEST-2026-0001号检测报告.pdf",
            Some(&matcher),
        );
        assert_eq!(meta.matter_code, "C-101");
        assert_eq!(meta.party_role, "被告");
        assert_eq!(meta.evidence_no, "证据23");
        assert_eq!(meta.evidence_sort_num, 23_000);
        assert_eq!(meta.stage_folder, "03 证据材料");

        let meta_b2 = parse_legal_filename_with_matcher(
            "/tmp/archive/data/其他/EXT202-P20220364-INT202330-转送文件通知书（专利权人）.pdf",
            "EXT202-P20220364-INT202330-转送文件通知书（专利权人）.pdf",
            Some(&matcher),
        );
        assert_eq!(meta_b2.matter_code, "B-202");
        assert_eq!(meta_b2.party_role, "专利权人");
        assert_eq!(meta_b2.stage_folder, "01 官方文书");
    }

    #[test]
    fn test_zero_hardcoded_dynamic_matter_matching() {
        let (_ptmp, pepin) = setup_test_db();
        insert_test_matter(
            &pepin,
            "X-909",
            "（2026）示例民初909号",
            "ZL202110999888.7",
            "INT-909X",
            "全新品牌 909案侵权纠纷",
        );
        let matcher = MatterMatcher::from_conn(&pepin).unwrap();

        let m1 = parse_legal_filename_with_matcher(
            "/tmp/intake/(2026)示例民初909号-开庭传票-2026-12-10.pdf",
            "(2026)示例民初909号-开庭传票-2026-12-10.pdf",
            Some(&matcher),
        );
        assert_eq!(m1.matter_code, "X-909");
        assert_eq!(m1.doc_date, "2026-12-10");

        let m2 = parse_legal_filename_with_matcher(
            "/tmp/intake/ZL202110999888.7-第三方检测报告.pdf",
            "ZL202110999888.7-第三方检测报告.pdf",
            Some(&matcher),
        );
        assert_eq!(m2.matter_code, "X-909");
        assert_eq!(m2.stage_folder, "04 检测与技术分析");
    }

    #[test]
    fn test_dossier_sync_and_natural_evidence_order() {
        let (_ptmp, pepin) = setup_test_db();
        insert_test_matter(
            &pepin,
            "C-101",
            "（2026）示例民初101号",
            "ZL202210000101.X",
            "",
            "101号专利侵权民事诉讼",
        );
        let wdir = TempDir::new().unwrap();
        let wb = open_workbench_conn(&wdir.path().join("wb.db")).unwrap();

        let root_dir = wdir.path().join("mock_library");
        fs::create_dir_all(&root_dir).unwrap();
        fs::write(root_dir.join("101案 - 被告 - 证据10 - 文件B.pdf"), b"content-b").unwrap();
        fs::write(root_dir.join("101案 - 被告 - 证据2 - 文件A.pdf"), b"content-a").unwrap();
        fs::write(root_dir.join("101案 - 被告 - 证据1 - 决定.pdf"), b"content-a").unwrap(); // same sha as 证据2!

        add_dossier_root(&wb, "测试根目录", &root_dir.to_string_lossy(), "").unwrap();
        let summary = sync_with_connections(&wb, &pepin, None, &wdir.path().join("files")).unwrap();
        assert_eq!(summary.total_count, 3);
        assert_eq!(summary.shared_hash_count, 2); // 证据1 & 证据2 share sha256

        let list = list_dossier_entries(&wb, Some("C-101"), None, None, None, None, Some("evidence")).unwrap();
        let evs: Vec<&str> = list.iter().map(|e| e.evidence_no.as_str()).collect();
        assert_eq!(evs, vec!["证据1", "证据2", "证据10"]);
    }

    #[test]
    fn test_live_myna_library_readonly_smoke() {
        let cfg = crate::config::AppConfig::load();
        let pepin_path = &cfg.db_path;
        let myna_root = &cfg.myna_library_root;
        if !pepin_path.exists() || !myna_root.exists() {
            return;
        }
        let wal_exists = Path::new(&format!("{}-wal", pepin_path.display())).exists();
        let pepin = if wal_exists {
            Connection::open_with_flags(
                pepin_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .unwrap()
        } else {
            let uri = format!("file:{}?mode=ro&immutable=1", pepin_path.display());
            Connection::open_with_flags(
                uri,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_URI
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .unwrap()
        };
        let wdir = TempDir::new().unwrap();
        let wb = open_workbench_conn(&wdir.path().join("wb.db")).unwrap();
        let pepin_files = cfg.db_path.parent().unwrap_or(&cfg.pepin_root).join("files");
        let summary = sync_with_connections(&wb, &pepin, Some(myna_root), &pepin_files).unwrap();
        assert!(summary.total_count >= 150, "expected >= 150 real files, got {}", summary.total_count);
    }

    #[test]
    fn test_mega_dossier_scale_family_collapse_and_subfolders() {
        let (_ptmp, _pepin) = setup_test_db();
        let wdir = TempDir::new().unwrap();
        let wb = open_workbench_conn(&wdir.path().join("wb.db")).unwrap();

        wb.execute(
            "INSERT INTO dossier_roots (label, root_path, kind, default_matter_code, enabled, last_scanned_at)
             VALUES ('规模压测根', '/tmp/scale_root', 'registered', '', 1, '')",
            [],
        )
        .unwrap();
        let root_id = wb.last_insert_rowid();

        let tx = wb.unchecked_transaction().unwrap();
        {
            let mut ins = tx
                .prepare(
                    "INSERT INTO dossier_entries (
                        source_kind, root_id, full_path, parent_rel_dir, original_name, ext,
                        size_bytes, file_mtime, sha256, matter_code, stage_folder, party_role,
                        evidence_no, evidence_sort_num, doc_reference_no, starred, path_online,
                        updated_at, pin_label, family_key, version_label
                     ) VALUES (
                        'root', ?1, ?2, ?3, ?4, ?5,
                        1024, '2026-12-01 10:00', ?6, ?7, '03 证据材料', '被告',
                        ?8, ?9, '（2026）沪73知民初1088号', ?10, 1,
                        '2026-12-01', ?11, ?12, ?13
                     )",
                )
                .unwrap();
            // Insert 4,997 normal rows across nested folders
            for i in 0..4997usize {
                let dir = if i % 2 == 0 {
                    format!("01-无效阶段/子卷{}", i % 10)
                } else {
                    format!("02-民事一审/证据组{}", i % 8)
                };
                let mc = if i % 3 == 0 { "XL-101" } else { "YF-201" };
                let name = format!("{mc}_检测报告_{i}.pdf");
                let fk = compute_family_key(None, false, mc, "", &name);
                ins.execute(params![
                    root_id,
                    format!("/tmp/scale_root/{dir}/{name}"),
                    dir,
                    name,
                    "pdf",
                    format!("sha_{i:06}"),
                    mc,
                    format!("证据{}", (i % 50) + 1),
                    ((i % 50) as i64 + 1) * 1000,
                    if i < 5 { 1 } else { 0 },
                    if i == 0 { "庭审必带" } else { "" },
                    fk,
                    ""
                ])
                .unwrap();
            }
            // Insert 3 multi-format representations of the SAME document family
            for (suffix, ext, pin) in [
                ("V1.2_清洁版.docx", "docx", ""),
                ("V1.2_签章扫描件.pdf", "pdf", "定稿提交"),
                ("V1.2_searchable.pdf", "pdf", ""),
            ] {
                let name = format!("XL-101_补充质证意见_{suffix}");
                let fk = compute_family_key(None, false, "XL-101", "", &name);
                let vl = extract_version_label(&name);
                ins.execute(params![
                    root_id,
                    format!("/tmp/scale_root/02-民事一审/质证包/{name}"),
                    "02-民事一审/质证包",
                    name,
                    ext,
                    format!("sha_fam_{ext}_{pin}"),
                    "XL-101",
                    "证据88",
                    88_000i64,
                    0,
                    pin,
                    fk,
                    vl
                ])
                .unwrap();
            }
        }
        tx.commit().unwrap();

        let t0 = std::time::Instant::now();
        let sum = get_dossier_summary(&wb).unwrap();
        assert_eq!(sum.total_count, 5000);
        assert_eq!(sum.starred_count, 5);
        assert_eq!(sum.pinned_count, 2);
        assert_eq!(sum.family_count, 4998);

        let page = query_dossier_page(
            &wb,
            &DossierQueryRequest {
                root_id: Some(root_id),
                rel_dir_prefix: Some("02-民事一审".into()),
                search: Some("补充质证意见".into()),
                group_by_family: Some(true),
                offset: Some(0),
                limit: Some(50),
                ..Default::default()
            },
        )
        .unwrap();
        let elapsed_ms = t0.elapsed().as_millis();
        assert!(elapsed_ms < 1500, "mega dossier query took too long: {elapsed_ms}ms");
        assert_eq!(page.total_matched, 3);
        assert_eq!(page.total_families, 1);
        assert_eq!(page.items[0].family_count, 3);
        assert_eq!(page.items[0].pin_label, "定稿提交");
        assert_eq!(page.items[0].family_members.len(), 3);
        assert!(page.subfolders.iter().any(|s| s.name == "质证包" && s.count == 3));
    }

    #[test]
    fn test_nas_offline_resilience_relink_and_manifest_import() {
        let (_ptmp, pepin) = setup_test_db();
        insert_test_matter(
            &pepin,
            "XL-101",
            "（2026）沪73知民初1088号",
            "ZL202110880012.3",
            "",
            "星澜光电侵害发明专利权纠纷案",
        );
        let wdir = TempDir::new().unwrap();
        let wb = open_workbench_conn(&wdir.path().join("wb.db")).unwrap();

        let nas_a = wdir.path().join("nas_mount_a");
        let nas_b = wdir.path().join("nas_mount_b");
        fs::create_dir_all(nas_a.join("01-核心证据")).unwrap();
        fs::write(nas_a.join("01-核心证据").join("XL-101_开庭传票_V1.pdf"), b"summons-bytes").unwrap();

        let root = add_dossier_root(&wb, "模拟NAS根", &nas_a.to_string_lossy(), "").unwrap();
        let s1 = sync_with_connections(&wb, &pepin, None, &wdir.path().join("files")).unwrap();
        assert_eq!(s1.total_count, 1);
        assert_eq!(s1.offline_count, 0);

        // Star, pin, and freeze in a collection
        let entries = list_dossier_entries(&wb, None, None, None, None, None, None).unwrap();
        let eid = entries[0].id;
        update_dossier_entry(
            &wb,
            None,
            eid,
            UpdateDossierInput {
                starred: Some(true),
                pin_label: Some("庭审必带".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let col = create_collection(&wb, "一审提交批次", "submission", "XL-101", "", &[eid]).unwrap();
        assert_eq!(col.item_count, 1);

        // Simulate NAS unmount (rename nas_a -> nas_b so nas_a disappears)
        fs::rename(&nas_a, &nas_b).unwrap();
        let s2 = sync_with_connections(&wb, &pepin, None, &wdir.path().join("files")).unwrap();
        assert_eq!(s2.total_count, 1); // preserved!
        assert_eq!(s2.offline_count, 1);
        assert_eq!(s2.starred_count, 1);
        assert_eq!(s2.pinned_count, 1);

        // Relink root to new mount point nas_b -> online restored!
        let relinked = relink_dossier_root(&wb, root.id, &nas_b.to_string_lossy()).unwrap();
        assert!(relinked.online);
        let s3 = get_dossier_summary(&wb).unwrap();
        assert_eq!(s3.offline_count, 0);
        let after = get_entry_by_id(&wb, eid).unwrap();
        assert!(after.path_online);
        assert!(after.starred);
        assert_eq!(after.pin_label, "庭审必带");

        // Test offline manifest.jsonl import without NAS mounted
        let man_path = wdir.path().join("manifest.jsonl");
        fs::write(
            &man_path,
            concat!(
                "{\"rel_path\":\"02-补充/XL-101_检测报告_V2_清洁版.docx\",\"size\":2048,\"sha256\":\"abcdef1234567890abcdef\"}\n",
                "{\"rel_path\":\"02-补充/XL-101_检测报告_V2_签章扫描件.pdf\",\"size\":4096,\"sha256\":\"9999991234567890abcdef\"}\n"
            ),
        )
        .unwrap();
        let imp_cnt = import_manifest_jsonl(
            &wb,
            Some(&pepin),
            &man_path.to_string_lossy(),
            "/Volumes/OfflineNAS_Vault/XL_Project",
            "离线NAS清单快照",
            "XL-101",
        )
        .unwrap();
        assert_eq!(imp_cnt, 2);
        let page = query_dossier_page(
            &wb,
            &DossierQueryRequest {
                smart_view: Some("offline".into()),
                group_by_family: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page.total_matched, 2);
        assert_eq!(page.total_families, 1);
        assert_eq!(page.items[0].family_count, 2);
    }

    #[test]
    fn test_evidence_collection_docx_export_and_page_ranges() {
        let (_ptmp, pepin) = setup_test_db();
        insert_test_matter(
            &pepin,
            "E-101",
            "（2026）示例民初101号",
            "ZL202310000101.X",
            "",
            "证据目录生成测试案",
        );
        let wdir = TempDir::new().unwrap();
        let wb = open_workbench_conn(&wdir.path().join("wb.db")).unwrap();

        let pdf1 = wdir.path().join("ev1.pdf");
        let pdf2 = wdir.path().join("ev2.pdf");
        fs::write(&pdf1, b"%PDF-1.4\n1 0 obj<< /Type /Page >>\n2 0 obj<< /Type /Page >>\n3 0 obj<< /Type /Pages /Count 2 >>\n%%EOF").unwrap();
        fs::write(&pdf2, b"%PDF-1.4\n1 0 obj<< /Type /Page >>\n2 0 obj<< /Type /Page >>\n3 0 obj<< /Type /Page >>\n%%EOF").unwrap();

        register_external_files(
            &wb,
            Some(&pepin),
            &[pdf1.to_string_lossy().into(), pdf2.to_string_lossy().into()],
            "E-101",
            Some("03 证据材料"),
        )
        .unwrap();
        let entries = list_dossier_entries(&wb, Some("E-101"), None, None, None, None, None).unwrap();
        let eids: Vec<i64> = entries.iter().map(|e| e.id).collect();
        let col = create_collection(&wb, "开庭一期证据组", "hearing_pack", "E-101", "", &eids).unwrap();

        update_collection_item_meta(
            &wb,
            col.id,
            eids[0],
            UpdateCollectionItemInput {
                evidence_no: Some("证据1".into()),
                evidence_content: Some("权利基础证书及缴费收据".into()),
                proof_purpose: Some("证明专利权合法有效".into()),
                source_label: Some("原件核对".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let detailed = list_collection_items_detailed(&wb, col.id).unwrap();
        assert_eq!(detailed[0].page_count, 2);
        assert_eq!(detailed[0].page_range, "1-2");
        assert_eq!(detailed[1].page_count, 3);
        assert_eq!(detailed[1].page_range, "3-5");

        let mut cfg = crate::config::AppConfig::load();
        cfg.reports_dir = wdir.path().join("reports");
        let (docx_path, bytes) =
            export_collection_evidence_docx(&wb, Some(&pepin), &cfg, col.id, None).unwrap();
        assert!(bytes > 800);
        let zfile = File::open(&docx_path).unwrap();
        let mut archive = zip::ZipArchive::new(zfile).unwrap();
        let mut doc_xml = String::new();
        use std::io::Read;
        archive.by_name("word/document.xml").unwrap().read_to_string(&mut doc_xml).unwrap();
        assert!(doc_xml.contains("证明专利权合法有效"));
        assert!(doc_xml.contains("1-2"));
        assert!(doc_xml.contains("3-5"));
    }

    #[test]
    fn test_inspect_file_content_extracts_docx_xlsx_ofd_text_preview() {
        use std::io::Write;
        let dir = TempDir::new().unwrap();

        // 1. .docx
        let docx_path = dir.path().join("民事答辩状.docx");
        {
            let f = File::create(&docx_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default();
            zw.start_file("word/document.xml", opts).unwrap();
            zw.write_all(
                r#"<w:document><w:body><w:p><w:r><w:t>民事答辩状（一审）&amp; 证据说明</w:t></w:r></w:p></w:body></w:document>"#.as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let docx_res = inspect_file_content(None, &docx_path.to_string_lossy()).unwrap();
        assert_eq!(docx_res.preview_kind, "text");
        let docx_txt = docx_res.text_preview.unwrap();
        assert!(docx_txt.contains("民事答辩状（一审）& 证据说明"), "got: {docx_txt}");

        // 2. .ofd
        let ofd_path = dir.path().join("电子送达回执.ofd");
        {
            let f = File::create(&ofd_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default();
            zw.start_file("Doc_0/Pages/Page_0/Content.xml", opts).unwrap();
            zw.write_all(
                r#"<ofd:Page><ofd:TextCode>示例知识产权法院</ofd:TextCode><ofd:TextCode>（2026）示例知民初108号</ofd:TextCode></ofd:Page>"#.as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let ofd_res = inspect_file_content(None, &ofd_path.to_string_lossy()).unwrap();
        assert_eq!(ofd_res.preview_kind, "text");
        let ofd_txt = ofd_res.text_preview.unwrap();
        assert!(ofd_txt.contains("示例知识产权法院") && ofd_txt.contains("（2026）示例知民初108号"));

        // 3. .xlsx
        let xlsx_path = dir.path().join("费用明细.xlsx");
        {
            let f = File::create(&xlsx_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default();
            zw.start_file("xl/workbook.xml", opts).unwrap();
            zw.write_all(r#"<workbook><sheets><sheet name="汇总"/></sheets></workbook>"#.as_bytes()).unwrap();
            zw.start_file("xl/sharedStrings.xml", opts).unwrap();
            zw.write_all(r#"<sst><si><t>官费收据</t></si><si><t>已核对</t></si></sst>"#.as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        let xlsx_res = inspect_file_content(None, &xlsx_path.to_string_lossy()).unwrap();
        assert_eq!(xlsx_res.preview_kind, "text");
        let xlsx_txt = xlsx_res.text_preview.unwrap();
        assert!(xlsx_txt.contains("[工作表: 汇总]") && xlsx_txt.contains("官费收据"));
    }

    #[test]
    fn test_inspect_file_content_bounds_large_compressed_docx_xml() {
        use std::io::Write;
        let dir = TempDir::new().unwrap();
        let big_docx = dir.path().join("超大专利说明书.docx");
        {
            let f = File::create(&big_docx).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("word/document.xml", opts).unwrap();
            zw.write_all(b"<w:document><w:body>").unwrap();
            // Write ~2.4 MB of repetitive XML payload to exercise bounded zip entry read
            let para = "<w:p><w:r><w:t>技术特征对比分析段落甲乙丙丁</w:t></w:r></w:p>".as_bytes();
            for _ in 0..35_000 {
                zw.write_all(para).unwrap();
            }
            zw.write_all(b"</w:body></w:document>").unwrap();
            zw.finish().unwrap();
        }
        let res = inspect_file_content(None, &big_docx.to_string_lossy()).unwrap();
        assert_eq!(res.preview_kind, "text");
        let txt = res.text_preview.unwrap();
        assert!(txt.contains("技术特征对比分析段落甲乙丙丁"));
        assert!(txt.len() <= 24 * 1024 + 128, "preview exceeded bound: {}", txt.len());
    }

    #[test]
    fn test_build_evidence_ai_heuristic_offline() {
        let dir = TempDir::new().unwrap();
        let pdf_like = dir.path().join("公证书_购买被诉侵权产品取证记录.txt");
        fs::write(&pdf_like, "公证员现场监督封存被诉侵权样品并出具公证书。").unwrap();

        let (prev, ctx) = build_evidence_ai_heuristic(
            None,
            &DossierEvidenceAiInput {
                entry_id: None,
                file_path: pdf_like.to_string_lossy().to_string(),
                matter_code: Some("P-101".into()),
                existing_name: None,
                hint: Some("重点比对密封结构".into()),
            },
        );
        assert!(!prev.ai_used);
        assert_eq!(prev.stage_folder, "03 证据材料");
        assert_eq!(prev.source_label, "公证取证原件");
        assert!(prev.proof_purpose.contains("重点比对密封结构"));
        assert!(prev.evidence_content.contains("公证书"));
        assert!(ctx.contains("P-101"));
    }
}
