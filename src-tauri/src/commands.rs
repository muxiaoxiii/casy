use crate::agent::sessions::{self, AgentSessionMeta, LoadedSession};
use crate::agent::AgentManager;
use crate::bridges::{self, EcosystemHealth};
use crate::config::{
    self, AiConfigStatus, AiTestResult, AppConfig, FederationConfigStatus, FederationLoginInput,
    FederationTestResult, PublicConfigStatus, SaveAiConfigInput, SaveFederationConfigInput,
};
use crate::db;
use crate::deadlines::{self, CalendarDayMark, DeadlineResult, StatutoryRuleMeta};
use crate::dossier::{
    self, BatchUpdateDossierInput, DossierCollectionSummary, DossierEntry,
    DossierEvidenceAiInput, DossierEvidenceAiPreview, DossierInspectResult, DossierPageResult,
    DossierQueryRequest, DossierRoot, DossierSavedView, DossierSummary, EvidenceCollectionItem,
    UpdateCollectionItemInput, UpdateDossierInput,
};
use crate::feishu::{self, FeishuConfigStatus, FeishuSyncResult, SaveFeishuConfigInput};
use crate::models::*;
use crate::organizer::{
    self, DossierSyncTarget, FolderTidyPlan, FollowupTaskResult, OrganizerBatchSummary,
    OrganizerExecuteItem, OrganizerOperationRecord, OrganizerRule, OrganizerUndoResult,
    SyncExecuteResult, SyncPreviewResult, UpsertOrganizerRuleInput, UpsertSyncTargetInput,
};
use crate::pocket::{
    self, EventAiDraftInput, EventAiDraftPreview, JournalDraftAiInput, JournalDraftAiPreview,
    PocketAnalyzeResult, PocketCommitItem, PocketCommitResult, PocketOperationRecord,
    PocketRuleConfig, PocketUndoResult, QuickQueryAnswer, StageSummaryAiInput,
    StageSummaryAiPreview, UniversalInputPreview, UniversalSubmitInput, UniversalSubmitResult,
};
use crate::procedures::{
    self, CaseIntakeDraft, CreateCaseIntakeResult, MatterProcedureBundle, MatterProfile,
    ProcedureTrackDef,
};
use crate::recommender::{
    self, AdoptRecommendationInput, AdoptRecommendationResult, LegalPlaybook,
    RecommendationBundle, RecommendationRequest,
};
use crate::reports::{
    self, DailyBrief, ExportResult, ProfessionalReportPreview, ProfessionalReportRequest,
    WeeklySummary,
};
use crate::webdav_sync::{
    self, CloudAuditSummary, DossierSyncChange, SaveWebDavConfigInput, WebDavConfigStatus,
    WebDavSyncResult, WebDavTestResult,
};
use crate::sandbox::{self, SandboxSeedResult, SandboxStatus};
use crate::updater::{
    self, AppUpdateInstallResult, AppUpdateStatus, SaveUpdaterConfigInput, UpdateProgressEvent,
    UpdaterConfig,
};
use crate::workbench_db::{
    self, FocusSession, JournalNote, NodeDependency, NodeDossierLinkItem, QuickTodo,
    RecordFocusInput, TodayRhythm, WorkspaceSavedView,
};
use chrono::NaiveDate;
use serde_json::Value;
use std::sync::{Arc, RwLock};
use tauri::{AppHandle, Emitter, State};

pub struct AppState {
    pub config: RwLock<AppConfig>,
    pub agent: Arc<AgentManager>,
}

impl AppState {
    pub fn new(config: AppConfig) -> Self {
        Self {
            config: RwLock::new(config),
            agent: Arc::new(AgentManager::new()),
        }
    }

    pub fn config_snapshot(&self) -> AppConfig {
        self.config
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    pub fn reload_config(&self) -> AppConfig {
        let next = AppConfig::load();
        if let Ok(mut w) = self.config.write() {
            *w = next.clone();
        }
        next
    }
}

fn err_str(e: impl ToString) -> String {
    e.to_string()
}

fn parse_target_date(date_str: Option<String>) -> NaiveDate {
    date_str
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .unwrap_or_else(db::today_date)
}

#[tauri::command]
pub fn get_config_status(state: State<'_, AppState>) -> PublicConfigStatus {
    state.config_snapshot().public_status()
}

#[tauri::command]
pub fn ai_get_config_status(state: State<'_, AppState>) -> AiConfigStatus {
    let cfg = state.config_snapshot();
    config::get_ai_config_status(&cfg)
}

#[tauri::command]
pub fn ai_save_config(
    state: State<'_, AppState>,
    input: SaveAiConfigInput,
) -> Result<AiConfigStatus, String> {
    let cfg = state.config_snapshot();
    let saved = config::save_ai_config(&cfg, input).map_err(err_str)?;
    let _ = state.reload_config();
    Ok(saved)
}

#[tauri::command]
pub async fn ai_test_connection(
    state: State<'_, AppState>,
    input: Option<SaveAiConfigInput>,
) -> Result<AiTestResult, String> {
    let cfg = state.config_snapshot();
    Ok(config::test_ai_connection(&cfg, input).await)
}

#[tauri::command]
pub fn federation_get_status(state: State<'_, AppState>) -> FederationConfigStatus {
    let cfg = state.config_snapshot();
    config::get_federation_config_status(&cfg)
}

#[tauri::command]
pub fn federation_save_config(
    state: State<'_, AppState>,
    input: SaveFederationConfigInput,
) -> Result<FederationConfigStatus, String> {
    let cfg = state.config_snapshot();
    let saved = config::save_federation_config(&cfg, input).map_err(err_str)?;
    let _ = state.reload_config();
    Ok(saved)
}

#[tauri::command]
pub async fn federation_test_connection(
    state: State<'_, AppState>,
    input: Option<SaveFederationConfigInput>,
) -> Result<FederationTestResult, String> {
    let mut cfg = state.config_snapshot();
    if let Some(ov) = input {
        if !ov.mode.trim().is_empty() {
            cfg.federation_mode = config::normalize_federation_mode(&ov.mode);
        }
        if !ov.local_maiia_url.trim().is_empty() {
            cfg.local_maiia_url = ov.local_maiia_url.trim().trim_end_matches('/').to_string();
        }
        if !ov.local_myna_url.trim().is_empty() {
            cfg.local_myna_url = ov.local_myna_url.trim().trim_end_matches('/').to_string();
        }
        if !ov.external_port.trim().is_empty() {
            cfg.external_port = config::normalize_external_port(&ov.external_port);
        }
        if !ov.remote_maiia_url.trim().is_empty() {
            cfg.remote_maiia_url = ov.remote_maiia_url.trim().trim_end_matches('/').to_string();
        }
        if !ov.remote_myna_url.trim().is_empty() {
            cfg.remote_myna_url = ov.remote_myna_url.trim().trim_end_matches('/').to_string();
        }
        if !ov.tenant.trim().is_empty() {
            cfg.maiia_tenant = ov.tenant.trim().to_string();
        }
        if ov.clear_auth_token.unwrap_or(false) {
            cfg.federation_token.clear();
            cfg.myna_api_token.clear();
        } else if let Some(tok) = ov.auth_token.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            cfg.federation_token = tok.to_string();
            cfg.myna_api_token = tok.to_string();
        }
    }
    Ok(bridges::test_federation_connection(&cfg).await)
}

#[tauri::command]
pub async fn federation_login(
    state: State<'_, AppState>,
    input: FederationLoginInput,
) -> Result<FederationConfigStatus, String> {
    let cfg = state.config_snapshot();
    let saved = bridges::federation_login_and_save(&cfg, input)
        .await
        .map_err(err_str)?;
    let _ = state.reload_config();
    Ok(saved)
}

