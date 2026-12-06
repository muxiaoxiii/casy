pub mod browser_fallback;
pub mod desktop_storage;
pub mod hubei_client;
pub mod models;
pub mod parser;
pub mod queue;
pub mod renamer;
pub mod store;
pub mod validator;
pub mod zxfw_client;

use crate::bridges;
use crate::commands::AppState;
use crate::db;
use crate::dossier;
use crate::models::CreateEventInput;
use crate::workbench_db;
use browser_fallback::{FallbackManager, FallbackSessionSnapshot};
use desktop_storage::AndroidStorageHandle;
use models::{
    AndroidStorageMode, AppSettings, DownloadedDoc, LawyerProfile, LegacyDocumentEntry,
    LegacyExportInput, LegacyExportResult, ParseBatchSummary, QueueItem, QueueSnapshot,
    ReceiptStatus, RenameTemplate, SubdirMode,
};
use queue::{QueueManager, TauriProgressSink};
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};
use url::Url;

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn init_dadaduck_managers_with_output(
    config: &crate::config::AppConfig,
    base_output_dir: PathBuf,
) -> (QueueManager, FallbackManager) {
    let config_dir = config.casy_data_dir.join("dadaduck");
    let _ = std::fs::create_dir_all(&config_dir);

    let mut default_output = base_output_dir
        .join("DadaDuck送达文书")
        .to_string_lossy()
        .to_string();

    // Non-sensitive archival preference import from standalone DadaDuck on first launch (never in sandbox mode)
    let settings_file = store::settings_path(&config_dir);
    let mut initial_settings: Option<AppSettings> = None;
    if !config.sandbox_mode && !settings_file.exists() {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
        let standalone_cfg = dirs::config_dir()
            .unwrap_or_else(|| home.join("Library").join("Application Support"))
            .join("com.muxiaoxiii.dadaduck")
            .join("settings.json");
        if let Ok(raw) = std::fs::read_to_string(&standalone_cfg) {
            if let Ok(mut prev) = serde_json::from_str::<AppSettings>(&raw) {
                if !prev.output_dir.trim().is_empty() {
                    default_output = prev.output_dir.clone();
                }
                prev.profiles.clear();
                prev.receipt_preference = models::ReceiptPreference::Ask;
                initial_settings = Some(prev);
            }
        }
    }

    let settings = match initial_settings {
        Some(prev) => {
            let _ = store::save_settings(&config_dir, &prev);
            prev
        }
        None => store::load_settings(&config_dir, default_output),
    };

    let _ = store::migrate_sensitive_storage(&config_dir, &settings);
    let fallback_mgr = FallbackManager::new(&config_dir);
    let queue_mgr =
        QueueManager::with_storage(settings, config_dir, AndroidStorageHandle::default());
    (queue_mgr, fallback_mgr)
}

pub fn init_dadaduck_managers(
    app: &AppHandle,
    config: &crate::config::AppConfig,
) -> (QueueManager, FallbackManager) {
    let base_output_dir = if config.sandbox_mode {
        config.casy_data_dir.clone()
    } else {
        app.path()
            .download_dir()
            .or_else(|_| app.path().document_dir())
            .unwrap_or_else(|_| std::env::temp_dir())
    };
    init_dadaduck_managers_with_output(config, base_output_dir)
}

pub fn init_dadaduck_managers_headless(
    config: &crate::config::AppConfig,
) -> (QueueManager, FallbackManager) {
    let base_output_dir = if config.sandbox_mode {
        config.casy_data_dir.clone()
    } else {
        dirs::download_dir()
            .or_else(dirs::document_dir)
            .unwrap_or_else(std::env::temp_dir)
    };
    init_dadaduck_managers_with_output(config, base_output_dir)
}

