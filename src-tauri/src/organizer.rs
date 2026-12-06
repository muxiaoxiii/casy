use crate::config::AppConfig;
use crate::db::{self, now_iso, today_date};
use crate::dossier::{
    self, compute_sha256_bounded, infer_lang_and_audience, normalize_rel_dir,
    parse_legal_filename_with_matcher, register_external_files, MatterMatcher,
    CANONICAL_STAGE_FOLDERS,
};
use crate::models::CreateNodeInput;
use crate::pocket::{
    clamp_canonical_stage, load_pocket_rules, render_destination_folder, resolve_noclobber_path,
    sanitize_path_segment,
};
use crate::recommender::extract_doc_head_text;
use crate::workbench_db::create_quick_todo;
use anyhow::{anyhow, Result};
use chrono::{DateTime, Local};
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use uuid::Uuid;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTidyItem {
    pub selected: bool,
    pub entry_id: Option<i64>,
    pub original_path: String,
    pub original_name: String,
    pub ext: String,
    pub size_bytes: i64,
    pub sha256: String,
    pub matter_code: String,
    pub stage_folder: String,
    pub lang_variant: String,
    pub audience_scope: String,
    pub pin_label: String,
    pub doc_date: String,
    pub date_source: String,
    pub is_messy_name: bool,
    pub is_duplicate: bool,
    pub action_mode: String,
    pub proposed_name: String,
    pub proposed_dir: String,
    pub proposed_path: String,
    pub matched_rule_name: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTidyPlan {
    pub folder_path: String,
    pub naming_style: String,
    pub organize_mode: String,
    pub tidy_score: i32,
    pub total_files: usize,
    pub messy_name_count: usize,
    pub missing_date_count: usize,
    pub loose_root_count: usize,
    pub duplicate_sha_count: usize,
    pub suggested_changes_count: usize,
    pub warnings: Vec<String>,
    pub items: Vec<FolderTidyItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizerExecuteItem {
    pub entry_id: Option<i64>,
    pub original_path: String,
    pub proposed_dir: String,
    pub proposed_name: String,
    pub action_mode: String,
    pub matter_code: String,
    pub stage_folder: String,
    pub lang_variant: String,
    pub audience_scope: String,
    pub pin_label: String,
    pub doc_date: String,
    pub matched_rule_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizerBatchSummary {
    pub batch_id: String,
    pub applied_count: usize,
    pub moved_count: usize,
    pub copied_count: usize,
    pub renamed_count: usize,
    pub tagged_count: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizerOperationRecord {
    pub id: i64,
    pub batch_id: String,
    pub op_kind: String,
    pub rule_name: String,
    pub source_path: String,
    pub target_path: String,
    pub backup_path: String,
    pub matter_code: String,
    pub undone: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizerUndoResult {
    pub batch_id: String,
    pub restored_count: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizerCondition {
    pub field: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OrganizerActions {
    #[serde(default)]
    pub action_mode: String,
    #[serde(default)]
    pub stage_folder: String,
    #[serde(default)]
    pub naming_style: String,
    #[serde(default)]
    pub pin_label: String,
    #[serde(default)]
    pub lang_variant: String,
    #[serde(default)]
    pub audience_scope: String,
    #[serde(default)]
    pub dest_root: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizerRule {
    pub id: i64,
    pub name: String,
    pub watched_folder: String,
    pub enabled: bool,
    pub match_mode: String,
    pub conditions: Vec<OrganizerCondition>,
    pub actions: OrganizerActions,
    pub priority: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertOrganizerRuleInput {
    pub id: Option<i64>,
    pub name: String,
    pub watched_folder: String,
    pub enabled: bool,
    pub match_mode: String,
    pub conditions: Vec<OrganizerCondition>,
    pub actions: OrganizerActions,
    pub priority: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierSyncTarget {
    pub id: i64,
    pub name: String,
    pub matter_code: String,
    pub target_role: String,
    pub source_root_path: String,
    pub target_root_path: String,
    pub filter_stage: String,
    pub filter_pin: String,
    pub preserve_stage_subdirs: bool,
    pub enabled: bool,
    pub target_online: bool,
    pub last_synced_at: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertSyncTargetInput {
    pub id: Option<i64>,
    pub name: String,
    pub matter_code: String,
    pub target_role: String,
    pub source_root_path: String,
    pub target_root_path: String,
    pub filter_stage: String,
    pub filter_pin: String,
    pub preserve_stage_subdirs: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDiffItem {
    pub status: String, // "missing_in_target" | "outdated_in_target" | "extra_in_target" | "synced"
    pub entry_id: Option<i64>,
    pub rel_path: String,
    pub local_path: String,
    pub target_path: String,
    pub size_bytes: i64,
    pub matter_code: String,
    pub stage_folder: String,
    pub lang_variant: String,
    pub audience_scope: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPreviewResult {
    pub target: DossierSyncTarget,
    pub missing_count: usize,
    pub outdated_count: usize,
    pub extra_count: usize,
    pub synced_count: usize,
    pub warnings: Vec<String>,
    pub items: Vec<SyncDiffItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncExecuteResult {
    pub batch_id: String,
    pub pushed_count: usize,
    pub updated_count: usize,
    pub pulled_count: usize,
    pub backup_dir: String,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowupTaskResult {
    pub kind: String,
    pub title: String,
    pub node_code: Option<String>,
    pub todo_id: Option<i64>,
}

fn new_batch_id(prefix: &str) -> String {
    format!("{prefix}-{}", &Uuid::new_v4().simple().to_string()[..8])
}

fn is_messy_filename(name: &str) -> bool {
    static RE_MESSY: OnceLock<Regex> = OnceLock::new();
    let re = RE_MESSY.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:IMG_|WXWork|WeChat|Screenshot|Screen Shot|CleanShot|微信图片|截屏|未命名|新建|Scan_?\d*)|(?:\(\d+\))|(?:final[_\-\s]*FINAL)|(?:\s{2,})",
        )
        .unwrap()
    });
    re.is_match(name)
}

fn extract_content_date(text: &str) -> String {
    static RE_YMD: OnceLock<Regex> = OnceLock::new();
    let re = RE_YMD.get_or_init(|| {
        Regex::new(r"(20\d{2})[-./年](1[0-2]|0?[1-9])[-./月](3[01]|[12]\d|0?[1-9])(?:日|\b|[^0-9]|$)").unwrap()
    });
    if let Some(c) = re.captures(text) {
        if let (Some(y), Some(m), Some(d)) = (c.get(1), c.get(2), c.get(3)) {
            if let (Ok(mi), Ok(di)) = (m.as_str().parse::<u32>(), d.as_str().parse::<u32>()) {
                return format!("{}-{mi:02}-{di:02}", y.as_str());
            }
        }
    }
    String::new()
}

fn file_mtime_date(p: &Path) -> (String, String) {
    if let Ok(md) = fs::metadata(p) {
        if let Ok(st) = md.modified() {
            let dt: DateTime<Local> = st.into();
            return (dt.format("%Y-%m-%d").to_string(), "mtime".into());
        }
    }
    (today_date().format("%Y-%m-%d").to_string(), "mtime".into())
}

fn clean_title_for_organizer(
    original_name: &str,
    matter_code: &str,
    party_role: &str,
    evidence_no: &str,
    doc_date: &str,
) -> String {
    let raw_stem = Path::new(original_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| original_name.to_string());

    static RE_CLEAN: OnceLock<Vec<Regex>> = OnceLock::new();
    let regexes = RE_CLEAN.get_or_init(|| {
        vec![
            Regex::new(r"(?i)[（(]\s*\d+\s*[）)]").unwrap(),
            Regex::new(r"(?i)(?:[_\-\s]*(?:final|FINAL|draft))+").unwrap(),
            Regex::new(r"(?i)(?:^|[_\-\s])(?:EN|CN[\-_]EN|ZH[\-_]EN)(?:[_\-\s]|$)").unwrap(),
            Regex::new(r"20\d{2}[-./_](?:1[0-2]|0?[1-9])[-./_](?:3[01]|[12]\d|0?[1-9])(?:\b|[^0-9]|$)").unwrap(),
            Regex::new(r"^(?:待归案_|微信图片_|截屏_?|Screenshot_?)").unwrap(),
        ]
    });

    let mut clean = raw_stem.clone();
    for re in regexes {
        clean = re.replace_all(&clean, "_").to_string();
    }
    if !matter_code.is_empty() {
        clean = clean.replace(matter_code, "_");
    }
    if !party_role.is_empty() {
        clean = clean.replace(party_role, "_");
    }
    if !evidence_no.is_empty() {
        clean = clean.replace(evidence_no, "_");
    }
    if !doc_date.is_empty() {
        clean = clean.replace(doc_date, "_");
    }

    let parts: Vec<String> = clean
        .split(|c: char| matches!(c, '_' | ' ' | '·' | '-' | '\t'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_path_segment)
        .collect();

    if parts.is_empty() {
        sanitize_path_segment(&raw_stem)
    } else {
        parts.join("_").chars().take(72).collect()
    }
}

fn format_proposed_filename(
    naming_style: &str,
    matter_code: &str,
    party_role: &str,
    evidence_no: &str,
    lang_variant: &str,
    clean_title: &str,
    doc_date: &str,
    ext: &str,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if naming_style == "date_first" {
        if !doc_date.is_empty() {
            parts.push(doc_date.to_string());
        }
        if !matter_code.is_empty() {
            parts.push(matter_code.to_string());
        }
        if lang_variant == "EN" || lang_variant == "BI" {
            parts.push(lang_variant.to_string());
        }
        parts.push(clean_title.to_string());
    } else {
        if !matter_code.is_empty() {
            parts.push(matter_code.to_string());
        }
        if !party_role.is_empty() {
            parts.push(party_role.to_string());
        } else if lang_variant == "EN" || lang_variant == "BI" {
            parts.push(lang_variant.to_string());
        }
        if !evidence_no.is_empty() {
            parts.push(evidence_no.to_string());
        }
        parts.push(clean_title.to_string());
        if !doc_date.is_empty() {
            parts.push(doc_date.to_string());
        }
    }

    let stem = parts
        .into_iter()
        .map(|s| sanitize_path_segment(s.trim()))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    let dot_ext = if ext.trim().is_empty() {
        String::new()
    } else {
        format!(".{}", ext.trim().trim_start_matches('.').to_lowercase())
    };
    format!("{stem}{dot_ext}")
}

fn transfer_file_safe(src: &Path, dest: &Path, is_move: bool, sha: &str) -> Result<PathBuf> {
    if !src.exists() || !src.is_file() {
        return Err(anyhow!("源文件不存在或非普通文件: {}", src.display()));
    }
    let ext = dest
        .extension()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let dest_dir = dest
        .parent()
        .ok_or_else(|| anyhow!("无效目标目录: {}", dest.display()))?;
    fs::create_dir_all(dest_dir)?;

    // Exact same path check
    if src == dest {
        return Ok(dest.to_path_buf());
    }

    // Case-insensitive APFS rename shortcut when staying in the same directory
    let (target, same_hash_exists) = if src.parent() == Some(dest_dir) && dest.exists() {
        // Rename via unique alt if collision with another file
        resolve_noclobber_path(dest_dir, &stem, &ext, sha)
    } else {
        resolve_noclobber_path(dest_dir, &stem, &ext, sha)
    };

    let src_len = fs::metadata(src)?.len();
    if !same_hash_exists {
        fs::copy(src, &target)?;
        let copied_len = fs::metadata(&target)?.len();
        if copied_len != src_len {
            let _ = fs::remove_file(&target);
            return Err(anyhow!(
                "复制完整性校验失败: 源文件 {src_len}B 与目标 {}B 不一致",
                copied_len
            ));
        }
    }
    if is_move && src != target {
        fs::remove_file(src)?;
    }
    Ok(target)
}

fn update_dossier_after_file_op(
    wb: &Connection,
    pepin: Option<&Connection>,
    entry_id: Option<i64>,
    old_path: &str,
    new_path: &Path,
    matter_code: &str,
    stage_folder: &str,
    lang_variant: &str,
    audience_scope: &str,
    pin_label: &str,
) -> Result<Option<i64>> {
    let new_path_str = new_path.to_string_lossy().to_string();
    let new_name = new_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let resolved_id = if let Some(eid) = entry_id {
        Some(eid)
    } else {
        wb.query_row(
            "SELECT id FROM dossier_entries WHERE full_path = ?1 LIMIT 1",
            params![old_path],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    };

    let now = now_iso();
    if let Some(id) = resolved_id {
        let root_id_opt: Option<i64> = wb
            .query_row(
                "SELECT root_id FROM dossier_entries WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .ok()
            .flatten();
        let parent_rel_dir = if let Some(rid) = root_id_opt {
            if let Ok(root_p) = wb.query_row(
                "SELECT root_path FROM dossier_roots WHERE id = ?1",
                params![rid],
                |r| r.get::<_, String>(0),
            ) {
                new_path
                    .parent()
                    .and_then(|p| p.strip_prefix(Path::new(&root_p)).ok())
                    .map(|r| normalize_rel_dir(&r.to_string_lossy()))
                    .unwrap_or_default()
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        let existing = dossier::get_entry_by_id(wb, id)?;
        let eff_mc = if matter_code.trim().is_empty() {
            existing.matter_code
        } else {
            matter_code.trim().to_string()
        };
        let fk = dossier::compute_family_key(
            Some(id),
            existing.family_detached,
            &eff_mc,
            &existing.doc_reference_no,
            &new_name,
        );
        let vl = dossier::extract_version_label(&new_name);
        wb.execute(
            "UPDATE dossier_entries SET
                full_path = ?1,
                parent_rel_dir = CASE WHEN ?2 != '' THEN ?2 ELSE parent_rel_dir END,
                original_name = ?3,
                matter_code = ?4,
                stage_folder = CASE WHEN ?5 != '' THEN ?5 ELSE stage_folder END,
                lang_variant = CASE WHEN ?6 != '' THEN ?6 ELSE lang_variant END,
                audience_scope = CASE WHEN ?7 != '' THEN ?7 ELSE audience_scope END,
                pin_label = CASE WHEN ?8 != '' THEN ?8 ELSE pin_label END,
                family_key = ?9,
                version_label = CASE WHEN ?10 != '' THEN ?10 ELSE version_label END,
                path_online = 1,
                updated_at = ?11
             WHERE id = ?12",
            params![
                new_path_str,
                parent_rel_dir,
                new_name,
                eff_mc,
                stage_folder,
                lang_variant,
                audience_scope,
                pin_label,
                fk,
                vl,
                now,
                id
            ],
        )?;
        Ok(Some(id))
    } else {
        let _ = register_external_files(
            wb,
            pepin,
            &[new_path_str.clone()],
            matter_code,
            if stage_folder.is_empty() {
                None
            } else {
                Some(stage_folder)
            },
        );
        let id_opt = wb
            .query_row(
                "SELECT id FROM dossier_entries WHERE full_path = ?1 LIMIT 1",
                params![new_path_str],
                |r| r.get::<_, i64>(0),
            )
            .optional()?;
        if let Some(nid) = id_opt {
            if !lang_variant.is_empty() || !audience_scope.is_empty() || !pin_label.is_empty() {
                let _ = wb.execute(
                    "UPDATE dossier_entries SET
                        lang_variant = CASE WHEN ?1 != '' THEN ?1 ELSE lang_variant END,
                        audience_scope = CASE WHEN ?2 != '' THEN ?2 ELSE audience_scope END,
                        pin_label = CASE WHEN ?3 != '' THEN ?3 ELSE pin_label END,
                        updated_at = ?4
                     WHERE id = ?5",
                    params![lang_variant, audience_scope, pin_label, now, nid],
                );
            }
        }
        Ok(id_opt)
    }
}

pub fn scan_folder_tidy_plan(
    wb: &Connection,
    pepin: Option<&Connection>,
    config: &AppConfig,
    folder_path: &str,
    naming_style: Option<&str>,
    organize_mode: Option<&str>,
) -> Result<FolderTidyPlan> {
    let base = Path::new(folder_path.trim());
    if !base.exists() || !base.is_dir() {
        return Err(anyhow!("目标目录不存在或不可访问: {folder_path}"));
    }
    let style = naming_style.unwrap_or("legal_standard");
    let mode = organize_mode.unwrap_or("in_place_stage");
    let matcher = pepin.and_then(|c| MatterMatcher::from_conn(c).ok());
    let rules = load_pocket_rules(config);
    let today = today_date();
    let all_matters = pepin
        .and_then(|c| db::list_matters(c, today, None, None, true).ok())
        .unwrap_or_default();

    // Preload existing DB IDs/overrides keyed by full_path
    let mut db_by_path: HashMap<String, (i64, String, String, String, String, String)> =
        HashMap::new();
    {
        let mut stmt = wb.prepare(
            "SELECT id, full_path, matter_code, stage_folder, pin_label, lang_variant, audience_scope
             FROM dossier_entries",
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
            let (id, fp, mc, sf, pl, lv, aud) = r?;
            db_by_path.insert(fp, (id, mc, sf, pl, lv, aud));
        }
    }

    let mut items = Vec::new();
    let mut seen_shas: HashSet<String> = HashSet::new();
    let mut messy_name_count = 0usize;
    let mut missing_date_count = 0usize;
    let mut loose_root_count = 0usize;
    let mut duplicate_sha_count = 0usize;

    for entry in WalkDir::new(base)
        .follow_links(false)
        .max_depth(8)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            e.depth() == 0
                || (!name.starts_with('.') && name != "node_modules" && name != "__pycache__")
        })
        .take(2500)
    {
        let Ok(de) = entry else {
            continue;
        };
        if !de.file_type().is_file() {
            continue;
        }
        let p = de.path();
        let orig = de.file_name().to_string_lossy().to_string();
        let full_str = p.to_string_lossy().to_string();
        let ext = p
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let size_bytes = fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0);
        let sha = compute_sha256_bounded(p, size_bytes);
        let is_duplicate = !sha.is_empty() && !seen_shas.insert(sha.clone());
        if is_duplicate {
            duplicate_sha_count += 1;
        }

        let in_root_loose = p.parent() == Some(base);
        if in_root_loose {
            loose_root_count += 1;
        }

        let mut parsed = parse_legal_filename_with_matcher(&full_str, &orig, matcher.as_ref());
        let (inf_lang, inf_aud) = infer_lang_and_audience(&orig);

        let (entry_id, db_mc, db_sf, db_pin, db_lang, db_aud) = db_by_path
            .get(&full_str)
            .cloned()
            .map(|(id, mc, sf, pl, lv, aud)| (Some(id), mc, sf, pl, lv, aud))
            .unwrap_or((None, String::new(), String::new(), String::new(), String::new(), String::new()));

        let eff_mc = if !db_mc.is_empty() { db_mc } else { parsed.matter_code.clone() };
        let eff_sf = if !db_sf.is_empty() {
            db_sf
        } else {
            parsed.stage_folder.clone()
        };
        let eff_lang = if !db_lang.is_empty() { db_lang } else { inf_lang };
        let eff_aud = if !db_aud.is_empty() { db_aud } else { inf_aud };

        let (doc_date, date_source) = if !parsed.doc_date.is_empty() {
            (parsed.doc_date.clone(), "filename".into())
        } else {
            missing_date_count += 1;
            let head = extract_doc_head_text(p);
            let content_d = extract_content_date(&head);
            if !content_d.is_empty() {
                (content_d, "content".into())
            } else {
                file_mtime_date(p)
            }
        };

        // Also rescue matter_code from content text if filename gave none
        let mut final_mc = eff_mc;
        if final_mc.is_empty() {
            let head = extract_doc_head_text(p);
            if let Some(m) = matcher.as_ref() {
                let (m_hit, _) = m.match_text(&head);
                if !m_hit.is_empty() {
                    final_mc = m_hit;
                }
            }
        }
        parsed.matter_code = final_mc.clone();

        let messy = is_messy_filename(&orig) || parsed.doc_date.is_empty() && final_mc.is_empty();
        if messy {
            messy_name_count += 1;
        }

        let clean_title = clean_title_for_organizer(
            &orig,
            &final_mc,
            &parsed.party_role,
            &parsed.evidence_no,
            &doc_date,
        );
        let proposed_name = format_proposed_filename(
            style,
            &final_mc,
            &parsed.party_role,
            &parsed.evidence_no,
            &eff_lang,
            &clean_title,
            &doc_date,
            &ext,
        );

        let safe_stage = clamp_canonical_stage(&eff_sf);
        let target_dir_pb = match mode {
            "rename_only" => p.parent().unwrap_or(base).to_path_buf(),
            "vault_route" => {
                let matter_opt = all_matters.iter().find(|m| m.matter_code == final_mc);
                render_destination_folder(&rules, matter_opt, &safe_stage)
            }
            _ => {
                if final_mc.is_empty() {
                    base.join("00_待归案收件箱")
                } else {
                    base.join(&final_mc).join(&safe_stage)
                }
            }
        };
        let proposed_dir = target_dir_pb.to_string_lossy().to_string();
        let proposed_path = target_dir_pb
            .join(&proposed_name)
            .to_string_lossy()
            .to_string();

        let action_mode = if mode == "rename_only" {
            "rename_only".to_string()
        } else {
            "move".to_string()
        };
        let needs_change = proposed_path != full_str;
        let mut warnings = Vec::new();
        if is_duplicate {
            warnings.push("目录内存在相同 SHA-256 重复文件".into());
        }
        if final_mc.is_empty() {
            warnings.push("未识别案件编号，将暂放待归案目录".into());
        }

        items.push(FolderTidyItem {
            selected: needs_change,
            entry_id,
            original_path: full_str,
            original_name: orig,
            ext,
            size_bytes,
            sha256: sha,
            matter_code: final_mc,
            stage_folder: safe_stage,
            lang_variant: eff_lang,
            audience_scope: eff_aud,
            pin_label: db_pin,
            doc_date,
            date_source,
            is_messy_name: messy,
            is_duplicate,
            action_mode,
            proposed_name,
            proposed_dir,
            proposed_path,
            matched_rule_name: None,
            warnings,
        });
    }

    let total_files = items.len();
    let suggested_changes_count = items.iter().filter(|x| x.selected).count();
    let tidy_score = if total_files == 0 {
        100
    } else {
        let n = total_files as f64;
        let penalty = (messy_name_count as f64 / n) * 35.0
            + (missing_date_count as f64 / n) * 25.0
            + (loose_root_count as f64 / n) * 25.0
            + (duplicate_sha_count as f64 / n) * 15.0;
        (100.0 - penalty).round().clamp(0.0, 100.0) as i32
    };

    Ok(FolderTidyPlan {
        folder_path: base.to_string_lossy().to_string(),
        naming_style: style.to_string(),
        organize_mode: mode.to_string(),
        tidy_score,
        total_files,
        messy_name_count,
        missing_date_count,
        loose_root_count,
        duplicate_sha_count,
        suggested_changes_count,
        warnings: Vec::new(),
        items,
    })
}

pub fn execute_organizer_plan(
    wb: &Connection,
    pepin: Option<&Connection>,
    items: &[OrganizerExecuteItem],
) -> Result<OrganizerBatchSummary> {
    if items.is_empty() {
        return Err(anyhow!("请至少勾选一项整理操作"));
    }
    let batch_id = new_batch_id("org");
    let now = now_iso();
    let mut moved_count = 0usize;
    let mut copied_count = 0usize;
    let mut renamed_count = 0usize;
    let mut tagged_count = 0usize;
    let mut errors = Vec::new();

    for it in items {
        let src = Path::new(it.original_path.trim());
        if !src.exists() || !src.is_file() {
            errors.push(format!("源文件不存在：{}", it.original_path));
            continue;
        }
        let size = fs::metadata(src).map(|m| m.len() as i64).unwrap_or(0);
        let sha = compute_sha256_bounded(src, size);
        let rule_name = it.matched_rule_name.clone().unwrap_or_default();

        if it.action_mode == "tag_only" {
            let eid = update_dossier_after_file_op(
                wb,
                pepin,
                it.entry_id,
                &it.original_path,
                src,
                &it.matter_code,
                &it.stage_folder,
                &it.lang_variant,
                &it.audience_scope,
                &it.pin_label,
            )?;
            let _ = wb.execute(
                "INSERT INTO organizer_operations (
                    batch_id, op_kind, rule_name, source_path, target_path, backup_path,
                    entry_id, prev_name, sha256, matter_code, undone, created_at
                 ) VALUES (?1, 'tag_only', ?2, ?3, ?3, '', ?4, ?5, ?6, ?7, 0, ?8)",
                params![
                    batch_id,
                    rule_name,
                    it.original_path,
                    eid,
                    src.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                    sha,
                    it.matter_code,
                    now
                ],
            );
            tagged_count += 1;
            continue;
        }

        let target_dir = if it.action_mode == "rename_only" || it.proposed_dir.trim().is_empty() {
            src.parent().unwrap_or_else(|| Path::new("/tmp")).to_path_buf()
        } else {
            PathBuf::from(it.proposed_dir.trim())
        };
        let clean_name = sanitize_path_segment(it.proposed_name.trim());
        if clean_name.is_empty() {
            errors.push(format!("目标文件名为空：{}", it.original_path));
            continue;
        }
        let dest = target_dir.join(&clean_name);
        let is_move = it.action_mode == "move" || it.action_mode == "rename_only";
        let actual_dest = match transfer_file_safe(src, &dest, is_move, &sha) {
            Ok(p) => p,
            Err(e) => {
                errors.push(format!("处理 {} 失败: {e}", it.original_path));
                continue;
            }
        };

        let eid = update_dossier_after_file_op(
            wb,
            pepin,
            it.entry_id,
            &it.original_path,
            &actual_dest,
            &it.matter_code,
            &it.stage_folder,
            &it.lang_variant,
            &it.audience_scope,
            &it.pin_label,
        )?;
        let op_kind = if it.action_mode == "rename_only" {
            renamed_count += 1;
            "rename"
        } else if is_move {
            moved_count += 1;
            "move"
        } else {
            copied_count += 1;
            "copy"
        };

        let _ = wb.execute(
            "INSERT INTO organizer_operations (
                batch_id, op_kind, rule_name, source_path, target_path, backup_path,
                entry_id, prev_name, sha256, matter_code, undone, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, ?7, ?8, ?9, 0, ?10)",
            params![
                batch_id,
                op_kind,
                rule_name,
                it.original_path,
                actual_dest.to_string_lossy().to_string(),
                eid,
                src.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                sha,
                it.matter_code,
                now
            ],
        );
    }

    Ok(OrganizerBatchSummary {
        batch_id,
        applied_count: moved_count + copied_count + renamed_count + tagged_count,
        moved_count,
        copied_count,
        renamed_count,
        tagged_count,
        errors,
    })
}

pub fn physical_rename_entry(
    wb: &Connection,
    pepin: Option<&Connection>,
    entry_id: i64,
    new_file_name: &str,
) -> Result<(dossier::DossierEntry, String)> {
    let existing = dossier::get_entry_by_id(wb, entry_id)?;
    let src = Path::new(&existing.full_path);
    if !existing.path_online || !src.exists() || !src.is_file() {
        return Err(anyhow!("当前文件离线或不存在，无法物理重命名"));
    }
    let normalized = new_file_name.trim().replace(" · ", "_");
    let clean = sanitize_path_segment(&normalized);
    if clean.is_empty() {
        return Err(anyhow!("新文件名不能为空"));
    }
    let final_name = if Path::new(&clean).extension().is_none() && !existing.ext.is_empty() {
        format!("{clean}.{}", existing.ext)
    } else {
        clean
    };
    let parent_dir = src
        .parent()
        .ok_or_else(|| anyhow!("无法识别所在目录"))?
        .to_path_buf();
    let res = execute_organizer_plan(
        wb,
        pepin,
        &[OrganizerExecuteItem {
            entry_id: Some(entry_id),
            original_path: existing.full_path.clone(),
            proposed_dir: parent_dir.to_string_lossy().to_string(),
            proposed_name: final_name,
            action_mode: "rename_only".into(),
            matter_code: existing.matter_code,
            stage_folder: existing.stage_folder,
            lang_variant: existing.lang_variant,
            audience_scope: existing.audience_scope,
            pin_label: existing.pin_label,
            doc_date: existing.doc_date,
            matched_rule_name: Some("单文件规范重命名".into()),
        }],
    )?;
    if !res.errors.is_empty() {
        return Err(anyhow!("{}", res.errors.join("; ")));
    }
    Ok((dossier::get_entry_by_id(wb, entry_id)?, res.batch_id))
}

pub fn list_organizer_batches(
    wb: &Connection,
    limit: usize,
) -> Result<Vec<OrganizerOperationRecord>> {
    let mut stmt = wb.prepare(
        "SELECT id, batch_id, op_kind, rule_name, source_path, target_path, backup_path,
                matter_code, undone, created_at
         FROM organizer_operations
         ORDER BY id DESC
         LIMIT ?1",
    )?;
    let list = stmt
        .query_map(params![limit.clamp(1, 200) as i64], |r| {
            Ok(OrganizerOperationRecord {
                id: r.get(0)?,
                batch_id: r.get(1)?,
                op_kind: r.get(2)?,
                rule_name: r.get(3)?,
                source_path: r.get(4)?,
                target_path: r.get(5)?,
                backup_path: r.get(6)?,
                matter_code: r.get(7)?,
                undone: r.get::<_, i64>(8)? != 0,
                created_at: r.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(list)
}

pub fn undo_organizer_batch(wb: &Connection, batch_id: &str) -> Result<OrganizerUndoResult> {
    let mut stmt = wb.prepare(
        "SELECT id, op_kind, source_path, target_path, backup_path, entry_id, prev_name, sha256, undone
         FROM organizer_operations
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
                r.get::<_, String>(4)?,
                r.get::<_, Option<i64>>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, i64>(8)? != 0,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut restored_count = 0usize;
    let mut warnings = Vec::new();
    let now = now_iso();

    for (id, op_kind, src_str, tgt_str, bak_str, eid_opt, prev_name, sha, already_undone) in rows {
        if already_undone {
            continue;
        }
        let src_p = Path::new(&src_str);
        let tgt_p = Path::new(&tgt_str);
        let bak_p = Path::new(&bak_str);

        match op_kind.as_str() {
            "move" | "rename" => {
                if tgt_p.exists() && !src_p.exists() {
                    if let Err(e) = transfer_file_safe(tgt_p, src_p, true, &sha) {
                        warnings.push(format!("还原移动失败 ({tgt_str} -> {src_str}): {e}"));
                        continue;
                    }
                    if let Some(eid) = eid_opt {
                        let fk = wb
                            .query_row(
                                "SELECT matter_code, doc_reference_no, family_detached FROM dossier_entries WHERE id = ?1",
                                params![eid],
                                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)? != 0)),
                            )
                            .ok()
                            .map(|(mc, rf, det)| dossier::compute_family_key(Some(eid), det, &mc, &rf, &prev_name))
                            .unwrap_or_default();
                        let _ = wb.execute(
                            "UPDATE dossier_entries
                             SET full_path = ?1, original_name = ?2, family_key = CASE WHEN ?3 != '' THEN ?3 ELSE family_key END, updated_at = ?4
                             WHERE id = ?5",
                            params![src_str, prev_name, fk, now, eid],
                        );
                    }
                    restored_count += 1;
                } else {
                    warnings.push(format!("无法还原路径（目标缺失或原文件已占用）：{src_str}"));
                }
            }
            "copy" | "sync_push_new" => {
                if tgt_p.exists() {
                    let _ = fs::remove_file(tgt_p);
                }
                if op_kind == "copy" {
                    let _ = wb.execute("DELETE FROM dossier_entries WHERE full_path = ?1", params![tgt_str]);
                }
                restored_count += 1;
            }
            "sync_push_update" => {
                if !bak_str.is_empty() && bak_p.exists() {
                    if tgt_p.exists() {
                        let _ = fs::remove_file(tgt_p);
                    }
                    if let Err(e) = fs::copy(bak_p, tgt_p) {
                        warnings.push(format!("恢复共享盘旧版备份失败 ({bak_str}): {e}"));
                        continue;
                    }
                    let _ = fs::remove_file(bak_p);
                    restored_count += 1;
                } else {
                    warnings.push(format!("找不到历史备份文件：{bak_str}"));
                }
            }
            "sync_pull_extra" => {
                if tgt_p.exists() {
                    let _ = fs::remove_file(tgt_p);
                }
                let _ = wb.execute("DELETE FROM dossier_entries WHERE full_path = ?1", params![tgt_str]);
                restored_count += 1;
            }
            "tag_only" => {
                restored_count += 1;
            }
            _ => {}
        }

        let _ = wb.execute(
            "UPDATE organizer_operations SET undone = 1 WHERE id = ?1",
            params![id],
        );
    }

    Ok(OrganizerUndoResult {
        batch_id: batch_id.to_string(),
        restored_count,
        warnings,
    })
}

pub fn list_organizer_rules(wb: &Connection) -> Result<Vec<OrganizerRule>> {
    let mut stmt = wb.prepare(
        "SELECT id, name, watched_folder, enabled, match_mode, conditions_json, actions_json,
                priority, created_at, updated_at
         FROM organizer_rules
         ORDER BY priority ASC, id ASC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            let cond_json: String = r.get(5)?;
            let act_json: String = r.get(6)?;
            Ok(OrganizerRule {
                id: r.get(0)?,
                name: r.get(1)?,
                watched_folder: r.get(2)?,
                enabled: r.get::<_, i64>(3)? != 0,
                match_mode: r.get(4)?,
                conditions: serde_json::from_str(&cond_json).unwrap_or_default(),
                actions: serde_json::from_str(&act_json).unwrap_or_default(),
                priority: r.get(7)?,
                created_at: r.get(8)?,
                updated_at: r.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn upsert_organizer_rule(
    wb: &Connection,
    input: UpsertOrganizerRuleInput,
) -> Result<OrganizerRule> {
    let clean_name = input.name.trim();
    if clean_name.is_empty() {
        return Err(anyhow!("规则名称不能为空"));
    }
    let now = now_iso();
    let cond_json = serde_json::to_string(&input.conditions)?;
    let act_json = serde_json::to_string(&input.actions)?;
    let mode = if input.match_mode == "any" { "any" } else { "all" };

    let id = if let Some(eid) = input.id.filter(|&v| v > 0) {
        wb.execute(
            "UPDATE organizer_rules SET
                name = ?1, watched_folder = ?2, enabled = ?3, match_mode = ?4,
                conditions_json = ?5, actions_json = ?6, priority = ?7, updated_at = ?8
             WHERE id = ?9",
            params![
                clean_name,
                input.watched_folder.trim(),
                if input.enabled { 1 } else { 0 },
                mode,
                cond_json,
                act_json,
                input.priority,
                now,
                eid
            ],
        )?;
        eid
    } else {
        wb.execute(
            "INSERT INTO organizer_rules (
                name, watched_folder, enabled, match_mode, conditions_json, actions_json,
                priority, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                clean_name,
                input.watched_folder.trim(),
                if input.enabled { 1 } else { 0 },
                mode,
                cond_json,
                act_json,
                input.priority,
                now
            ],
        )?;
        wb.last_insert_rowid()
    };

    list_organizer_rules(wb)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| anyhow!("保存规则后读取失败"))
}

pub fn delete_organizer_rule(wb: &Connection, rule_id: i64) -> Result<()> {
    wb.execute("DELETE FROM organizer_rules WHERE id = ?1", params![rule_id])?;
    Ok(())
}

fn evaluate_single_condition(
    cond: &OrganizerCondition,
    file_path: &Path,
    file_name: &str,
    ext: &str,
    size_bytes: i64,
    matter_code: &str,
    lang_variant: &str,
    cached_head: &mut Option<String>,
) -> bool {
    let val = cond.value.trim();
    if val.is_empty() {
        return true;
    }
    match cond.field.as_str() {
        "ext_in" => {
            let exts: Vec<String> = val
                .split(|c: char| matches!(c, ',' | ';' | ' ' | '|'))
                .map(|s| s.trim().trim_start_matches('.').to_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            exts.iter().any(|x| x == ext)
        }
        "name_contains" => file_name.to_lowercase().contains(&val.to_lowercase()),
        "name_regex" => Regex::new(val)
            .map(|re| re.is_match(file_name))
            .unwrap_or(false),
        "content_contains" => {
            if cached_head.is_none() {
                *cached_head = Some(extract_doc_head_text(file_path));
            }
            cached_head
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&val.to_lowercase())
        }
        "lang_is" => lang_variant.eq_ignore_ascii_case(val),
        "matter_code_is" => matter_code.eq_ignore_ascii_case(val),
        "min_size_kb" => val
            .parse::<i64>()
            .map(|kb| size_bytes >= kb * 1024)
            .unwrap_or(false),
        "older_than_days" => {
            let days = val.parse::<i64>().unwrap_or(0);
            if let Ok(md) = fs::metadata(file_path) {
                if let Ok(st) = md.modified() {
                    if let Ok(elapsed) = std::time::SystemTime::now().duration_since(st) {
                        return (elapsed.as_secs() as i64) >= days * 86_400;
                    }
                }
            }
            false
        }
        _ => false,
    }
}

fn rule_matches_file(
    rule: &OrganizerRule,
    file_path: &Path,
    file_name: &str,
    ext: &str,
    size_bytes: i64,
    matter_code: &str,
    lang_variant: &str,
    cached_head: &mut Option<String>,
) -> bool {
    if !rule.enabled || rule.conditions.is_empty() {
        return false;
    }
    if rule.match_mode == "any" {
        rule.conditions.iter().any(|c| {
            evaluate_single_condition(
                c,
                file_path,
                file_name,
                ext,
                size_bytes,
                matter_code,
                lang_variant,
                cached_head,
            )
        })
    } else {
        rule.conditions.iter().all(|c| {
            evaluate_single_condition(
                c,
                file_path,
                file_name,
                ext,
                size_bytes,
                matter_code,
                lang_variant,
                cached_head,
            )
        })
    }
}

pub fn dry_run_rules(
    wb: &Connection,
    pepin: Option<&Connection>,
    config: &AppConfig,
    folder_path: &str,
) -> Result<FolderTidyPlan> {
    let mut plan = scan_folder_tidy_plan(wb, pepin, config, folder_path, None, None)?;
    let rules = list_organizer_rules(wb)?;
    let base = Path::new(folder_path.trim());

    let mut global_warnings: Vec<String> = Vec::new();
    for r in &rules {
        if r.enabled && !r.actions.dest_root.trim().is_empty() {
            let dr = Path::new(r.actions.dest_root.trim());
            if !dr.exists() {
                global_warnings.push(format!(
                    "规则「{}」目标目录当前离线或不可达：{}",
                    r.name, r.actions.dest_root
                ));
            }
        }
    }

    let mut matched_items: Vec<FolderTidyItem> = Vec::new();
    for mut item in plan.items {
        let p = Path::new(&item.original_path);
        let mut head_cache: Option<String> = None;
        let matched = rules.iter().find(|r| {
            if !r.watched_folder.trim().is_empty()
                && normalize_rel_dir(r.watched_folder.trim())
                    != normalize_rel_dir(base.to_string_lossy().as_ref())
            {
                return false;
            }
            rule_matches_file(
                r,
                p,
                &item.original_name,
                &item.ext,
                item.size_bytes,
                &item.matter_code,
                &item.lang_variant,
                &mut head_cache,
            )
        });
        let Some(rule) = matched else {
            continue;
        };

        item.matched_rule_name = Some(rule.name.clone());
        if !rule.actions.stage_folder.trim().is_empty() {
            item.stage_folder = clamp_canonical_stage(&rule.actions.stage_folder);
        }
        if !rule.actions.lang_variant.trim().is_empty() {
            item.lang_variant = rule.actions.lang_variant.trim().to_string();
        }
        if !rule.actions.audience_scope.trim().is_empty() {
            item.audience_scope = rule.actions.audience_scope.trim().to_string();
        }
        if !rule.actions.pin_label.trim().is_empty() {
            item.pin_label = rule.actions.pin_label.trim().to_string();
        }
        let act_mode = if rule.actions.action_mode.trim().is_empty() {
            "move".to_string()
        } else {
            rule.actions.action_mode.trim().to_string()
        };
        item.action_mode = act_mode.clone();

        if act_mode == "tag_only" {
            item.proposed_name = item.original_name.clone();
            item.proposed_dir = p
                .parent()
                .unwrap_or(base)
                .to_string_lossy()
                .to_string();
            item.proposed_path = item.original_path.clone();
        } else {
            if !rule.actions.naming_style.trim().is_empty() {
                let clean = clean_title_for_organizer(
                    &item.original_name,
                    &item.matter_code,
                    "",
                    "",
                    &item.doc_date,
                );
                item.proposed_name = format_proposed_filename(
                    &rule.actions.naming_style,
                    &item.matter_code,
                    "",
                    "",
                    &item.lang_variant,
                    &clean,
                    &item.doc_date,
                    &item.ext,
                );
            }
            if !rule.actions.dest_root.trim().is_empty() {
                let dr = Path::new(rule.actions.dest_root.trim());
                if !dr.exists() {
                    item.warnings
                        .push(format!("目标目录离线不可达：{}", rule.actions.dest_root));
                }
                let dir_pb = if item.matter_code.is_empty() {
                    dr.join(&item.stage_folder)
                } else {
                    dr.join(&item.matter_code).join(&item.stage_folder)
                };
                item.proposed_dir = dir_pb.to_string_lossy().to_string();
                item.proposed_path = dir_pb
                    .join(&item.proposed_name)
                    .to_string_lossy()
                    .to_string();
            } else if act_mode == "rename_only" {
                item.proposed_dir = p
                    .parent()
                    .unwrap_or(base)
                    .to_string_lossy()
                    .to_string();
                item.proposed_path = Path::new(&item.proposed_dir)
                    .join(&item.proposed_name)
                    .to_string_lossy()
                    .to_string();
            } else {
                let dir_pb = if item.matter_code.is_empty() {
                    base.join(&item.stage_folder)
                } else {
                    base.join(&item.matter_code).join(&item.stage_folder)
                };
                item.proposed_dir = dir_pb.to_string_lossy().to_string();
                item.proposed_path = dir_pb
                    .join(&item.proposed_name)
                    .to_string_lossy()
                    .to_string();
            }
        }
        item.selected = true;
        matched_items.push(item);
    }

    plan.suggested_changes_count = matched_items.len();
    plan.warnings = global_warnings;
    plan.items = matched_items;
    Ok(plan)
}

pub fn run_organizer_rules(
    wb: &Connection,
    pepin: Option<&Connection>,
    config: &AppConfig,
    folder_path: &str,
) -> Result<OrganizerBatchSummary> {
    let plan = dry_run_rules(wb, pepin, config, folder_path)?;
    if plan.items.is_empty() {
        return Ok(OrganizerBatchSummary {
            batch_id: new_batch_id("org"),
            applied_count: 0,
            moved_count: 0,
            copied_count: 0,
            renamed_count: 0,
            tagged_count: 0,
            errors: Vec::new(),
        });
    }
    let exec_items: Vec<OrganizerExecuteItem> = plan
        .items
        .into_iter()
        .map(|i| OrganizerExecuteItem {
            entry_id: i.entry_id,
            original_path: i.original_path,
            proposed_dir: i.proposed_dir,
            proposed_name: i.proposed_name,
            action_mode: i.action_mode,
            matter_code: i.matter_code,
            stage_folder: i.stage_folder,
            lang_variant: i.lang_variant,
            audience_scope: i.audience_scope,
            pin_label: i.pin_label,
            doc_date: i.doc_date,
            matched_rule_name: i.matched_rule_name,
        })
        .collect();
    execute_organizer_plan(wb, pepin, &exec_items)
}

pub fn list_sync_targets(wb: &Connection) -> Result<Vec<DossierSyncTarget>> {
    let mut stmt = wb.prepare(
        "SELECT id, name, matter_code, target_role, source_root_path, target_root_path,
                filter_json, preserve_stage_subdirs, enabled, last_synced_at, created_at
         FROM dossier_sync_targets
         ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            let fjson: String = r.get(6)?;
            let parsed_filter: serde_json::Value =
                serde_json::from_str(&fjson).unwrap_or_else(|_| serde_json::json!({}));
            let target_root_path: String = r.get(5)?;
            let p = Path::new(&target_root_path);
            let target_online =
                p.exists() || p.parent().map(|par| par.exists()).unwrap_or(false);
            Ok(DossierSyncTarget {
                id: r.get(0)?,
                name: r.get(1)?,
                matter_code: r.get(2)?,
                target_role: r.get(3)?,
                source_root_path: r.get(4)?,
                target_root_path,
                filter_stage: parsed_filter
                    .get("stageFolder")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                filter_pin: parsed_filter
                    .get("pinLabel")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                preserve_stage_subdirs: r.get::<_, i64>(7)? != 0,
                enabled: r.get::<_, i64>(8)? != 0,
                target_online,
                last_synced_at: r.get(9)?,
                created_at: r.get(10)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn upsert_sync_target(
    wb: &Connection,
    input: UpsertSyncTargetInput,
) -> Result<DossierSyncTarget> {
    let clean_name = input.name.trim();
    let clean_target = input.target_root_path.trim();
    if clean_name.is_empty() || clean_target.is_empty() {
        return Err(anyhow!("同步目标名称和路径不能为空"));
    }
    let filter_json = serde_json::json!({
        "stageFolder": input.filter_stage.trim(),
        "pinLabel": input.filter_pin.trim(),
    })
    .to_string();
    let now = now_iso();

    let id = if let Some(eid) = input.id.filter(|&v| v > 0) {
        wb.execute(
            "UPDATE dossier_sync_targets SET
                name = ?1, matter_code = ?2, target_role = ?3, source_root_path = ?4,
                target_root_path = ?5, filter_json = ?6, preserve_stage_subdirs = ?7, enabled = ?8
             WHERE id = ?9",
            params![
                clean_name,
                input.matter_code.trim(),
                input.target_role.trim(),
                input.source_root_path.trim(),
                clean_target,
                filter_json,
                if input.preserve_stage_subdirs { 1 } else { 0 },
                if input.enabled { 1 } else { 0 },
                eid
            ],
        )?;
        eid
    } else {
        wb.execute(
            "INSERT INTO dossier_sync_targets (
                name, matter_code, target_role, source_root_path, target_root_path,
                filter_json, preserve_stage_subdirs, enabled, last_synced_at, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '', ?9)",
            params![
                clean_name,
                input.matter_code.trim(),
                input.target_role.trim(),
                input.source_root_path.trim(),
                clean_target,
                filter_json,
                if input.preserve_stage_subdirs { 1 } else { 0 },
                if input.enabled { 1 } else { 0 },
                now
            ],
        )?;
        wb.last_insert_rowid()
    };

    list_sync_targets(wb)?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| anyhow!("保存同步目标后读取失败"))
}

pub fn delete_sync_target(wb: &Connection, target_id: i64) -> Result<()> {
    wb.execute(
        "DELETE FROM dossier_sync_targets WHERE id = ?1",
        params![target_id],
    )?;
    Ok(())
}

fn select_entries_for_sync_target(
    wb: &Connection,
    target: &DossierSyncTarget,
) -> Result<Vec<dossier::DossierEntry>> {
    let mc = if target.matter_code.trim().is_empty() {
        None
    } else {
        Some(target.matter_code.trim())
    };
    let sf = if target.filter_stage.trim().is_empty() {
        None
    } else {
        Some(target.filter_stage.trim())
    };
    let all = dossier::list_dossier_entries(wb, mc, sf, None, None, None, None)?;
    let pin_filter = target.filter_pin.trim();

    Ok(all
        .into_iter()
        .filter(|e| {
            if !e.path_online || !Path::new(&e.full_path).exists() {
                return false;
            }
            if !pin_filter.is_empty() && e.pin_label != pin_filter {
                return false;
            }
            match target.target_role.as_str() {
                "firm_share" => e.audience_scope != "internal",
                "client_en_pack" => {
                    e.audience_scope != "internal"
                        && (e.lang_variant == "EN"
                            || e.lang_variant == "BI"
                            || e.audience_scope == "client")
                }
                _ => true,
            }
        })
        .collect())
}

pub fn preview_sync_target(wb: &Connection, target_id: i64) -> Result<SyncPreviewResult> {
    let target = list_sync_targets(wb)?
        .into_iter()
        .find(|t| t.id == target_id)
        .ok_or_else(|| anyhow!("未找到镜像同步目标 ID: {target_id}"))?;

    let target_root = Path::new(&target.target_root_path);
    let mut warnings = Vec::new();
    if !target.target_online {
        warnings.push(format!(
            "同步目标挂载路径当前离线或父目录不存在：{}",
            target.target_root_path
        ));
    }

    let entries = select_entries_for_sync_target(wb, &target)?;
    let mut items = Vec::new();
    let mut seen_target_rels: HashSet<String> = HashSet::new();

    // Pre-scan target files so rel_path collisions and SHA comparison are O(1)
    let mut target_files: HashMap<String, (PathBuf, String, i64)> = HashMap::new();
    if target_root.exists() {
        for de in WalkDir::new(target_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                e.depth() == 0 || !name.starts_with('.')
            })
            .take(10_000)
        {
            let Ok(de) = de else { continue };
            if !de.file_type().is_file() {
                continue;
            }
            let p = de.path().to_path_buf();
            let sz = fs::metadata(&p).map(|m| m.len() as i64).unwrap_or(0);
            let sha = compute_sha256_bounded(&p, sz);
            if let Ok(rel) = p.strip_prefix(target_root) {
                let rel_str = normalize_rel_dir(&rel.to_string_lossy());
                target_files.insert(rel_str, (p, sha, sz));
            }
        }
    }

    let mut missing_count = 0usize;
    let mut outdated_count = 0usize;
    let mut synced_count = 0usize;

    for e in entries {
        let safe_stage = sanitize_path_segment(if e.stage_folder.is_empty() {
            CANONICAL_STAGE_FOLDERS[2]
        } else {
            &e.stage_folder
        });
        let rel = if target.preserve_stage_subdirs {
            format!("{}/{}", safe_stage, e.original_name)
        } else {
            e.original_name.clone()
        };
        let norm_rel = normalize_rel_dir(&rel);
        seen_target_rels.insert(norm_rel.clone());
        let target_full = target_root.join(&norm_rel).to_string_lossy().to_string();

        let status = if let Some((_, tgt_sha, tgt_sz)) = target_files.get(&norm_rel) {
            let local_sha = if e.sha256.is_empty() {
                compute_sha256_bounded(Path::new(&e.full_path), e.size_bytes)
            } else {
                e.sha256.clone()
            };
            if (!local_sha.is_empty() && !tgt_sha.is_empty() && &local_sha == tgt_sha)
                || (*tgt_sz == e.size_bytes && local_sha.is_empty())
            {
                synced_count += 1;
                "synced"
            } else {
                outdated_count += 1;
                "outdated_in_target"
            }
        } else {
            missing_count += 1;
            "missing_in_target"
        };

        items.push(SyncDiffItem {
            status: status.into(),
            entry_id: Some(e.id),
            rel_path: norm_rel,
            local_path: e.full_path,
            target_path: target_full,
            size_bytes: e.size_bytes,
            matter_code: e.matter_code,
            stage_folder: e.stage_folder,
            lang_variant: e.lang_variant,
            audience_scope: e.audience_scope,
        });
    }

    let mut extra_count = 0usize;
    for (rel, (p, _, sz)) in target_files {
        if !seen_target_rels.contains(&rel) {
            extra_count += 1;
            let guessed_stage = rel
                .split('/')
                .next()
                .map(clamp_canonical_stage)
                .unwrap_or_else(|| "03 证据材料".into());
            items.push(SyncDiffItem {
                status: "extra_in_target".into(),
                entry_id: None,
                rel_path: rel,
                local_path: String::new(),
                target_path: p.to_string_lossy().to_string(),
                size_bytes: sz,
                matter_code: target.matter_code.clone(),
                stage_folder: guessed_stage,
                lang_variant: String::new(),
                audience_scope: "official".into(),
            });
        }
    }

    Ok(SyncPreviewResult {
        target,
        missing_count,
        outdated_count,
        extra_count,
        synced_count,
        warnings,
        items,
    })
}

pub fn execute_sync_target(
    wb: &Connection,
    pepin: Option<&Connection>,
    config: &AppConfig,
    target_id: i64,
    push_missing: bool,
    push_outdated: bool,
    pull_extra: bool,
) -> Result<SyncExecuteResult> {
    let preview = preview_sync_target(wb, target_id)?;
    let target = &preview.target;
    if !target.target_online {
        return Err(anyhow!(
            "同步目标路径当前离线或不可写入：{}",
            target.target_root_path
        ));
    }

    let batch_id = new_batch_id("sync");
    let now = now_iso();
    let target_root = Path::new(&target.target_root_path);
    fs::create_dir_all(target_root)?;
    let backup_dir_pb = target_root.join(".casy_backup").join(&batch_id);
    let backup_dir_str = backup_dir_pb.to_string_lossy().to_string();

    let mut pushed_count = 0usize;
    let mut updated_count = 0usize;
    let mut pulled_count = 0usize;
    let mut errors = Vec::new();

    for it in preview.items {
        match it.status.as_str() {
            "missing_in_target" if push_missing => {
                let src = Path::new(&it.local_path);
                let dst = Path::new(&it.target_path);
                let sha = compute_sha256_bounded(src, it.size_bytes);
                match transfer_file_safe(src, dst, false, &sha) {
                    Ok(actual) => {
                        pushed_count += 1;
                        let _ = wb.execute(
                            "INSERT INTO organizer_operations (
                                batch_id, op_kind, rule_name, source_path, target_path, backup_path,
                                entry_id, prev_name, sha256, matter_code, undone, created_at
                             ) VALUES (?1, 'sync_push_new', ?2, ?3, ?4, '', ?5, '', ?6, ?7, 0, ?8)",
                            params![
                                batch_id,
                                target.name,
                                it.local_path,
                                actual.to_string_lossy().to_string(),
                                it.entry_id,
                                sha,
                                target.matter_code,
                                now
                            ],
                        );
                    }
                    Err(e) => errors.push(format!("推送 {} 失败: {e}", it.rel_path)),
                }
            }
            "outdated_in_target" if push_outdated => {
                let src = Path::new(&it.local_path);
                let dst = Path::new(&it.target_path);
                let bak_path = backup_dir_pb.join(&it.rel_path);
                if let Some(bp) = bak_path.parent() {
                    let _ = fs::create_dir_all(bp);
                }
                if let Err(e) = fs::copy(dst, &bak_path) {
                    errors.push(format!("备份旧版失败 {}: {e}", it.rel_path));
                    continue;
                }
                if let Err(e) = fs::remove_file(dst) {
                    errors.push(format!("替换旧版失败 {}: {e}", it.rel_path));
                    continue;
                }
                if let Err(e) = fs::copy(src, dst) {
                    let _ = fs::copy(&bak_path, dst);
                    errors.push(format!("写入新版失败 {}: {e}", it.rel_path));
                    continue;
                }
                let sha = compute_sha256_bounded(dst, it.size_bytes);
                updated_count += 1;
                let _ = wb.execute(
                    "INSERT INTO organizer_operations (
                        batch_id, op_kind, rule_name, source_path, target_path, backup_path,
                        entry_id, prev_name, sha256, matter_code, undone, created_at
                     ) VALUES (?1, 'sync_push_update', ?2, ?3, ?4, ?5, ?6, '', ?7, ?8, 0, ?9)",
                    params![
                        batch_id,
                        target.name,
                        it.local_path,
                        it.target_path,
                        bak_path.to_string_lossy().to_string(),
                        it.entry_id,
                        sha,
                        target.matter_code,
                        now
                    ],
                );
            }
            "extra_in_target" if pull_extra => {
                let src = Path::new(&it.target_path);
                let pull_base = if !target.source_root_path.trim().is_empty()
                    && Path::new(target.source_root_path.trim()).exists()
                {
                    PathBuf::from(target.source_root_path.trim())
                } else {
                    let rules = load_pocket_rules(config);
                    PathBuf::from(rules.archive_root)
                        .join(if target.matter_code.trim().is_empty() {
                            "00_待归案收件箱"
                        } else {
                            target.matter_code.trim()
                        })
                };
                let dst = pull_base.join(&it.rel_path);
                let sha = compute_sha256_bounded(src, it.size_bytes);
                match transfer_file_safe(src, &dst, false, &sha) {
                    Ok(actual) => {
                        let actual_str = actual.to_string_lossy().to_string();
                        let _ = register_external_files(
                            wb,
                            pepin,
                            &[actual_str.clone()],
                            &target.matter_code,
                            Some(&it.stage_folder),
                        );
                        pulled_count += 1;
                        let _ = wb.execute(
                            "INSERT INTO organizer_operations (
                                batch_id, op_kind, rule_name, source_path, target_path, backup_path,
                                entry_id, prev_name, sha256, matter_code, undone, created_at
                             ) VALUES (?1, 'sync_pull_extra', ?2, ?3, ?4, '', NULL, '', ?5, ?6, 0, ?7)",
                            params![
                                batch_id,
                                target.name,
                                it.target_path,
                                actual_str,
                                sha,
                                target.matter_code,
                                now
                            ],
                        );
                    }
                    Err(e) => errors.push(format!("拉回 {} 失败: {e}", it.rel_path)),
                }
            }
            _ => {}
        }
    }

    let _ = wb.execute(
        "UPDATE dossier_sync_targets SET last_synced_at = ?1 WHERE id = ?2",
        params![now, target_id],
    );

    Ok(SyncExecuteResult {
        batch_id,
        pushed_count,
        updated_count,
        pulled_count,
        backup_dir: if updated_count > 0 { backup_dir_str } else { String::new() },
        errors,
    })
}

pub fn create_dossier_followup_task(
    pepin: &Connection,
    wb: &Connection,
    entry_id: i64,
    task_kind: &str, // "translation_en" | "firm_share_sync" | "todo"
    due_date: Option<&str>,
) -> Result<FollowupTaskResult> {
    let entry = dossier::get_entry_by_id(wb, entry_id)?;
    let today = today_date();
    let due = due_date
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| (today + chrono::Duration::days(3)).format("%Y-%m-%d").to_string());

    let prefix = match task_kind {
        "translation_en" => "【双语交付】制作并核对英文客户版：",
        "firm_share_sync" => "【共享盘同步】归入律所共享案卷夹：",
        _ => "【卷宗跟进】",
    };
    let title = format!("{prefix}{}", entry.original_name);

    if !entry.matter_code.trim().is_empty() && task_kind != "todo" {
        let node = db::create_node(
            pepin,
            today,
            CreateNodeInput {
                matter_code: entry.matter_code.clone(),
                title: title.clone(),
                node_kind: Some("内部任务".into()),
                date_certainty: Some("内部目标".into()),
                due_date: Some(due),
                source_ref: Some(format!("案卷关联 #{}", entry.id)),
                next_action: Some(format!("源文件：{}", entry.full_path)),
                client_visible: Some(false),
                review_status: Some("✅ 已核对".into()),
                ..Default::default()
            },
        )?;
        if task_kind == "translation_en" {
            let _ = wb.execute(
                "UPDATE dossier_entries SET translation_status = 'in_progress', updated_at = ?1 WHERE id = ?2",
                params![now_iso(), entry.id],
            );
        }
        Ok(FollowupTaskResult {
            kind: "node".into(),
            title,
            node_code: Some(node.node_code),
            todo_id: None,
        })
    } else {
        let todo = create_quick_todo(wb, &title, &entry.matter_code, &due)?;
        Ok(FollowupTaskResult {
            kind: "quick_todo".into(),
            title,
            node_code: None,
            todo_id: Some(todo.id),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use crate::workbench_db::open_workbench_conn;
    use tempfile::TempDir;

    fn test_cfg(tmp: &TempDir) -> AppConfig {
        let mut cfg = AppConfig::load();
        cfg.sandbox_mode = true;
        cfg.casy_data_dir = tmp.path().join("casy_data");
        cfg.pepin_root = cfg.casy_data_dir.join("pepin");
        cfg.db_path = cfg.casy_data_dir.join("data").join("pepin.db");
        cfg.workbench_db_path = cfg.casy_data_dir.join("casy_workbench.db");
        cfg.reports_dir = cfg.casy_data_dir.join("reports");
        cfg.sessions_dir = cfg.casy_data_dir.join("sessions");
        cfg
    }

    #[test]
    fn test_arrayo_tidy_plan_execute_and_undo_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let cfg = test_cfg(&tmp);
        let (_ptmp, pepin) = setup_test_db();
        pepin
            .execute(
                "INSERT INTO matters (matter_code, client_group, case_type, title, docket_no, created_at, updated_at)
                 VALUES ('XL-103', '星澜光电', '专利行政诉讼', '星澜光电专利行政诉讼案', '（2026）京73行初901号', '2026-12-01', '2026-12-01')",
                [],
            )
            .unwrap();
        let wb = open_workbench_conn(&cfg.workbench_db_path).unwrap();

        let messy_dir = tmp.path().join("messy_downloads");
        fs::create_dir_all(&messy_dir).unwrap();
        let f1 = messy_dir.join("IMG_4821_XL-103.png");
        let f2 = messy_dir.join("XL-103_Invalidation_Report_EN_final_FINAL(1).txt");
        let f3 = messy_dir.join("dup_notice.txt");
        fs::write(&f1, b"png-bytes").unwrap();
        fs::write(&f2, b"XL-103 Report\n2026-11-28").unwrap();
        fs::write(&f3, b"XL-103 Report\n2026-11-28").unwrap();

        let plan = scan_folder_tidy_plan(
            &wb,
            Some(&pepin),
            &cfg,
            &messy_dir.to_string_lossy(),
            Some("date_first"),
            Some("in_place_stage"),
        )
        .unwrap();
        assert_eq!(plan.total_files, 3);
        assert!(plan.tidy_score < 85);
        assert_eq!(plan.duplicate_sha_count, 1);
        assert_eq!(plan.loose_root_count, 3);
        let en_item = plan
            .items
            .iter()
            .find(|i| i.original_name.contains("Invalidation_Report_EN"))
            .unwrap();
        assert_eq!(en_item.lang_variant, "EN");
        assert!(
            en_item.proposed_name.starts_with("2026-11-28_XL-103_EN_"),
            "got proposed_name={}, matter={}, date={}",
            en_item.proposed_name,
            en_item.matter_code,
            en_item.doc_date
        );

        let exec_items: Vec<OrganizerExecuteItem> = plan
            .items
            .iter()
            .filter(|i| i.selected)
            .map(|i| OrganizerExecuteItem {
                entry_id: i.entry_id,
                original_path: i.original_path.clone(),
                proposed_dir: i.proposed_dir.clone(),
                proposed_name: i.proposed_name.clone(),
                action_mode: i.action_mode.clone(),
                matter_code: i.matter_code.clone(),
                stage_folder: i.stage_folder.clone(),
                lang_variant: i.lang_variant.clone(),
                audience_scope: i.audience_scope.clone(),
                pin_label: i.pin_label.clone(),
                doc_date: i.doc_date.clone(),
                matched_rule_name: i.matched_rule_name.clone(),
            })
            .collect();
        let summary = execute_organizer_plan(&wb, Some(&pepin), &exec_items).unwrap();
        assert_eq!(summary.moved_count, 3);
        assert!(!f1.exists());
        assert!(!f2.exists());

        let undo = undo_organizer_batch(&wb, &summary.batch_id).unwrap();
        assert_eq!(undo.restored_count, 3);
        assert!(f1.exists());
        assert!(f2.exists());
        assert!(f3.exists());
    }

    #[test]
    fn test_forel_rules_dry_run_vs_execute_and_offline_dest() {
        let tmp = TempDir::new().unwrap();
        let cfg = test_cfg(&tmp);
        let (_ptmp, pepin) = setup_test_db();
        let wb = open_workbench_conn(&cfg.workbench_db_path).unwrap();

        let watch_dir = tmp.path().join("inbox_watch");
        fs::create_dir_all(&watch_dir).unwrap();
        let notice = watch_dir.join("关于XL-101的开庭传票.pdf");
        let en_doc = watch_dir.join("XL-101_Client_Update_EN.txt");
        fs::write(&notice, b"%PDF-1.4\nNotice").unwrap();
        fs::write(&en_doc, b"Client English Summary").unwrap();

        let _offline_rule = upsert_organizer_rule(
            &wb,
            UpsertOrganizerRuleInput {
                id: None,
                name: "离线归档警告测试规则".into(),
                watched_folder: watch_dir.to_string_lossy().to_string(),
                enabled: true,
                match_mode: "all".into(),
                conditions: vec![OrganizerCondition {
                    field: "content_contains".into(),
                    value: "NeverMatch999".into(),
                }],
                actions: OrganizerActions {
                    action_mode: "move".into(),
                    dest_root: "/Volumes/NonExistentOfflineNas_Test".into(),
                    ..Default::default()
                },
                priority: 99,
            },
        )
        .unwrap();

        // Dry run validates without moving any files and flags unreachable offline destination
        let dry = dry_run_rules(&wb, Some(&pepin), &cfg, &watch_dir.to_string_lossy()).unwrap();
        assert_eq!(dry.items.len(), 2);
        assert!(!dry.warnings.is_empty());
        assert!(notice.exists());

        let ran = run_organizer_rules(&wb, Some(&pepin), &cfg, &watch_dir.to_string_lossy()).unwrap();
        assert_eq!(ran.applied_count, 2);
        assert!(!notice.exists());
        assert!(en_doc.exists()); // tag_only kept file in place
    }

    #[test]
    fn test_bilingual_pair_and_firm_share_client_en_mirror_sync() {
        let tmp = TempDir::new().unwrap();
        let cfg = test_cfg(&tmp);
        let (_ptmp, pepin) = setup_test_db();
        pepin
            .execute(
                "INSERT INTO matters (matter_code, client_group, case_type, title, created_at, updated_at)
                 VALUES ('XL-103', '星澜光电', '专利行政诉讼', '星澜行政诉讼案', '2026-12-01', '2026-12-01')",
                [],
            )
            .unwrap();
        let wb = open_workbench_conn(&cfg.workbench_db_path).unwrap();

        let master_dir = tmp.path().join("master");
        let share_dir = tmp.path().join("firm_share");
        let client_en_dir = tmp.path().join("client_en");
        fs::create_dir_all(&master_dir).unwrap();
        fs::create_dir_all(&share_dir).unwrap();
        fs::create_dir_all(&client_en_dir).unwrap();

        let zh_file = master_dir.join("XL-103_起诉状定稿.pdf");
        let en_file = master_dir.join("XL-103_Complaint_Summary_EN.pdf");
        let internal_file = master_dir.join("XL-103_内部策略底稿_draft.txt");
        fs::write(&zh_file, b"zh-v2-updated").unwrap();
        fs::write(&en_file, b"en-v1-summary").unwrap();
        fs::write(&internal_file, b"internal-only").unwrap();

        // Older copy already sitting in firm_share + extra colleague doc in firm_share
        fs::create_dir_all(share_dir.join("01 官方文书")).unwrap();
        fs::write(share_dir.join("01 官方文书").join("XL-103_起诉状定稿.pdf"), b"zh-v1-old").unwrap();
        fs::write(share_dir.join("01 官方文书").join("XL-103_同事补充证据.txt"), b"colleague-doc").unwrap();

        let p_strs = vec![
            zh_file.to_string_lossy().to_string(),
            en_file.to_string_lossy().to_string(),
            internal_file.to_string_lossy().to_string(),
        ];
        register_external_files(&wb, Some(&pepin), &p_strs, "XL-103", Some("01 官方文书")).unwrap();

        let list = dossier::list_dossier_entries(&wb, Some("XL-103"), None, None, None, None, None).unwrap();
        let zh_e = list.iter().find(|e| e.original_name.contains("起诉状")).unwrap();
        let en_e = list.iter().find(|e| e.original_name.contains("Complaint_Summary_EN")).unwrap();
        assert_eq!(
            list.iter().find(|e| e.original_name.contains("内部策略底稿")).unwrap().audience_scope,
            "internal"
        );

        let pair_key = dossier::link_bilingual_pair(&wb, zh_e.id, en_e.id).unwrap();
        assert!(pair_key.starts_with("pair-"));
        let zh_after = dossier::get_entry_by_id(&wb, zh_e.id).unwrap();
        assert_eq!(zh_after.counterpart_entry_id, Some(en_e.id));

        // Followup task bridges cleanly to pepin.db nodes
        let task = create_dossier_followup_task(&pepin, &wb, zh_e.id, "translation_en", None).unwrap();
        assert!(task.node_code.is_some());
        let zh_inprog = dossier::get_entry_by_id(&wb, zh_e.id).unwrap();
        assert_eq!(zh_inprog.translation_status, "in_progress");

        // Mirror Sync 1: firm_share (excludes internal draft, detects outdated zh + colleague extra)
        let t_share = upsert_sync_target(
            &wb,
            UpsertSyncTargetInput {
                id: None,
                name: "XL-103 律所共享盘".into(),
                matter_code: "XL-103".into(),
                target_role: "firm_share".into(),
                source_root_path: master_dir.to_string_lossy().to_string(),
                target_root_path: share_dir.to_string_lossy().to_string(),
                filter_stage: String::new(),
                filter_pin: String::new(),
                preserve_stage_subdirs: true,
                enabled: true,
            },
        )
        .unwrap();
        let prev_share = preview_sync_target(&wb, t_share.id).unwrap();
        assert_eq!(prev_share.outdated_count, 1);
        assert_eq!(prev_share.missing_count, 1); // EN summary missing in share
        assert_eq!(prev_share.extra_count, 1);   // colleague doc

        let res_share = execute_sync_target(&wb, Some(&pepin), &cfg, t_share.id, true, true, true).unwrap();
        assert_eq!(res_share.pushed_count, 1);
        assert_eq!(res_share.updated_count, 1);
        assert_eq!(res_share.pulled_count, 1);
        assert!(!res_share.backup_dir.is_empty());
        assert!(!share_dir.join("01 官方文书").join("XL-103_内部策略底稿_draft.txt").exists());
        assert!(master_dir.join("01 官方文书").join("XL-103_同事补充证据.txt").exists());

        // Undo sync restores old zh-v1-old from .casy_backup and cleans pulled copy
        let undo_res = undo_organizer_batch(&wb, &res_share.batch_id).unwrap();
        assert!(undo_res.restored_count >= 3);
        assert_eq!(
            fs::read(share_dir.join("01 官方文书").join("XL-103_起诉状定稿.pdf")).unwrap(),
            b"zh-v1-old"
        );

        // Mirror Sync 2: client_en_pack (only EN/BI/client files!)
        let t_en = upsert_sync_target(
            &wb,
            UpsertSyncTargetInput {
                id: None,
                name: "XL-103 客户英文交付目录".into(),
                matter_code: "XL-103".into(),
                target_role: "client_en_pack".into(),
                source_root_path: master_dir.to_string_lossy().to_string(),
                target_root_path: client_en_dir.to_string_lossy().to_string(),
                filter_stage: String::new(),
                filter_pin: String::new(),
                preserve_stage_subdirs: false,
                enabled: true,
            },
        )
        .unwrap();
        let prev_en = preview_sync_target(&wb, t_en.id).unwrap();
        assert_eq!(prev_en.missing_count, 1);
        let res_en = execute_sync_target(&wb, Some(&pepin), &cfg, t_en.id, true, false, false).unwrap();
        assert_eq!(res_en.pushed_count, 1);
        assert!(client_en_dir.join("XL-103_Complaint_Summary_EN.pdf").exists());
        assert!(!client_en_dir.join("XL-103_起诉状定稿.pdf").exists());
    }
}