#[tauri::command]
pub async fn check_ecosystem_health(state: State<'_, AppState>) -> Result<EcosystemHealth, String> {
    let cfg = state.config_snapshot();
    Ok(bridges::check_health(&cfg).await)
}

// ─── Sandbox Drill Mode & Demo Seed ───

#[tauri::command]
pub fn get_sandbox_status(state: State<'_, AppState>) -> Result<SandboxStatus, String> {
    let cfg = state.config_snapshot();
    sandbox::get_sandbox_status(&cfg).map_err(err_str)
}

#[tauri::command]
pub fn set_sandbox_mode(state: State<'_, AppState>, enabled: bool) -> Result<SandboxStatus, String> {
    if let Ok(env_val) = std::env::var("CASY_SANDBOX_MODE") {
        let lower = env_val.trim().to_ascii_lowercase();
        if !enabled && matches!(lower.as_str(), "1" | "true" | "yes" | "on") {
            return Err("当前进程通过 CASY_SANDBOX_MODE 环境变量锁定在沙盒隔离模式，无法切回正式库".into());
        }
    }
    config::set_sandbox_enabled_flag(enabled).map_err(err_str)?;
    let cfg = state.reload_config();
    let _ = db::open_conn(&cfg.db_path);
    let _ = workbench_db::open_workbench_conn(&cfg.workbench_db_path);
    if !cfg.sandbox_mode {
        let _ = dossier::sync_all_dossier_sources(&cfg);
    }
    sandbox::get_sandbox_status(&cfg).map_err(err_str)
}

#[tauri::command]
pub fn seed_sandbox_demo_data(state: State<'_, AppState>) -> Result<SandboxSeedResult, String> {
    let cfg = state.config_snapshot();
    sandbox::seed_sandbox_demo_data(&cfg).map_err(err_str)
}

#[tauri::command]
pub fn seed_sandbox_mega_dossier(
    state: State<'_, AppState>,
    count: Option<usize>,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    sandbox::seed_sandbox_mega_dossier(&cfg, count).map_err(err_str)
}

#[tauri::command]
pub fn clear_sandbox_data(state: State<'_, AppState>) -> Result<SandboxStatus, String> {
    let cfg = state.config_snapshot();
    sandbox::clear_sandbox_data(&cfg).map_err(err_str)
}

#[tauri::command]
pub fn get_dashboard(state: State<'_, AppState>) -> Result<DashboardData, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::get_dashboard(&conn, db::today_date()).map_err(err_str)
}

#[tauri::command]
pub fn list_matters(
    state: State<'_, AppState>,
    client_group: Option<String>,
    search: Option<String>,
    include_archived: Option<bool>,
) -> Result<Vec<Matter>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::list_matters(
        &conn,
        db::today_date(),
        client_group.as_deref(),
        search.as_deref(),
        include_archived.unwrap_or(false),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn get_matter_detail(state: State<'_, AppState>, matter_code: String) -> Result<MatterDetail, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::get_matter_detail(&conn, db::today_date(), &matter_code).map_err(err_str)
}

#[tauri::command]
pub fn update_matter(
    state: State<'_, AppState>,
    matter_code: String,
    patch: UpdateMatterInput,
) -> Result<Matter, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::update_matter(&conn, db::today_date(), &matter_code, patch).map_err(err_str)
}

#[tauri::command]
pub fn list_nodes(
    state: State<'_, AppState>,
    matter_code: Option<String>,
    client_group: Option<String>,
    status: Option<String>,
    only_open: Option<bool>,
    only_needs_review: Option<bool>,
    search: Option<String>,
) -> Result<Vec<NodeItem>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::list_nodes(
        &conn,
        db::today_date(),
        matter_code.as_deref(),
        client_group.as_deref(),
        status.as_deref(),
        only_open.unwrap_or(false),
        only_needs_review.unwrap_or(false),
        search.as_deref(),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn create_node(state: State<'_, AppState>, input: CreateNodeInput) -> Result<NodeItem, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::create_node(&conn, db::today_date(), input).map_err(err_str)
}

#[tauri::command]
pub fn create_nodes_batch(
    state: State<'_, AppState>,
    input: CreateNodeBatchInput,
) -> Result<Vec<NodeItem>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::create_nodes_batch(&conn, db::today_date(), input).map_err(err_str)
}

#[tauri::command]
pub fn update_node(
    state: State<'_, AppState>,
    node_code: String,
    patch: UpdateNodeInput,
) -> Result<NodeItem, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::update_node(&conn, db::today_date(), &node_code, patch).map_err(err_str)
}

#[tauri::command]
pub fn batch_update_nodes(
    state: State<'_, AppState>,
    input: BatchUpdateNodesInput,
) -> Result<Vec<NodeItem>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::batch_update_nodes(&conn, db::today_date(), input).map_err(err_str)
}

#[tauri::command]
pub fn complete_nodes(
    state: State<'_, AppState>,
    node_codes: Vec<String>,
    note: Option<String>,
) -> Result<Vec<NodeItem>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::complete_nodes(&conn, db::today_date(), &node_codes, note.as_deref()).map_err(err_str)
}

#[tauri::command]
pub async fn delete_nodes(state: State<'_, AppState>, node_codes: Vec<String>) -> Result<Value, String> {
    let cfg = state.config_snapshot();
    bridges::delete_nodes_with_sync(&cfg, &node_codes)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn list_events(
    state: State<'_, AppState>,
    matter_code: Option<String>,
    limit: Option<i64>,
) -> Result<Vec<ProcessEvent>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::list_events(&conn, matter_code.as_deref(), limit.unwrap_or(50)).map_err(err_str)
}

#[tauri::command]
pub fn create_event(state: State<'_, AppState>, input: CreateEventInput) -> Result<ProcessEvent, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::create_event(&conn, db::today_date(), input).map_err(err_str)
}

#[tauri::command]
pub fn update_event(
    state: State<'_, AppState>,
    event_id: i64,
    patch: UpdateEventInput,
) -> Result<ProcessEvent, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::update_event(&conn, event_id, patch).map_err(err_str)
}