pub fn spawn_initial_refresh(app: AppHandle, manager: QueueManager) {
    tauri::async_runtime::spawn(async move {
        let sink = TauriProgressSink::new(app);
        manager.refresh_document_statuses(sink).await;
    });
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTaskDocsResult {
    pub imported: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DadaDuckIngestResult {
    pub matter_code: String,
    pub created_new_matter: bool,
    pub registered_count: usize,
    pub event_logged: bool,
    pub inferred_service_mode: String,
    pub primary_file_path: Option<String>,
    pub all_file_paths: Vec<String>,
    pub case_number: Option<String>,
    pub court_name: Option<String>,
}

#[tauri::command]
pub fn dadaduck_get_settings(state: State<'_, QueueManager>) -> AppSettings {
    state.get_settings()
}

#[tauri::command]
pub fn dadaduck_update_settings(
    settings: AppSettings,
    state: State<'_, QueueManager>,
) -> Result<AppSettings, String> {
    state.update_settings(settings)
}

#[tauri::command]
pub fn dadaduck_save_lawyer_profile(
    name: String,
    mobile_last4: String,
    id_last4: Option<String>,
    state: State<'_, QueueManager>,
) -> Result<AppSettings, String> {
    let mut current = state.get_settings();
    store::upsert_profile(&mut current, name, mobile_last4, id_last4)?;
    state.update_settings(current)
}

#[tauri::command]
pub fn dadaduck_batch_save_lawyer_profiles(
    raw_text: String,
    state: State<'_, QueueManager>,
) -> Result<(AppSettings, usize), String> {
    let mut current = state.get_settings();
    let count = store::batch_upsert_profiles(&mut current, &raw_text)?;
    let saved = state.update_settings(current)?;
    Ok((saved, count))
}

#[tauri::command]
pub fn dadaduck_delete_lawyer_profile(
    profile_id: String,
    state: State<'_, QueueManager>,
) -> Result<AppSettings, String> {
    let mut current = state.get_settings();
    current.profiles.retain(|p: &LawyerProfile| p.id != profile_id);
    state.update_settings(current)
}

#[tauri::command]
pub fn dadaduck_get_queue_snapshot(state: State<'_, QueueManager>) -> QueueSnapshot {
    state.snapshot()
}

#[tauri::command]
pub fn dadaduck_parse_and_enqueue(
    raw_input: String,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> ParseBatchSummary {
    let sink = TauriProgressSink::new(app);
    state.add_batch(&raw_input, &sink)
}

#[tauri::command]
pub fn dadaduck_start_queue(app: AppHandle, state: State<'_, QueueManager>) -> bool {
    let sink = TauriProgressSink::new(app);
    state.start_queue(sink)
}

#[tauri::command]
pub fn dadaduck_respond_to_receipt(
    prompt_id: String,
    submit: bool,
    remember: bool,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<AppSettings, String> {
    state.respond_to_receipt(&prompt_id, submit, remember, &TauriProgressSink::new(app))
}

#[tauri::command]
pub fn dadaduck_pause_queue(app: AppHandle, state: State<'_, QueueManager>) {
    let sink = TauriProgressSink::new(app);
    state.pause_queue(&sink);
}

#[tauri::command]
pub fn dadaduck_resume_queue(app: AppHandle, state: State<'_, QueueManager>) {
    let sink = TauriProgressSink::new(app);
    state.resume_queue(&sink);
}

#[tauri::command]
pub fn dadaduck_cancel_queue(app: AppHandle, state: State<'_, QueueManager>) {
    let sink = TauriProgressSink::new(app);
    state.cancel_queue(&sink);
}

#[tauri::command]
pub fn dadaduck_retry_failed(app: AppHandle, state: State<'_, QueueManager>) -> bool {
    let sink = TauriProgressSink::new(app);
    state.retry_failed(sink)
}

#[tauri::command]
pub fn dadaduck_remove_queue_item(task_id: String, app: AppHandle, state: State<'_, QueueManager>) {
    let sink = TauriProgressSink::new(app);
    state.remove_item(&task_id, &sink);
}

#[tauri::command]
pub fn dadaduck_clear_finished(app: AppHandle, state: State<'_, QueueManager>) {
    let sink = TauriProgressSink::new(app);
    state.clear_finished(&sink);
}

#[tauri::command]
pub fn dadaduck_clear_local_data(
    app: AppHandle,
    state: State<'_, QueueManager>,
    fallback: State<'_, FallbackManager>,
) -> Result<AppSettings, String> {
    if fallback.snapshot().is_some() {
        return Err("请先结束当前内置取件，再清除本机记录。".into());
    }
    state.clear_local_data(&TauriProgressSink::new(app))
}

#[tauri::command]
pub async fn dadaduck_submit_identity(
    task_id: String,
    method: String,
    tail: String,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<(), String> {
    let sink = TauriProgressSink::new(app);
    state.verify_and_download(task_id, method, tail, sink).await
}

#[tauri::command]
pub async fn dadaduck_archive_demo_document(
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<DownloadedDoc, String> {
    state
        .archive_demo_document(&TauriProgressSink::new(app))
        .await
}

#[tauri::command]
pub async fn dadaduck_open_output_dir(state: State<'_, QueueManager>) -> Result<(), String> {
    let dir = state.get_settings().output_dir;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    bridges::open_path_in_macos(&dir, false)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn dadaduck_open_download(
    task_id: String,
    index: usize,
    reveal: bool,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<(), String> {
    let snap = state.snapshot();
    let doc = snap
        .items
        .iter()
        .find(|item| item.id == task_id)
        .and_then(|item| item.documents.get(index))
        .ok_or("未找到该文书")?
        .clone();

    if doc.saved_path.is_empty() {
        return Err("文书尚未保存到目录，请点击「重试保存」".to_string());
    }
    if !Path::new(&doc.saved_path).exists() {
        let sink = TauriProgressSink::new(app);
        state.refresh_document_statuses(sink).await;
        return Err("MISSING:文件已被移动或删除".to_string());
    }
    bridges::open_path_in_macos(&doc.saved_path, reveal)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn dadaduck_open_external_url(url: String) -> Result<(), String> {
    let parsed = Url::parse(url.trim()).map_err(|_| "无效的 URL 地址".to_string())?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err("仅允许打开 http(s) 取件链接".to_string());
    }
    #[cfg(target_os = "macos")]
    tokio::process::Command::new("open")
        .arg(parsed.as_str())
        .spawn()
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "windows")]
    tokio::process::Command::new("cmd")
        .args(["/C", "start", "", parsed.as_str()])
        .spawn()
        .map_err(|e| e.to_string())?;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    tokio::process::Command::new("xdg-open")
        .arg(parsed.as_str())
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn dadaduck_retry_save_document(
    task_id: String,
    index: usize,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<(), String> {
    let sink = TauriProgressSink::new(app);
    state.retry_save_document(task_id, index, sink).await
}

#[tauri::command]
pub async fn dadaduck_refresh_document_statuses(
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<(), String> {
    let sink = TauriProgressSink::new(app);
    state.refresh_document_statuses(sink).await;
    Ok(())
}

#[tauri::command]
pub async fn dadaduck_remove_downloaded_file(
    task_id: String,
    index: usize,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<(), String> {
    let sink = TauriProgressSink::new(app);
    state.remove_downloaded_file(task_id, index, sink).await
}

#[tauri::command]
pub fn dadaduck_update_item_case_number(
    task_id: String,
    case_number: Option<String>,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<(), String> {
    let sink = TauriProgressSink::new(app);
    state.update_item_case_number(&task_id, case_number, &sink)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn dadaduck_preview_archive_path(
    subdir_mode: SubdirMode,
    rename_template: RenameTemplate,
    custom_template: String,
    prefix_index: bool,
    output_dir: Option<String>,
    android_storage_mode: Option<AndroidStorageMode>,
    android_tree_label: Option<String>,
    state: State<'_, QueueManager>,
) -> String {
    let settings = state.get_settings();
    let _ = (android_storage_mode, android_tree_label);
    let effective_output_dir = output_dir
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(settings.output_dir);
    renamer::preview_sample_archive_path(
        effective_output_dir.as_str(),
        &subdir_mode,
        &rename_template,
        &custom_template,
        prefix_index,
    )
}

fn collect_legacy_roots(app: &AppHandle, settings: &AppSettings) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut roots = Vec::new();
    let mut exclude_dirs = Vec::new();
    if let Ok(app_data) = app.path().app_data_dir() {
        roots.push(app_data.join("DadaDuck送达文书"));
        roots.push(app_data);
    }
    if let Ok(doc_dir) = app.path().document_dir() {
        roots.push(doc_dir.join("DadaDuck送达文书"));
    }
    if let Ok(dl_dir) = app.path().download_dir() {
        let p = dl_dir.join("DadaDuck送达文书");
        if p.to_string_lossy() != settings.output_dir {
            roots.push(p);
        }
    }
    if !settings.output_dir.trim().is_empty() {
        exclude_dirs.push(PathBuf::from(&settings.output_dir));
    }
    (roots, exclude_dirs)
}

fn validate_legacy_path(
    raw_path: &str,
    app: &AppHandle,
    state: &QueueManager,
) -> Result<PathBuf, String> {
    let candidate = std::fs::canonicalize(raw_path).map_err(|_| "文件不存在或无法访问".to_string())?;
    if !candidate.is_file() {
        return Err("目标不是有效文件".to_string());
    }
    let config_canon =
        std::fs::canonicalize(state.config_dir()).unwrap_or_else(|_| state.config_dir().to_path_buf());
    let staging_dir = store::staging_dir_path(state.config_dir());
    let staging_canon = std::fs::canonicalize(&staging_dir).unwrap_or(staging_dir);
    if candidate.starts_with(&staging_canon) {
        return Err("不允许访问临时暂存目录文件".to_string());
    }
    if candidate.parent() == Some(config_canon.as_path()) {
        if let Some(name) = candidate.file_name().and_then(|n| n.to_str()) {
            if matches!(
                name,
                "settings.json" | "queue_history.json" | "exported_legacy.json"
            ) {
                return Err("不允许访问应用配置文件".to_string());
            }
        }
    }
    let settings = state.get_settings();
    let (roots, exclude_dirs) = collect_legacy_roots(app, &settings);
    let in_allowed_root = roots
        .iter()
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .any(|rc| candidate.starts_with(&rc));
    let in_excluded = exclude_dirs
        .iter()
        .filter_map(|d| std::fs::canonicalize(d).ok())
        .any(|ec| candidate.starts_with(&ec));

    if !in_allowed_root || in_excluded {
        return Err("仅允许访问旧归档扫描范围内的文书文件".to_string());
    }
    Ok(candidate)
}

#[tauri::command]
pub fn dadaduck_scan_legacy_documents(
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Vec<LegacyDocumentEntry> {
    let settings = state.get_settings();
    let (roots, exclude_dirs) = collect_legacy_roots(&app, &settings);
    let snap = state.snapshot();
    store::scan_legacy_documents(state.config_dir(), &roots, &exclude_dirs, &snap.items)
}

#[tauri::command]
pub async fn dadaduck_open_legacy_document(
    path: String,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<(), String> {
    let valid_path = validate_legacy_path(&path, &app, &state)?;
    let valid_str = valid_path.to_string_lossy().to_string();
    bridges::open_path_in_macos(&valid_str, false)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn dadaduck_export_legacy_documents(
    items: Vec<LegacyExportInput>,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<LegacyExportResult, String> {
    let mut allowed_inputs = Vec::new();
    let mut rejected_skipped = 0usize;
    let mut rejected_errors = Vec::new();

    for mut item in items {
        match validate_legacy_path(&item.path, &app, &state) {
            Ok(valid_path) => {
                item.path = valid_path.to_string_lossy().to_string();
                allowed_inputs.push(item);
            }
            Err(err) => {
                rejected_skipped += 1;
                rejected_errors.push(format!("跳过无效路径（{}）：{}", item.path, err));
            }
        }
    }

    let mut result = state.export_legacy_documents(allowed_inputs).await;
    result.skipped += rejected_skipped;
    result.errors.extend(rejected_errors);
    Ok(result)
}

#[tauri::command]
pub fn dadaduck_supports_embedded_fallback() -> bool {
    browser_fallback::supports_embedded_fallback()
}

#[tauri::command]
pub fn dadaduck_get_fallback_session(
    state: State<'_, FallbackManager>,
) -> Option<FallbackSessionSnapshot> {
    state.snapshot()
}

#[tauri::command]
pub fn dadaduck_open_fallback_browser(
    task_id: String,
    app: AppHandle,
    queue: State<'_, QueueManager>,
    fallback: State<'_, FallbackManager>,
) -> Result<FallbackSessionSnapshot, String> {
    browser_fallback::open_fallback_window(&app, &queue, &fallback, &task_id)
}

#[tauri::command]
pub fn dadaduck_fill_fallback_code(
    code: String,
    app: AppHandle,
    fallback: State<'_, FallbackManager>,
) -> Result<(), String> {
    browser_fallback::fill_fallback_code(&app, &fallback, &code)
}

#[tauri::command]
pub fn dadaduck_scan_fallback_documents(
    app: AppHandle,
    fallback: State<'_, FallbackManager>,
) -> Result<(), String> {
    browser_fallback::scan_fallback_documents(&app, &fallback)
}

#[tauri::command]
pub fn dadaduck_focus_fallback_window(
    app: AppHandle,
    fallback: State<'_, FallbackManager>,
) -> Result<(), String> {
    browser_fallback::focus_fallback_window(&app, &fallback)
}

#[tauri::command]
pub fn dadaduck_close_fallback_window(
    app: AppHandle,
    fallback: State<'_, FallbackManager>,
) -> Result<(), String> {
    browser_fallback::close_fallback_window(&app, &fallback)
}

#[tauri::command]
pub async fn dadaduck_import_task_documents(
    task_id: String,
    paths: Vec<String>,
    app: AppHandle,
    state: State<'_, QueueManager>,
) -> Result<ImportTaskDocsResult, String> {
    let sink = TauriProgressSink::new(app);
    let mut imported = 0usize;
    let mut errors = Vec::new();
    for raw_path in paths {
        let path = PathBuf::from(&raw_path);
        let suggested = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("document")
            .to_string();
        match state
            .ingest_captured_file(&task_id, &path, &suggested, None, false, &sink)
            .await
        {
            Ok(_) => imported += 1,
            Err(err) => errors.push(format!("{}：{}", suggested, err)),
        }
    }
    Ok(ImportTaskDocsResult { imported, errors })
}

// ─── Deep Casy Bridge (Case Matcher + Dossier Registration + Service-Date Gate) ───

fn infer_case_type_from_docket(docket: Option<&str>) -> &'static str {
    let d = docket.unwrap_or("");
    if d.contains("行初") || d.contains("行终") || d.contains("行申") || d.contains("行再") {
        "行政诉讼"
    } else if d.contains("民初") || d.contains("民终") || d.contains("知民") || d.contains("民再") {
        "民事诉讼"
    } else if d.contains("执") {
        "执行程序"
    } else {
        "诉讼专项"
    }
}

fn generate_unique_matter_code(pepin: &Connection, case_number: Option<&str>) -> String {
    let serial = case_number
        .and_then(|cn| Regex::new(r"(\d+)号").ok().and_then(|re| re.captures(cn)))
        .and_then(|caps| caps.get(1).map(|m| m.as_str().to_string()))
        .filter(|s| !s.is_empty());

    if let Some(num) = serial {
        let primary = format!("S-{num}");
        let exists: Option<i64> = pepin
            .query_row(
                "SELECT id FROM matters WHERE matter_code = ?1",
                params![primary],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or(None);
        if exists.is_none() {
            return primary;
        }
        for i in 2..=99 {
            let alt = format!("S-{num}-{i}");
            let alt_exists: Option<i64> = pepin
                .query_row(
                    "SELECT id FROM matters WHERE matter_code = ?1",
                    params![alt],
                    |r| r.get(0),
                )
                .optional()
                .unwrap_or(None);
            if alt_exists.is_none() {
                return alt;
            }
        }
    }

    for i in 1..=999 {
        let code = format!("S-DD-{i:02}");
        let exists: Option<i64> = pepin
            .query_row(
                "SELECT id FROM matters WHERE matter_code = ?1",
                params![code],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or(None);
        if exists.is_none() {
            return code;
        }
    }
    format!("S-DD-{}", chrono::Utc::now().timestamp() % 10000)
}

pub fn match_text_to_matter(
    pepin: &Connection,
    case_number: Option<&str>,
    court_name: Option<&str>,
    doc_names: &[String],
) -> Option<String> {
    let matcher = dossier::MatterMatcher::from_conn(pepin).ok()?;
    let mut parts = Vec::new();
    if let Some(cn) = case_number {
        if !cn.trim().is_empty() {
            parts.push(cn.trim().to_string());
        }
    }
    if let Some(ct) = court_name {
        if !ct.trim().is_empty() {
            parts.push(ct.trim().to_string());
        }
    }
    for d in doc_names {
        if !d.trim().is_empty() {
            parts.push(d.trim().to_string());
        }
    }
    let hay = parts.join("\n");
    if hay.trim().is_empty() {
        return None;
    }
    let (primary, _) = matcher.match_text(&hay);
    if primary.trim().is_empty() {
        None
    } else {
        Some(primary)
    }
}

pub fn ingest_item_with_connections(
    pepin: &Connection,
    wb: &Connection,
    item: &QueueItem,
    matter_code_override: Option<&str>,
    create_matter_if_missing: bool,
) -> anyhow::Result<DadaDuckIngestResult> {
    let valid_paths: Vec<String> = item
        .documents
        .iter()
        .map(|d| d.saved_path.trim().to_string())
        .filter(|p| !p.is_empty() && Path::new(p).exists() && Path::new(p).is_file())
        .collect();

    if valid_paths.is_empty() {
        anyhow::bail!("该送达任务下暂无已保存成功的本地文书文件（请先完成取件或点击刷新）");
    }

    let doc_names: Vec<String> = item
        .documents
        .iter()
        .map(|d| format!("{} {}", d.file_name, d.raw_title))
        .collect();

    let mut resolved_matter = matter_code_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            match_text_to_matter(
                pepin,
                item.case_number.as_deref(),
                item.court_name.as_deref(),
                &doc_names,
            )
        })
        .unwrap_or_default();

    let mut created_new_matter = false;
    if resolved_matter.is_empty() && create_matter_if_missing {
        if let Some(cn) = item.case_number.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let new_code = generate_unique_matter_code(pepin, Some(cn));
            let case_type = infer_case_type_from_docket(Some(cn));
            let forum = item.court_name.as_deref().unwrap_or("").trim();
            let parties = item.parties.join(" / ");
            let title = if forum.is_empty() {
                cn.to_string()
            } else {
                format!("{forum} {cn}")
            };
            let client_group = item
                .parties
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("电子送达收件")
                .to_string();
            let now = db::now_iso();
            pepin.execute(
                "INSERT INTO matters (
                    matter_code, client_group, case_type, title, docket_no, patent_no,
                    forum, parties, health_status, stage_summary, archived, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, ?7, '🟡 需关注或待确认', '通过小达鸭法院电子送达收件建档', 0, ?8, ?9)",
                params![
                    new_code,
                    client_group,
                    case_type,
                    title,
                    cn,
                    forum,
                    parties,
                    now,
                    now
                ],
            )?;
            resolved_matter = new_code;
            created_new_matter = true;
        }
    }

    let registered_count = dossier::register_external_files(
        wb,
        Some(pepin),
        &valid_paths,
        &resolved_matter,
        Some("01 官方文书"),
    )?;

    let receipt_label = match item.receipt_status {
        ReceiptStatus::Confirmed => "已向法院确认签收回执（电子送达已生效）",
        ReceiptStatus::Unconfirmed => "已尝试签收但回执状态待核实",
        ReceiptStatus::Unknown => "回执状态未知（需人工核实）",
        ReceiptStatus::NotRequested => "仅下载文书（未提交送达回执）",
    };

    let inferred_service_mode = if matches!(item.receipt_status, ReceiptStatus::Confirmed) {
        "electronic".to_string()
    } else {
        "unconfirmed".to_string()
    };

    let mut event_logged = false;
    if !resolved_matter.is_empty() {
        let doc_summary: Vec<&str> = item
            .documents
            .iter()
            .take(5)
            .map(|d| d.file_name.as_str())
            .collect();
        let detail = format!(
            "来源平台：{}；法院：{}；案号：{}；回执状态：{}；入卷文书（共 {} 份）：{}",
            item.platform_label,
            item.court_name.as_deref().unwrap_or("未提取"),
            item.case_number.as_deref().unwrap_or("未提取"),
            receipt_label,
            registered_count,
            doc_summary.join("、")
        );
        if db::create_event(
            pepin,
            db::today_date(),
            CreateEventInput {
                matter_code: resolved_matter.clone(),
                node_id: None,
                event_date: None,
                category: Some("法院电子送达".into()),
                title: format!(
                    "小达鸭入卷 {} 份送达文书（{}）",
                    registered_count,
                    if inferred_service_mode == "electronic" {
                        "已签收回执"
                    } else {
                        "仅下载·期限待核"
                    }
                ),
                detail: Some(detail),
                source_channel: Some("小达鸭 DadaDuck".into()),
                importance: Some("重要".into()),
                ..Default::default()
            },
        )
        .is_ok()
        {
            event_logged = true;
        }
    }

    Ok(DadaDuckIngestResult {
        matter_code: resolved_matter,
        created_new_matter,
        registered_count,
        event_logged,
        inferred_service_mode,
        primary_file_path: valid_paths.first().cloned(),
        all_file_paths: valid_paths,
        case_number: item.case_number.clone(),
        court_name: item.court_name.clone(),
    })
}

#[tauri::command]
pub fn dadaduck_match_preview(
    case_number: Option<String>,
    court_name: Option<String>,
    doc_names: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(|e| e.to_string())?;
    Ok(match_text_to_matter(
        &pepin,
        case_number.as_deref(),
        court_name.as_deref(),
        &doc_names,
    ))
}

#[tauri::command]
pub fn dadaduck_ingest_task_to_casy(
    task_id: String,
    matter_code_override: Option<String>,
    create_matter_if_missing: Option<bool>,
    state: State<'_, AppState>,
    queue: State<'_, QueueManager>,
) -> Result<DadaDuckIngestResult, String> {
    let snap = queue.snapshot();
    let item = snap
        .items
        .into_iter()
        .find(|i| i.id == task_id)
        .ok_or_else(|| "未找到对应的送达任务记录".to_string())?;

    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(|e| e.to_string())?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path)
        .map_err(|e| e.to_string())?;

    ingest_item_with_connections(
        &pepin,
        &wb,
        &item,
        matter_code_override.as_deref(),
        create_matter_if_missing.unwrap_or(false),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use models::{DeliveryParams, DocSaveStatus, ItemStatus, Platform};
    use tempfile::TempDir;

    #[test]
    fn test_dadaduck_ingest_to_casy_dossier_and_service_gate() {
        let (_ptmp, pepin) = setup_test_db();
        let wdir = TempDir::new().unwrap();
        let wb = workbench_db::open_workbench_conn(&wdir.path().join("wb.db")).unwrap();

        let doc_path = wdir.path().join("（2026）京73行初9901号_开庭传票_2026-12-02.pdf");
        std::fs::write(&doc_path, b"%PDF-1.4\n%test").unwrap();

        // 1. Download-only without receipt -> auto-creates case + sets unconfirmed Service-Date Gate
        let item_dl_only = QueueItem {
            id: "task-1".into(),
            raw_text: "".into(),
            platform: Platform::Zxfw,
            platform_label: "全国统一送达".into(),
            url: "https://zxfw.court.gov.cn/example".into(),
            params: DeliveryParams::default(),
            fingerprint: "fp1".into(),
            case_number: Some("（2026）京73行初9901号".into()),
            court_name: Some("北京知识产权法院".into()),
            parties: vec!["某光电公司".into()],
            sms_code: None,
            status: ItemStatus::Completed,
            status_message: "已下载 1 份".into(),
            stage_label: "已完成".into(),
            receipt_status: ReceiptStatus::NotRequested,
            identity_attempts_used: 0,
            identity_attempts_limit: 2,
            documents: vec![DownloadedDoc {
                raw_title: "开庭传票".into(),
                file_name: "（2026）京73行初9901号_开庭传票_2026-12-02.pdf".into(),
                saved_path: doc_path.to_string_lossy().to_string(),
                storage_uri: None,
                display_location: doc_path.to_string_lossy().to_string(),
                staging_path: None,
                save_status: DocSaveStatus::Saved,
                save_error: None,
                size_bytes: 14,
                court_name: Some("北京知识产权法院".into()),
                document_id: None,
                source_key: None,
                format: Some("pdf".into()),
            }],
            failures: vec![],
            current_doc_index: 1,
            current_doc_total: 1,
            current_doc_name: None,
            current_target_file_name: None,
            bytes_received: 14,
            total_bytes: Some(14),
            speed_bytes_per_sec: 0,
        };

        let res1 = ingest_item_with_connections(&pepin, &wb, &item_dl_only, None, true).unwrap();
        assert!(res1.created_new_matter);
        assert_eq!(res1.matter_code, "S-9901");
        assert_eq!(res1.registered_count, 1);
        assert_eq!(res1.inferred_service_mode, "unconfirmed");
        assert!(res1.event_logged);

        // 2. Confirmed receipt -> dynamically matches existing S-9901 & sets electronic service mode
        let mut item_confirmed = item_dl_only;
        item_confirmed.receipt_status = ReceiptStatus::Confirmed;
        let res2 = ingest_item_with_connections(&pepin, &wb, &item_confirmed, None, false).unwrap();
        assert!(!res2.created_new_matter);
        assert_eq!(res2.matter_code, "S-9901");
        assert_eq!(res2.inferred_service_mode, "electronic");

        let dossier_list = dossier::list_dossier_entries(
            &wb,
            Some("S-9901"),
            Some("01 官方文书"),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(dossier_list.len(), 1);
    }
}