#[tauri::command]
pub async fn enrich_event_draft_ai(
    state: State<'_, AppState>,
    input: EventAiDraftInput,
) -> Result<EventAiDraftPreview, String> {
    let cfg = state.config_snapshot();
    pocket::enrich_event_draft_ai(cfg, input)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn enrich_stage_summary_ai(
    state: State<'_, AppState>,
    input: StageSummaryAiInput,
) -> Result<StageSummaryAiPreview, String> {
    let cfg = state.config_snapshot();
    pocket::enrich_stage_summary_ai(cfg, input)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn enrich_journal_draft_ai(
    state: State<'_, AppState>,
    input: JournalDraftAiInput,
) -> Result<JournalDraftAiPreview, String> {
    let cfg = state.config_snapshot();
    pocket::enrich_journal_draft_ai(cfg, input)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn list_files(state: State<'_, AppState>, matter_code: Option<String>) -> Result<Vec<MatterFile>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::list_files(&conn, matter_code.as_deref()).map_err(err_str)
}

#[tauri::command]
pub fn list_workflows(state: State<'_, AppState>) -> Result<Vec<WorkflowTemplate>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::list_workflows(&conn).map_err(err_str)
}

#[tauri::command]
pub fn apply_workflow(
    state: State<'_, AppState>,
    template_code: String,
    matter_code: String,
    anchor_date: String,
) -> Result<Vec<NodeItem>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::apply_workflow(&conn, db::today_date(), &template_code, &matter_code, &anchor_date)
        .map_err(err_str)
}

#[tauri::command]
pub fn list_deadline_rules() -> Vec<StatutoryRuleMeta> {
    deadlines::list_statutory_rules()
}

#[tauri::command]
pub fn calculate_deadline(
    rule_id: String,
    base_date: String,
    custom_amount: Option<u32>,
) -> Result<DeadlineResult, String> {
    deadlines::calculate_deadline(&rule_id, &base_date, custom_amount).map_err(err_str)
}

#[tauri::command]
pub fn get_daily_brief(state: State<'_, AppState>, date: Option<String>) -> Result<DailyBrief, String> {
    let cfg = state.config_snapshot();
    let d = parse_target_date(date);
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let mut brief = reports::generate_daily_brief(&pepin, d).map_err(err_str)?;
    if let Ok(wb) = workbench_db::open_workbench_conn(&cfg.workbench_db_path) {
        if let Ok(rhythm) = workbench_db::get_today_rhythm(&wb, &pepin, d) {
            brief.focus_minutes = rhythm.focus_minutes_today;
            if let Some(j) = rhythm.journal {
                brief.journal_note = j.note_text;
                brief.mood = j.mood;
            }
        }
    }
    Ok(brief)
}

#[tauri::command]
pub fn get_weekly_summary(
    state: State<'_, AppState>,
    date: Option<String>,
) -> Result<WeeklySummary, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    reports::generate_weekly_summary(&conn, parse_target_date(date)).map_err(err_str)
}

#[tauri::command]
pub async fn polish_report(
    state: State<'_, AppState>,
    markdown: String,
    kind: String,
    model: Option<String>,
) -> Result<String, String> {
    let cfg = state.config_snapshot();
    reports::polish_report_narrative(&cfg, &markdown, &kind, model.as_deref())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn export_report(
    state: State<'_, AppState>,
    kind: String,
    format: String,
    style_id: String,
    date: String,
    polished_narrative: Option<String>,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    tokio::task::spawn_blocking(move || {
        reports::export_report_to_disk(
            &cfg,
            &kind,
            &format,
            &style_id,
            &date,
            polished_narrative.as_deref(),
        )
    })
    .await
    .map_err(err_str)?
    .map_err(err_str)
}

#[tauri::command]
pub async fn preview_professional_report(
    state: State<'_, AppState>,
    req: ProfessionalReportRequest,
) -> Result<ProfessionalReportPreview, String> {
    let cfg = state.config_snapshot();
    tokio::task::spawn_blocking(move || reports::build_professional_report_html(&cfg, &req))
        .await
        .map_err(err_str)?
        .map_err(err_str)
}

#[tauri::command]
pub async fn export_professional_report(
    state: State<'_, AppState>,
    req: ProfessionalReportRequest,
    format: String,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    tokio::task::spawn_blocking(move || reports::export_professional_report(&cfg, &req, &format))
        .await
        .map_err(err_str)?
        .map_err(err_str)
}

#[tauri::command]
pub fn save_report_png(
    state: State<'_, AppState>,
    filename: String,
    base64_png: String,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    reports::save_report_png_to_disk(&cfg, &filename, &base64_png).map_err(err_str)
}

#[tauri::command]
pub fn generate_personal_brief(
    state: State<'_, AppState>,
    kind: String,
    date: Option<String>,
) -> Result<reports::PersonalBriefPayload, String> {
    let cfg = state.config_snapshot();
    let d = parse_target_date(date);
    reports::generate_personal_brief(&cfg, &kind, d).map_err(err_str)
}

#[tauri::command]
pub async fn export_html_snapshot_to_pdf(
    state: State<'_, AppState>,
    file_stem: String,
    html: String,
    layout: Option<String>,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    tokio::task::spawn_blocking(move || {
        reports::export_html_snapshot_to_pdf(&cfg, &file_stem, &html, layout.as_deref())
    })
    .await
    .map_err(err_str)?
    .map_err(err_str)
}

#[tauri::command]
pub async fn export_html_snapshot_to_png(
    state: State<'_, AppState>,
    file_stem: String,
    html: String,
    viewport_width: Option<u32>,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    tokio::task::spawn_blocking(move || {
        reports::export_html_snapshot_to_png(&cfg, &file_stem, &html, viewport_width)
    })
    .await
    .map_err(err_str)?
    .map_err(err_str)
}

#[tauri::command]
pub fn hydrate_keepsake_html_cmd(html: String) -> String {
    reports::hydrate_keepsake_html(&html)
}

#[tauri::command]
pub fn export_html_snapshot_to_html(
    state: State<'_, AppState>,
    file_stem: String,
    html: String,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    reports::export_html_snapshot_to_html(&cfg, &file_stem, &html).map_err(err_str)
}

// ─── Emotional Rhythm, Top-3 Pins & Focus Space ───

#[tauri::command]
pub fn get_today_rhythm(state: State<'_, AppState>, date: Option<String>) -> Result<TodayRhythm, String> {
    let cfg = state.config_snapshot();
    let d = parse_target_date(date);
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    workbench_db::get_today_rhythm(&wb, &pepin, d).map_err(err_str)
}

#[tauri::command]
pub fn toggle_daily_pin(
    state: State<'_, AppState>,
    node_code: String,
    date: Option<String>,
) -> Result<Vec<String>, String> {
    let cfg = state.config_snapshot();
    let d = parse_target_date(date);
    let date_ymd = d.format("%Y-%m-%d").to_string();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    workbench_db::toggle_daily_pin(&wb, &pepin, &date_ymd, &node_code).map_err(err_str)
}

#[tauri::command]
pub fn auto_recommend_top3(state: State<'_, AppState>, date: Option<String>) -> Result<TodayRhythm, String> {
    let cfg = state.config_snapshot();
    let d = parse_target_date(date);
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    workbench_db::auto_recommend_top3(&wb, &pepin, d).map_err(err_str)?;
    workbench_db::get_today_rhythm(&wb, &pepin, d).map_err(err_str)
}

#[tauri::command]
pub fn record_focus_session(
    state: State<'_, AppState>,
    input: RecordFocusInput,
) -> Result<FocusSession, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    workbench_db::record_focus_session(&wb, &pepin, db::today_date(), input).map_err(err_str)
}

#[tauri::command]
pub fn save_journal_note(
    state: State<'_, AppState>,
    kind: String,
    date_key: String,
    mood: String,
    note_text: String,
) -> Result<JournalNote, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::save_journal_note(&wb, &kind, &date_key, &mood, &note_text).map_err(err_str)
}

#[tauri::command]
pub fn load_journal_note(
    state: State<'_, AppState>,
    kind: String,
    date_key: String,
) -> Result<Option<JournalNote>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::load_journal_note(&wb, &kind, &date_key).map_err(err_str)
}

// ─── Dossier & Case File Library ───

#[tauri::command]
pub fn dossier_sync(state: State<'_, AppState>) -> Result<DossierSummary, String> {
    let cfg = state.config_snapshot();
    dossier::sync_all_dossier_sources(&cfg).map_err(err_str)
}

#[tauri::command]
pub fn dossier_summary(state: State<'_, AppState>) -> Result<DossierSummary, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::get_dossier_summary(&wb).map_err(err_str)
}

#[tauri::command]
pub fn dossier_list(
    state: State<'_, AppState>,
    matter_code: Option<String>,
    stage_folder: Option<String>,
    party_role: Option<String>,
    smart_view: Option<String>,
    search: Option<String>,
    sort_by: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<DossierEntry>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let mut list = dossier::list_dossier_entries(
        &wb,
        matter_code.as_deref(),
        stage_folder.as_deref(),
        party_role.as_deref(),
        smart_view.as_deref(),
        search.as_deref(),
        sort_by.as_deref(),
    )
    .map_err(err_str)?;
    if let Some(lim) = limit {
        list.truncate(lim);
    }
    Ok(list)
}

#[tauri::command]
pub fn dossier_inspect(state: State<'_, AppState>, full_path: String) -> Result<DossierInspectResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
    dossier::inspect_file_content(wb.as_ref(), &full_path).map_err(err_str)
}

#[tauri::command]
pub fn dossier_update(
    state: State<'_, AppState>,
    entry_id: i64,
    patch: UpdateDossierInput,
) -> Result<DossierEntry, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    dossier::update_dossier_entry(&wb, pepin.as_ref(), entry_id, patch).map_err(err_str)
}

#[tauri::command]
pub fn dossier_add_root(
    state: State<'_, AppState>,
    label: String,
    root_path: String,
    default_matter_code: Option<String>,
) -> Result<DossierRoot, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let root = dossier::add_dossier_root(
        &wb,
        &label,
        &root_path,
        default_matter_code.as_deref().unwrap_or(""),
    )
    .map_err(err_str)?;
    let _ = dossier::sync_all_dossier_sources(&cfg);
    Ok(root)
}

#[tauri::command]
pub fn dossier_remove_root(state: State<'_, AppState>, root_id: i64) -> Result<(), String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::remove_dossier_root(&wb, root_id).map_err(err_str)
}

#[tauri::command]
pub fn dossier_register_files(
    state: State<'_, AppState>,
    paths: Vec<String>,
    matter_code: Option<String>,
    stage_folder: Option<String>,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    dossier::register_external_files(
        &wb,
        pepin.as_ref(),
        &paths,
        matter_code.as_deref().unwrap_or(""),
        stage_folder.as_deref(),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn dossier_export_catalog(
    state: State<'_, AppState>,
    matter_code: Option<String>,
    format: Option<String>,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let fmt = format.unwrap_or_else(|| "html".into());
    let (path, bytes) =
        dossier::export_dossier_catalog(&wb, &cfg, matter_code.as_deref(), &fmt)
            .map_err(err_str)?;
    Ok(ExportResult {
        path,
        format: fmt,
        bytes,
    })
}

#[tauri::command]
pub fn dossier_query_page(
    state: State<'_, AppState>,
    req: DossierQueryRequest,
) -> Result<DossierPageResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::query_dossier_page(&wb, &req).map_err(err_str)
}

#[tauri::command]
pub fn dossier_batch_update(
    state: State<'_, AppState>,
    input: BatchUpdateDossierInput,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    dossier::batch_update_entries(&wb, pepin.as_ref(), input).map_err(err_str)
}

#[tauri::command]
pub fn dossier_relink_root(
    state: State<'_, AppState>,
    root_id: i64,
    new_root_path: String,
) -> Result<DossierRoot, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::relink_dossier_root(&wb, root_id, &new_root_path).map_err(err_str)
}

#[tauri::command]
pub fn dossier_import_manifest(
    state: State<'_, AppState>,
    manifest_path: String,
    virtual_root_path: String,
    label: String,
    default_matter_code: Option<String>,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    dossier::import_manifest_jsonl(
        &wb,
        pepin.as_ref(),
        &manifest_path,
        &virtual_root_path,
        &label,
        default_matter_code.as_deref().unwrap_or(""),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn dossier_compute_hashes(
    state: State<'_, AppState>,
    root_id: Option<i64>,
    max_mb: Option<i64>,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::compute_missing_hashes(&wb, root_id, max_mb.unwrap_or(50)).map_err(err_str)
}

#[tauri::command]
pub fn dossier_create_collection(
    state: State<'_, AppState>,
    name: String,
    kind: Option<String>,
    matter_code: Option<String>,
    note: Option<String>,
    entry_ids: Vec<i64>,
) -> Result<DossierCollectionSummary, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::create_collection(
        &wb,
        &name,
        kind.as_deref().unwrap_or("submission"),
        matter_code.as_deref().unwrap_or(""),
        note.as_deref().unwrap_or(""),
        &entry_ids,
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn dossier_add_to_collection(
    state: State<'_, AppState>,
    collection_id: i64,
    entry_ids: Vec<i64>,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::add_to_collection(&wb, collection_id, &entry_ids).map_err(err_str)
}

#[tauri::command]
pub fn dossier_remove_from_collection(
    state: State<'_, AppState>,
    collection_id: i64,
    entry_ids: Vec<i64>,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::remove_from_collection(&wb, collection_id, &entry_ids).map_err(err_str)
}

#[tauri::command]
pub fn dossier_delete_collection(
    state: State<'_, AppState>,
    collection_id: i64,
) -> Result<(), String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::delete_collection(&wb, collection_id).map_err(err_str)
}

#[tauri::command]
pub fn dossier_export_collection(
    state: State<'_, AppState>,
    collection_id: i64,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let (path, bytes) =
        dossier::export_collection_catalog(&wb, &cfg, collection_id).map_err(err_str)?;
    Ok(ExportResult {
        path,
        format: "html".into(),
        bytes,
    })
}

#[tauri::command]
pub fn dossier_save_view(
    state: State<'_, AppState>,
    name: String,
    query_json: String,
) -> Result<DossierSavedView, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::save_dossier_view(&wb, &name, &query_json).map_err(err_str)
}

#[tauri::command]
pub fn dossier_delete_view(state: State<'_, AppState>, view_id: i64) -> Result<(), String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::delete_dossier_view(&wb, view_id).map_err(err_str)
}

#[tauri::command]
pub async fn pick_local_paths(directory: bool, multiple: bool) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || dossier::pick_macos_paths(directory, multiple))
        .await
        .map_err(err_str)?
        .map_err(err_str)
}

#[tauri::command]
pub async fn maiia_digest(
    state: State<'_, AppState>,
    limit: Option<u32>,
    only_unacked: Option<bool>,
) -> Result<Value, String> {
    let cfg = state.config_snapshot();
    bridges::maiia_digest(&cfg, limit.unwrap_or(20), only_unacked.unwrap_or(false))
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn maiia_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<u32>,
) -> Result<Value, String> {
    let cfg = state.config_snapshot();
    bridges::maiia_search(&cfg, &query, limit.unwrap_or(20))
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn maiia_read_email(
    state: State<'_, AppState>,
    folder_path: String,
) -> Result<Value, String> {
    let cfg = state.config_snapshot();
    bridges::maiia_read_email(&cfg, &folder_path)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn myna_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<u32>,
) -> Result<Value, String> {
    let cfg = state.config_snapshot();
    bridges::myna_search(&cfg, &query, limit.unwrap_or(15))
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn feishu_get_status(state: State<'_, AppState>) -> FeishuConfigStatus {
    let cfg = state.config_snapshot();
    feishu::get_feishu_status(&cfg)
}

#[tauri::command]
pub fn feishu_save_config(
    state: State<'_, AppState>,
    input: SaveFeishuConfigInput,
) -> Result<FeishuConfigStatus, String> {
    let cfg = state.config_snapshot();
    feishu::save_feishu_config(&cfg, input).map_err(err_str)
}

#[tauri::command]
pub async fn sync_feishu_pull(state: State<'_, AppState>) -> Result<FeishuSyncResult, String> {
    let cfg = state.config_snapshot();
    feishu::pull_from_feishu(&cfg)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn sync_feishu_push(state: State<'_, AppState>) -> Result<FeishuSyncResult, String> {
    let cfg = state.config_snapshot();
    feishu::push_to_feishu(&cfg)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn export_pepin_sheet(
    state: State<'_, AppState>,
    kind: String,
    matter_code: Option<String>,
    matter_codes: Option<Vec<String>>,
    node_codes: Option<Vec<String>>,
    format: Option<String>,
) -> Result<Value, String> {
    let cfg = state.config_snapshot();
    let resolved_matters = if matter_codes.as_ref().map(|v| !v.is_empty()).unwrap_or(false) {
        matter_codes
    } else {
        matter_code
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| vec![s])
    };
    bridges::run_pepin_export_filtered(&cfg, &kind, resolved_matters, node_codes, format.as_deref())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn open_local_path(path: String, reveal_in_finder: Option<bool>) -> Result<(), String> {
    bridges::open_path_in_macos(&path, reveal_in_finder.unwrap_or(false))
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn agent_list_sessions(state: State<'_, AppState>) -> Result<Vec<AgentSessionMeta>, String> {
    let cfg = state.config_snapshot();
    sessions::list_sessions(&cfg.sessions_dir).map_err(err_str)
}

#[tauri::command]
pub fn agent_create_session(
    state: State<'_, AppState>,
    title: Option<String>,
    model: Option<String>,
) -> Result<AgentSessionMeta, String> {
    let cfg = state.config_snapshot();
    sessions::create_session(&cfg.sessions_dir, title.as_deref(), model.as_deref())
        .map_err(err_str)
}

#[tauri::command]
pub fn agent_load_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<LoadedSession, String> {
    let cfg = state.config_snapshot();
    sessions::load_session(&cfg.sessions_dir, &session_id).map_err(err_str)
}

#[tauri::command]
pub fn agent_delete_session(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    let cfg = state.config_snapshot();
    sessions::delete_session(&cfg.sessions_dir, &session_id).map_err(err_str)
}

#[tauri::command]
pub fn agent_rename_session(
    state: State<'_, AppState>,
    session_id: String,
    title: String,
) -> Result<AgentSessionMeta, String> {
    let cfg = state.config_snapshot();
    sessions::rename_session(&cfg.sessions_dir, &session_id, &title).map_err(err_str)
}

#[tauri::command]
pub async fn agent_compact_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<LoadedSession, String> {
    let cfg = state.config_snapshot();
    sessions::compact_session(&cfg, &session_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn agent_send_message(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    message: String,
    model: String,
    matter_context: Option<String>,
) -> Result<String, String> {
    let cfg = state.config_snapshot();
    state
        .agent
        .start_run(
            app,
            cfg,
            session_id,
            message,
            model,
            matter_context,
        )
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn agent_list_approvals(
    state: State<'_, AppState>,
    session_id: Option<String>,
) -> Result<Vec<crate::agent::runner::ApprovalRequestPayload>, String> {
    Ok(state.agent.list_pending_approvals(session_id.as_deref()).await)
}

#[tauri::command]
pub async fn agent_resolve_approval(
    state: State<'_, AppState>,
    approval_id: String,
    approved: bool,
) -> Result<bool, String> {
    Ok(state.agent.resolve_approval(&approval_id, approved).await)
}

#[tauri::command]
pub async fn agent_resolve_all_approvals(
    state: State<'_, AppState>,
    session_id: Option<String>,
    approved: bool,
) -> Result<usize, String> {
    Ok(state
        .agent
        .resolve_all_approvals(session_id.as_deref(), approved)
        .await)
}

#[tauri::command]
pub async fn agent_enqueue_message(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    message: String,
    mode: String,
    model: String,
    matter_context: Option<String>,
) -> Result<Vec<crate::agent::runner::AgentQueueItem>, String> {
    let cfg = state.config_snapshot();
    state
        .agent
        .enqueue_message(app, cfg, session_id, message, mode, model, matter_context)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn agent_manage_queue(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    action: String,
    item_id: Option<String>,
) -> Result<Vec<crate::agent::runner::AgentQueueItem>, String> {
    Ok(state
        .agent
        .manage_queue(Some(&app), &session_id, &action, item_id.as_deref())
        .await)
}

#[tauri::command]
pub fn dossier_rematch_all(
    state: State<'_, AppState>,
    only_unfiled: Option<bool>,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    dossier::rematch_dossier_entries(&wb, &pepin, only_unfiled.unwrap_or(true)).map_err(err_str)
}

#[tauri::command]
pub async fn recommend_for_target(
    state: State<'_, AppState>,
    req: RecommendationRequest,
) -> Result<RecommendationBundle, String> {
    let cfg = state.config_snapshot();
    tokio::task::spawn_blocking(move || {
        let pepin = db::open_conn(&cfg.db_path)?;
        let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
        recommender::analyze_and_recommend(&cfg, &pepin, wb.as_ref(), &req)
    })
    .await
    .map_err(err_str)?
    .map_err(err_str)
}

#[tauri::command]
pub async fn recommend_ai_enrich(
    state: State<'_, AppState>,
    req: RecommendationRequest,
) -> Result<RecommendationBundle, String> {
    let cfg = state.config_snapshot();
    recommender::ai_enrich_recommendation(&cfg, &req)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn adopt_recommendations(
    state: State<'_, AppState>,
    input: AdoptRecommendationInput,
) -> Result<AdoptRecommendationResult, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
    recommender::adopt_recommendations(&pepin, wb.as_ref(), input).map_err(err_str)
}

#[tauri::command]
pub fn list_playbooks(state: State<'_, AppState>) -> Result<Vec<LegalPlaybook>, String> {
    let cfg = state.config_snapshot();
    recommender::load_playbooks(&cfg).map_err(err_str)
}

#[tauri::command]
pub fn upsert_playbook(
    state: State<'_, AppState>,
    playbook: LegalPlaybook,
) -> Result<Vec<LegalPlaybook>, String> {
    let cfg = state.config_snapshot();
    recommender::upsert_playbook(&cfg, playbook).map_err(err_str)
}

#[tauri::command]
pub fn delete_playbook(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<LegalPlaybook>, String> {
    let cfg = state.config_snapshot();
    recommender::delete_playbook(&cfg, &id).map_err(err_str)
}

#[tauri::command]
pub fn reset_playbooks(state: State<'_, AppState>) -> Result<Vec<LegalPlaybook>, String> {
    let cfg = state.config_snapshot();
    recommender::reset_playbooks(&cfg).map_err(err_str)
}

#[tauri::command]
pub fn pocket_get_rules(state: State<'_, AppState>) -> PocketRuleConfig {
    let cfg = state.config_snapshot();
    pocket::load_pocket_rules(&cfg)
}

#[tauri::command]
pub fn pocket_save_rules(
    state: State<'_, AppState>,
    rules: PocketRuleConfig,
) -> Result<PocketRuleConfig, String> {
    let cfg = state.config_snapshot();
    pocket::save_pocket_rules(&cfg, rules).map_err(err_str)
}

#[tauri::command]
pub async fn pocket_analyze_files(
    state: State<'_, AppState>,
    paths: Vec<String>,
    use_ai: Option<bool>,
    default_matter_code: Option<String>,
    user_note: Option<String>,
) -> Result<PocketAnalyzeResult, String> {
    let cfg = state.config_snapshot();
    pocket::analyze_pocket_files_async(
        cfg,
        paths,
        use_ai.unwrap_or(false),
        default_matter_code,
        user_note,
    )
    .await
    .map_err(err_str)
}

#[tauri::command]
pub fn pocket_preview_input(
    state: State<'_, AppState>,
    raw_text: String,
    default_matter_code: Option<String>,
) -> Result<UniversalInputPreview, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
    pocket::preview_universal_input(&pepin, wb.as_ref(), &raw_text, default_matter_code.as_deref())
        .map_err(err_str)
}

#[tauri::command]
pub async fn pocket_enrich_input_ai(
    state: State<'_, AppState>,
    raw_text: String,
    default_matter_code: Option<String>,
) -> Result<UniversalInputPreview, String> {
    let cfg = state.config_snapshot();
    pocket::enrich_universal_input_async(cfg, raw_text, default_matter_code)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn pocket_submit_input(
    state: State<'_, AppState>,
    input: UniversalSubmitInput,
) -> Result<UniversalSubmitResult, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    pocket::submit_universal_input(&pepin, &wb, input).map_err(err_str)
}

#[tauri::command]
pub fn quick_todo_list(
    state: State<'_, AppState>,
    include_done: Option<bool>,
) -> Result<Vec<QuickTodo>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::list_quick_todos(&wb, include_done.unwrap_or(false)).map_err(err_str)
}

#[tauri::command]
pub fn quick_todo_create(
    state: State<'_, AppState>,
    title: String,
    matter_code: Option<String>,
    due_date: Option<String>,
) -> Result<QuickTodo, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::create_quick_todo(
        &wb,
        &title,
        matter_code.as_deref().unwrap_or(""),
        due_date.as_deref().unwrap_or(""),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn quick_todo_toggle(
    state: State<'_, AppState>,
    id: i64,
    done: bool,
) -> Result<QuickTodo, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::toggle_quick_todo(&wb, id, done).map_err(err_str)
}

#[tauri::command]
pub fn quick_todo_delete(state: State<'_, AppState>, id: i64) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::delete_quick_todo(&wb, id).map_err(err_str)
}

#[tauri::command]
pub fn quick_todo_update(
    state: State<'_, AppState>,
    id: i64,
    title: Option<String>,
    matter_code: Option<String>,
    due_date: Option<String>,
) -> Result<QuickTodo, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::update_quick_todo(
        &wb,
        id,
        title.as_deref(),
        matter_code.as_deref(),
        due_date.as_deref(),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn pocket_execute_plan(
    state: State<'_, AppState>,
    items: Vec<PocketCommitItem>,
) -> Result<PocketCommitResult, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let rules = pocket::load_pocket_rules(&cfg);
    pocket::execute_pocket_plan_with_connections(&pepin, &wb, &rules, &items).map_err(err_str)
}

#[tauri::command]
pub fn pocket_undo_batch(
    state: State<'_, AppState>,
    batch_id: String,
) -> Result<PocketUndoResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    pocket::undo_pocket_batch(&wb, pepin.as_ref(), &batch_id).map_err(err_str)
}

#[tauri::command]
pub fn pocket_list_recent_batches(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<PocketOperationRecord>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    pocket::list_recent_operations(&wb, limit.unwrap_or(20)).map_err(err_str)
}

#[tauri::command]
pub fn pocket_save_clipboard_image(
    state: State<'_, AppState>,
    base64_data: String,
) -> Result<String, String> {
    let cfg = state.config_snapshot();
    pocket::save_clipboard_image_png(&cfg, &base64_data).map_err(err_str)
}

#[tauri::command]
pub async fn pocket_answer_query(
    state: State<'_, AppState>,
    query: String,
    default_matter_code: Option<String>,
) -> Result<QuickQueryAnswer, String> {
    let cfg = state.config_snapshot();
    pocket::answer_quick_query_async(cfg, query, default_matter_code)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn extract_tasks_from_text(
    state: State<'_, AppState>,
    text: String,
    default_matter_codes: Option<Vec<String>>,
) -> Result<Vec<pocket::ExtractedTaskDraft>, String> {
    let cfg = state.config_snapshot();
    pocket::extract_tasks_from_text(&cfg, &text, &default_matter_codes.unwrap_or_default())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn list_procedure_tracks() -> Vec<ProcedureTrackDef> {
    procedures::list_procedure_tracks()
}

#[tauri::command]
pub fn list_matter_procedure_bundles(
    state: State<'_, AppState>,
) -> Result<Vec<MatterProcedureBundle>, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
    procedures::list_all_matter_procedure_bundles(&pepin, wb.as_ref()).map_err(err_str)
}

#[tauri::command]
pub fn get_matter_procedure_bundle(
    state: State<'_, AppState>,
    matter_code: String,
) -> Result<MatterProcedureBundle, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
    procedures::get_matter_procedure_bundle(&pepin, wb.as_ref(), &matter_code).map_err(err_str)
}

#[tauri::command]
pub fn update_matter_procedure_profile(
    state: State<'_, AppState>,
    matter_code: String,
    profile: MatterProfile,
) -> Result<MatterProcedureBundle, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    procedures::update_matter_procedure_profile(&pepin, &wb, &matter_code, profile).map_err(err_str)
}

#[tauri::command]
pub fn add_matter_relation(
    state: State<'_, AppState>,
    source_code: String,
    target_code: String,
    relation_type: Option<String>,
    note: Option<String>,
) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    procedures::add_matter_relation(
        &pepin,
        &source_code,
        &target_code,
        relation_type.as_deref(),
        note.as_deref(),
    )
    .map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn remove_matter_relation(
    state: State<'_, AppState>,
    source_code: String,
    target_code: String,
) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    procedures::remove_matter_relation(&pepin, &source_code, &target_code).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub async fn parse_case_intake(
    state: State<'_, AppState>,
    raw_text: Option<String>,
    file_paths: Option<Vec<String>>,
    use_ai: Option<bool>,
) -> Result<CaseIntakeDraft, String> {
    let cfg = state.config_snapshot();
    procedures::parse_case_intake_async(
        cfg,
        raw_text.unwrap_or_default(),
        file_paths.unwrap_or_default(),
        use_ai.unwrap_or(false),
    )
    .await
    .map_err(err_str)
}

#[tauri::command]
pub fn create_case_intake(
    state: State<'_, AppState>,
    draft: CaseIntakeDraft,
) -> Result<CreateCaseIntakeResult, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let rules = pocket::load_pocket_rules(&cfg);
    procedures::create_case_intake(&pepin, &wb, &rules, draft).map_err(err_str)
}

#[tauri::command]
pub async fn agent_cancel_run(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<bool, String> {
    Ok(state.agent.cancel_run(&session_id).await)
}

#[tauri::command]
pub fn agent_export_diagnostics(state: State<'_, AppState>) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    crate::agent::runner::export_agent_diagnostics(&cfg).map_err(err_str)
}

#[tauri::command]
pub fn organizer_scan_folder(
    state: State<'_, AppState>,
    folder_path: String,
    naming_style: Option<String>,
    organize_mode: Option<String>,
) -> Result<FolderTidyPlan, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    organizer::scan_folder_tidy_plan(
        &wb,
        pepin.as_ref(),
        &cfg,
        &folder_path,
        naming_style.as_deref(),
        organize_mode.as_deref(),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn organizer_execute_plan(
    state: State<'_, AppState>,
    items: Vec<OrganizerExecuteItem>,
) -> Result<OrganizerBatchSummary, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    organizer::execute_organizer_plan(&wb, pepin.as_ref(), &items).map_err(err_str)
}

#[tauri::command]
pub fn organizer_rename_entry(
    state: State<'_, AppState>,
    entry_id: i64,
    new_file_name: String,
) -> Result<DossierEntry, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    let (entry, _) =
        organizer::physical_rename_entry(&wb, pepin.as_ref(), entry_id, &new_file_name)
            .map_err(err_str)?;
    Ok(entry)
}

#[tauri::command]
pub fn organizer_list_rules(state: State<'_, AppState>) -> Result<Vec<OrganizerRule>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::list_organizer_rules(&wb).map_err(err_str)
}

#[tauri::command]
pub fn organizer_upsert_rule(
    state: State<'_, AppState>,
    input: UpsertOrganizerRuleInput,
) -> Result<OrganizerRule, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::upsert_organizer_rule(&wb, input).map_err(err_str)
}

#[tauri::command]
pub fn organizer_delete_rule(state: State<'_, AppState>, rule_id: i64) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::delete_organizer_rule(&wb, rule_id).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn organizer_dry_run_rules(
    state: State<'_, AppState>,
    folder_path: String,
) -> Result<FolderTidyPlan, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    organizer::dry_run_rules(&wb, pepin.as_ref(), &cfg, &folder_path).map_err(err_str)
}

#[tauri::command]
pub fn organizer_run_rules(
    state: State<'_, AppState>,
    folder_path: String,
) -> Result<OrganizerBatchSummary, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    organizer::run_organizer_rules(&wb, pepin.as_ref(), &cfg, &folder_path).map_err(err_str)
}

#[tauri::command]
pub fn organizer_list_batches(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<OrganizerOperationRecord>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::list_organizer_batches(&wb, limit.unwrap_or(50)).map_err(err_str)
}

#[tauri::command]
pub fn organizer_undo_batch(
    state: State<'_, AppState>,
    batch_id: String,
) -> Result<OrganizerUndoResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::undo_organizer_batch(&wb, &batch_id).map_err(err_str)
}

#[tauri::command]
pub fn dossier_link_bilingual(
    state: State<'_, AppState>,
    zh_entry_id: i64,
    en_entry_id: i64,
) -> Result<String, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::link_bilingual_pair(&wb, zh_entry_id, en_entry_id).map_err(err_str)
}

#[tauri::command]
pub fn dossier_unlink_bilingual(
    state: State<'_, AppState>,
    entry_id: i64,
) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::unlink_bilingual_pair(&wb, entry_id).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn dossier_create_followup_task(
    state: State<'_, AppState>,
    entry_id: i64,
    task_kind: String,
    due_date: Option<String>,
) -> Result<FollowupTaskResult, String> {
    let cfg = state.config_snapshot();
    let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::create_dossier_followup_task(&pepin, &wb, entry_id, &task_kind, due_date.as_deref())
        .map_err(err_str)
}

#[tauri::command]
pub fn sync_target_list(state: State<'_, AppState>) -> Result<Vec<DossierSyncTarget>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::list_sync_targets(&wb).map_err(err_str)
}

#[tauri::command]
pub fn sync_target_upsert(
    state: State<'_, AppState>,
    input: UpsertSyncTargetInput,
) -> Result<DossierSyncTarget, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::upsert_sync_target(&wb, input).map_err(err_str)
}

#[tauri::command]
pub fn sync_target_delete(state: State<'_, AppState>, target_id: i64) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::delete_sync_target(&wb, target_id).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn sync_target_preview(
    state: State<'_, AppState>,
    target_id: i64,
) -> Result<SyncPreviewResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    organizer::preview_sync_target(&wb, target_id).map_err(err_str)
}

#[tauri::command]
pub fn sync_target_execute(
    state: State<'_, AppState>,
    target_id: i64,
    push_missing: Option<bool>,
    push_outdated: Option<bool>,
    pull_extra: Option<bool>,
) -> Result<SyncExecuteResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    organizer::execute_sync_target(
        &wb,
        pepin.as_ref(),
        &cfg,
        target_id,
        push_missing.unwrap_or(true),
        push_outdated.unwrap_or(true),
        pull_extra.unwrap_or(false),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn list_calendar_marks(
    from_date: String,
    to_date: String,
) -> Result<Vec<CalendarDayMark>, String> {
    deadlines::list_calendar_marks(&from_date, &to_date)
}

#[tauri::command]
pub fn preview_workflow(
    state: State<'_, AppState>,
    template_code: String,
    anchor_date: String,
) -> Result<WorkflowPreviewResult, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::preview_workflow(&conn, &template_code, &anchor_date).map_err(err_str)
}

#[tauri::command]
pub fn apply_workflow_selected(
    state: State<'_, AppState>,
    template_code: String,
    matter_code: String,
    anchor_date: String,
    selected_keys: Option<Vec<String>>,
) -> Result<Vec<NodeItem>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::apply_workflow_selected(
        &conn,
        db::today_date(),
        &template_code,
        &matter_code,
        &anchor_date,
        selected_keys.as_deref(),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn upsert_workflow_template(
    state: State<'_, AppState>,
    input: UpsertWorkflowInput,
) -> Result<WorkflowTemplate, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::upsert_workflow_template(&conn, input).map_err(err_str)
}

#[tauri::command]
pub fn delete_workflow_template(state: State<'_, AppState>, id: i64) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::delete_workflow_template(&conn, id).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn reset_builtin_workflows(
    state: State<'_, AppState>,
) -> Result<Vec<WorkflowTemplate>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::reset_builtin_workflows(&conn).map_err(err_str)
}

#[tauri::command]
pub fn promote_event_to_node(
    state: State<'_, AppState>,
    event_id: i64,
    due_date: Option<String>,
    node_kind: Option<String>,
) -> Result<NodeItem, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::promote_event_to_node(&conn, db::today_date(), event_id, due_date, node_kind)
        .map_err(err_str)
}

#[tauri::command]
pub fn update_event_importance(
    state: State<'_, AppState>,
    event_id: i64,
    importance: String,
) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::update_event_importance(&conn, event_id, &importance).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn delete_event(state: State<'_, AppState>, event_id: i64) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::delete_event(&conn, event_id).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn export_matter_chronicle(
    state: State<'_, AppState>,
    matter_code: String,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    reports::export_matter_chronicle(&cfg, &conn, db::today_date(), &matter_code).map_err(err_str)
}

#[tauri::command]
pub fn list_contacts(
    state: State<'_, AppState>,
    matter_code: Option<String>,
) -> Result<Vec<ContactRecord>, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::list_contacts(&conn, matter_code.as_deref()).map_err(err_str)
}

#[tauri::command]
pub fn upsert_contact(
    state: State<'_, AppState>,
    input: UpsertContactInput,
) -> Result<ContactRecord, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::upsert_contact(&conn, input).map_err(err_str)
}

#[tauri::command]
pub fn delete_contact(state: State<'_, AppState>, id: i64) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
    db::delete_contact(&conn, id).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn saved_view_list(
    state: State<'_, AppState>,
    scope: String,
) -> Result<Vec<WorkspaceSavedView>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::list_workspace_saved_views(&wb, &scope).map_err(err_str)
}

#[tauri::command]
pub fn saved_view_upsert(
    state: State<'_, AppState>,
    id: Option<i64>,
    scope: String,
    name: String,
    state_json: String,
    pinned: Option<bool>,
) -> Result<WorkspaceSavedView, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::upsert_workspace_saved_view(&wb, id, &scope, &name, &state_json, pinned)
        .map_err(err_str)
}

#[tauri::command]
pub fn saved_view_delete(state: State<'_, AppState>, id: i64) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::delete_workspace_saved_view(&wb, id).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn node_dep_list(
    state: State<'_, AppState>,
    matter_code: Option<String>,
) -> Result<Vec<NodeDependency>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    workbench_db::list_node_dependencies(&wb, pepin.as_ref(), matter_code.as_deref())
        .map_err(err_str)
}

#[tauri::command]
pub fn node_dep_add(
    state: State<'_, AppState>,
    from_node_code: String,
    to_node_code: String,
) -> Result<NodeDependency, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::add_node_dependency(&wb, &from_node_code, &to_node_code).map_err(err_str)
}

#[tauri::command]
pub fn node_dep_remove(
    state: State<'_, AppState>,
    from_node_code: String,
    to_node_code: String,
) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::remove_node_dependency(&wb, &from_node_code, &to_node_code).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn node_link_dossier_list(
    state: State<'_, AppState>,
    node_code: Option<String>,
    dossier_entry_id: Option<i64>,
) -> Result<Vec<NodeDossierLinkItem>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::list_node_dossier_links(&wb, node_code.as_deref(), dossier_entry_id)
        .map_err(err_str)
}

#[tauri::command]
pub fn node_link_dossier_add(
    state: State<'_, AppState>,
    node_code: String,
    dossier_entry_id: i64,
    role: Option<String>,
    note: Option<String>,
) -> Result<NodeDossierLinkItem, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::add_node_dossier_link(
        &wb,
        &node_code,
        dossier_entry_id,
        role.as_deref(),
        note.as_deref(),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn node_link_dossier_remove(
    state: State<'_, AppState>,
    node_code: String,
    dossier_entry_id: i64,
) -> Result<bool, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    workbench_db::remove_node_dossier_link(&wb, &node_code, dossier_entry_id).map_err(err_str)?;
    Ok(true)
}

#[tauri::command]
pub fn dossier_list_collection_items(
    state: State<'_, AppState>,
    collection_id: i64,
) -> Result<Vec<EvidenceCollectionItem>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let _ = dossier::recompute_collection_page_ranges(&wb, collection_id);
    dossier::list_collection_items_detailed(&wb, collection_id).map_err(err_str)
}

#[tauri::command]
pub fn dossier_update_collection_item(
    state: State<'_, AppState>,
    collection_id: i64,
    entry_id: i64,
    patch: UpdateCollectionItemInput,
) -> Result<Vec<EvidenceCollectionItem>, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    dossier::update_collection_item_meta(&wb, collection_id, entry_id, patch).map_err(err_str)
}

#[tauri::command]
pub fn dossier_export_evidence_docx(
    state: State<'_, AppState>,
    collection_id: i64,
    custom_title: Option<String>,
) -> Result<ExportResult, String> {
    let cfg = state.config_snapshot();
    let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
    let pepin = db::open_conn(&cfg.db_path).ok();
    let (path, bytes) = dossier::export_collection_evidence_docx(
        &wb,
        pepin.as_ref(),
        &cfg,
        collection_id,
        custom_title.as_deref(),
    )
    .map_err(err_str)?;
    Ok(ExportResult {
        path,
        format: "docx".into(),
        bytes,
    })
}

#[tauri::command]
pub async fn dossier_enrich_evidence_ai(
    state: State<'_, AppState>,
    input: DossierEvidenceAiInput,
) -> Result<DossierEvidenceAiPreview, String> {
    let cfg = state.config_snapshot();
    dossier::enrich_evidence_ai(cfg, input)
        .await
        .map_err(err_str)
}

// ─── WebDAV Cross-Device Sync & Cloud Dossier Follower ───

#[tauri::command]
pub fn webdav_get_status(state: State<'_, AppState>) -> WebDavConfigStatus {
    let cfg = state.config_snapshot();
    webdav_sync::get_webdav_status(&cfg)
}

#[tauri::command]
pub fn webdav_save_config(
    state: State<'_, AppState>,
    input: SaveWebDavConfigInput,
) -> Result<WebDavConfigStatus, String> {
    let cfg = state.config_snapshot();
    webdav_sync::save_webdav_config(&cfg, input).map_err(err_str)
}

#[tauri::command]
pub async fn webdav_test_connection(state: State<'_, AppState>) -> Result<WebDavTestResult, String> {
    let cfg = state.config_snapshot();
    webdav_sync::webdav_test_connection(&cfg).await.map_err(err_str)
}

#[tauri::command]
pub async fn webdav_sync_push(state: State<'_, AppState>) -> Result<WebDavSyncResult, String> {
    let cfg = state.config_snapshot();
    webdav_sync::webdav_sync_push(&cfg).await.map_err(err_str)
}

#[tauri::command]
pub async fn webdav_sync_pull(state: State<'_, AppState>) -> Result<WebDavSyncResult, String> {
    let cfg = state.config_snapshot();
    webdav_sync::webdav_sync_pull(&cfg).await.map_err(err_str)
}

#[tauri::command]
pub fn dossier_configure_cloud_root(
    state: State<'_, AppState>,
    root_id: i64,
    sync_key: String,
    cloud_provider: String,
    local_path_override: Option<String>,
) -> Result<DossierRoot, String> {
    let cfg = state.config_snapshot();
    webdav_sync::configure_cloud_root(
        &cfg,
        root_id,
        &sync_key,
        &cloud_provider,
        local_path_override.as_deref(),
    )
    .map_err(err_str)
}

#[tauri::command]
pub async fn dossier_audit_cloud_sync(
    state: State<'_, AppState>,
    root_id: Option<i64>,
) -> Result<CloudAuditSummary, String> {
    let cfg = state.config_snapshot();
    tokio::task::spawn_blocking(move || webdav_sync::audit_cloud_dossier_sync(&cfg, root_id))
        .await
        .map_err(err_str)?
        .map_err(err_str)
}

#[tauri::command]
pub fn dossier_list_sync_changes(
    state: State<'_, AppState>,
    root_id: Option<i64>,
    include_acknowledged: Option<bool>,
    limit: Option<usize>,
) -> Result<Vec<DossierSyncChange>, String> {
    let cfg = state.config_snapshot();
    webdav_sync::list_sync_changes(
        &cfg,
        root_id,
        include_acknowledged.unwrap_or(false),
        limit.unwrap_or(100),
    )
    .map_err(err_str)
}

#[tauri::command]
pub fn dossier_ack_sync_changes(
    state: State<'_, AppState>,
    ids: Option<Vec<i64>>,
    root_id: Option<i64>,
) -> Result<usize, String> {
    let cfg = state.config_snapshot();
    webdav_sync::ack_sync_changes(&cfg, ids, root_id).map_err(err_str)
}

#[tauri::command]
pub fn app_get_update_config(state: State<'_, AppState>) -> Result<UpdaterConfig, String> {
    let cfg = state.config_snapshot();
    Ok(updater::load_updater_config(&cfg))
}

#[tauri::command]
pub fn app_save_update_config(
    state: State<'_, AppState>,
    input: SaveUpdaterConfigInput,
) -> Result<UpdaterConfig, String> {
    let cfg = state.config_snapshot();
    updater::save_updater_config(&cfg, input).map_err(err_str)
}

#[tauri::command]
pub async fn app_check_update(state: State<'_, AppState>) -> Result<AppUpdateStatus, String> {
    let cfg = state.config_snapshot();
    updater::check_for_update(&cfg).await.map_err(err_str)
}

#[tauri::command]
pub async fn app_install_update(
    app: AppHandle,
    state: State<'_, AppState>,
    auto_relaunch: Option<bool>,
) -> Result<AppUpdateInstallResult, String> {
    let cfg = state.config_snapshot();
    let app_emit = app.clone();
    let (mut result, supports_relaunch) = updater::install_update(&cfg, move |ev| {
        let _ = app_emit.emit("app:update-progress", &ev);
    })
    .await
    .map_err(|e| {
        let _ = app.emit(
            "app:update-progress",
            UpdateProgressEvent {
                stage: "error".into(),
                downloaded_bytes: 0,
                total_bytes: 0,
                percent: 0,
                message: e.to_string(),
            },
        );
        err_str(e)
    })?;
    let will_relaunch = supports_relaunch && auto_relaunch.unwrap_or(true);
    result.will_relaunch = will_relaunch;
    if will_relaunch {
        let target_path = result.target_path.clone();
        let mode = updater::detect_install_target().install_mode;
        let _ = app.emit(
            "app:update-progress",
            UpdateProgressEvent {
                stage: "relaunching".into(),
                downloaded_bytes: 0,
                total_bytes: 0,
                percent: 100,
                message: "正在重启应用以加载新版本…".into(),
            },
        );
        let app_exit = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(450)).await;
            updater::spawn_detached_relaunch(&mode, &target_path);
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            app_exit.exit(0);
        });
    }
    Ok(result)
}
