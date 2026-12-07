use casy_next_lib::agent::sessions::{self, SessionMessage};
use casy_next_lib::bridges;
use casy_next_lib::commands::AppState;
use casy_next_lib::config::{self, AppConfig};
use casy_next_lib::dadaduck::browser_fallback::{self, FallbackManager};
use casy_next_lib::dadaduck::models::{
    AndroidStorageMode, AppSettings, LawyerProfile, LegacyExportInput, RenameTemplate, SubdirMode,
};
use casy_next_lib::dadaduck::queue::{ProgressSink, QueueManager};
use casy_next_lib::dadaduck::{
    self, ingest_item_with_connections, match_text_to_matter, renamer, store, ImportTaskDocsResult,
};
use casy_next_lib::db;
use casy_next_lib::deadlines;
use casy_next_lib::dossier;
use casy_next_lib::feishu;
use casy_next_lib::models::*;
use casy_next_lib::organizer::{
    self, OrganizerExecuteItem, UpsertOrganizerRuleInput, UpsertSyncTargetInput,
};
use casy_next_lib::pocket::{
    self, EventAiDraftInput, JournalDraftAiInput, PocketCommitItem, PocketRuleConfig,
    StageSummaryAiInput, UniversalSubmitInput,
};
use casy_next_lib::procedures::{self, CaseIntakeDraft, MatterProfile};
use casy_next_lib::recommender::{
    self, AdoptRecommendationInput, LegalPlaybook, RecommendationRequest,
};
use casy_next_lib::reports::{self, ProfessionalReportRequest};
use casy_next_lib::sandbox;
use casy_next_lib::updater::{self, SaveUpdaterConfigInput};
use casy_next_lib::webdav_sync::{self, SaveWebDavConfigInput};
use casy_next_lib::workbench_db::{self, RecordFocusInput};
use chrono::NaiveDate;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

#[derive(Clone)]
struct HeadlessProgressSink;

impl ProgressSink for HeadlessProgressSink {
    fn on_queue_updated(&self, _snapshot: casy_next_lib::dadaduck::models::QueueSnapshot) {}
    fn on_file_progress(&self, _progress: casy_next_lib::dadaduck::models::FileProgress) {}
}

struct BridgeContext {
    app_state: AppState,
    dd_queue: QueueManager,
    dd_fallback: FallbackManager,
}

fn arg_val<'a>(args: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    args.get(camel)
        .filter(|v| !v.is_null())
        .or_else(|| args.get(snake).filter(|v| !v.is_null()))
}

fn req_str(args: &Value, camel: &str, snake: &str) -> Result<String, String> {
    arg_val(args, camel, snake)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("缺少必需参数: {camel}"))
}

fn opt_str(args: &Value, camel: &str, snake: &str) -> Option<String> {
    arg_val(args, camel, snake)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn opt_bool(args: &Value, camel: &str, snake: &str) -> Option<bool> {
    arg_val(args, camel, snake).and_then(|v| v.as_bool())
}

fn opt_i64(args: &Value, camel: &str, snake: &str) -> Option<i64> {
    arg_val(args, camel, snake).and_then(|v| v.as_i64())
}

fn opt_u64(args: &Value, camel: &str, snake: &str) -> Option<u64> {
    arg_val(args, camel, snake).and_then(|v| v.as_u64())
}

fn req_typed<T: DeserializeOwned>(args: &Value, camel: &str, snake: &str) -> Result<T, String> {
    let val = arg_val(args, camel, snake)
        .ok_or_else(|| format!("缺少必需对象参数: {camel}"))?
        .clone();
    serde_json::from_value(val).map_err(|e| format!("参数 {camel} 解析失败: {e}"))
}

fn opt_typed<T: DeserializeOwned>(args: &Value, camel: &str, snake: &str) -> Result<Option<T>, String> {
    match arg_val(args, camel, snake) {
        None => Ok(None),
        Some(v) => serde_json::from_value(v.clone())
            .map(Some)
            .map_err(|e| format!("参数 {camel} 解析失败: {e}")),
    }
}

fn parse_target_date(date_str: Option<String>) -> NaiveDate {
    date_str
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .unwrap_or_else(db::today_date)
}

fn to_json<T: serde::Serialize>(val: T) -> Result<Value, String> {
    serde_json::to_value(val).map_err(|e| e.to_string())
}

fn err_str(e: impl ToString) -> String {
    e.to_string()
}

fn build_sandbox_agent_reply(cfg: &AppConfig, message: &str, matter_ctx: Option<&str>) -> String {
    let pepin = match db::open_conn(&cfg.db_path) {
        Ok(c) => c,
        Err(e) => return format!("沙盒数据库读取失败：{e}"),
    };
    let today = db::today_date();
    let dash = db::get_dashboard(&pepin, today).ok();
    let matters = db::list_matters(&pepin, today, None, None, false).unwrap_or_default();

    let mut lines = Vec::new();
    lines.push("### 沙盒协作助手（本地离线响应）".to_string());
    if let Some(mc) = matter_ctx.filter(|s| !s.trim().is_empty()) {
        if let Some(m) = matters.iter().find(|x| x.matter_code == mc) {
            lines.push(format!(
                "- 当前聚焦案件：**{} · {}**（{} / {}）",
                m.matter_code, m.title, m.case_type, m.forum
            ));
            lines.push(format!("- 当前阶段：{}", m.stage_summary));
        }
    }
    if let Some(d) = dash {
        lines.push(format!(
            "- 台账概览：共 **{}** 件活跃案件（未结节点 **{}** 项），已超期 **{}** 项，近14日节点 **{}** 项，待人工核对 **{}** 项。",
            d.kpis.active_matters_count,
            d.kpis.open_nodes_count,
            d.kpis.overdue_count,
            d.kpis.near_14d_count,
            d.kpis.needs_review_count
        ));
        if !d.urgent_nodes.is_empty() {
            lines.push("- 近期优先关注节点：".to_string());
            for n in d.urgent_nodes.iter().take(3) {
                lines.push(format!(
                    "  * `[{}]` {}（{} · 截止 `{}`）",
                    n.matter_code, n.title, n.status, n.due_date
                ));
            }
        }
    }
    lines.push("```text".to_string());
    lines.push(format!("指令摘要：{message}"));
    lines.push("安全隔离：当前处于演练模式，已停用远端飞书与生产库写入。".to_string());
    lines.push("```".to_string());
    lines.join("\n")
}

async fn dispatch_rpc(cmd: &str, args: Value, ctx: &Arc<BridgeContext>) -> Result<Value, String> {
    let state = &ctx.app_state;
    let dd_queue = &ctx.dd_queue;
    let dd_fallback = &ctx.dd_fallback;
    let cfg = state.config_snapshot();

    match cmd {
        // ─── Config & Sandbox ───
        "get_config_status" => to_json(cfg.public_status()),
        "ai_get_config_status" => to_json(config::get_ai_config_status(&cfg)),
        "ai_save_config" => {
            let input: config::SaveAiConfigInput = req_typed(&args, "input", "input")?;
            let saved = config::save_ai_config(&cfg, input).map_err(err_str)?;
            let _ = state.reload_config();
            to_json(saved)
        }
        "ai_test_connection" => {
            let input: Option<config::SaveAiConfigInput> = opt_typed(&args, "input", "input")?;
            to_json(config::test_ai_connection(&cfg, input).await)
        }
        "federation_get_status" => to_json(config::get_federation_config_status(&cfg)),
        "federation_save_config" => {
            let input: config::SaveFederationConfigInput = req_typed(&args, "input", "input")?;
            let saved = config::save_federation_config(&cfg, input).map_err(err_str)?;
            let _ = state.reload_config();
            to_json(saved)
        }
        "federation_test_connection" => {
            let input: Option<config::SaveFederationConfigInput> = opt_typed(&args, "input", "input")?;
            let mut probe_cfg = cfg.clone();
            if let Some(ov) = input {
                if !ov.mode.trim().is_empty() {
                    probe_cfg.federation_mode = config::normalize_federation_mode(&ov.mode);
                }
                if !ov.local_maiia_url.trim().is_empty() {
                    probe_cfg.local_maiia_url = ov.local_maiia_url.trim().trim_end_matches('/').to_string();
                }
                if !ov.local_myna_url.trim().is_empty() {
                    probe_cfg.local_myna_url = ov.local_myna_url.trim().trim_end_matches('/').to_string();
                }
                if !ov.external_port.trim().is_empty() {
                    probe_cfg.external_port = config::normalize_external_port(&ov.external_port);
                }
                if !ov.remote_maiia_url.trim().is_empty() {
                    probe_cfg.remote_maiia_url = ov.remote_maiia_url.trim().trim_end_matches('/').to_string();
                }
                if !ov.remote_myna_url.trim().is_empty() {
                    probe_cfg.remote_myna_url = ov.remote_myna_url.trim().trim_end_matches('/').to_string();
                }
                if !ov.tenant.trim().is_empty() {
                    probe_cfg.maiia_tenant = ov.tenant.trim().to_string();
                }
                if ov.clear_auth_token.unwrap_or(false) {
                    probe_cfg.federation_token.clear();
                    probe_cfg.myna_api_token.clear();
                } else if let Some(tok) = ov.auth_token.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    probe_cfg.federation_token = tok.to_string();
                    probe_cfg.myna_api_token = tok.to_string();
                }
            }
            to_json(bridges::test_federation_connection(&probe_cfg).await)
        }
        "federation_login" => {
            let input: config::FederationLoginInput = req_typed(&args, "input", "input")?;
            let saved = bridges::federation_login_and_save(&cfg, input).await.map_err(err_str)?;
            let _ = state.reload_config();
            to_json(saved)
        }
        "check_ecosystem_health" => to_json(bridges::check_health(&cfg).await),
        "get_sandbox_status" => to_json(sandbox::get_sandbox_status(&cfg).map_err(err_str)?),
        "set_sandbox_mode" => {
            let enabled = opt_bool(&args, "enabled", "enabled").unwrap_or(true);
            if let Ok(env_val) = std::env::var("CASY_SANDBOX_MODE") {
                let lower = env_val.trim().to_ascii_lowercase();
                if !enabled && matches!(lower.as_str(), "1" | "true" | "yes" | "on") {
                    return Err("当前 dev_bridge 强制锁定在沙盒隔离模式，无法切回正式库".into());
                }
            }
            config::set_sandbox_enabled_flag(enabled).map_err(err_str)?;
            let next_cfg = state.reload_config();
            to_json(sandbox::get_sandbox_status(&next_cfg).map_err(err_str)?)
        }
        "seed_sandbox_demo_data" => to_json(sandbox::seed_sandbox_demo_data(&cfg).map_err(err_str)?),
        "seed_sandbox_mega_dossier" => {
            let count = opt_u64(&args, "count", "count").map(|v| v as usize);
            to_json(sandbox::seed_sandbox_mega_dossier(&cfg, count).map_err(err_str)?)
        }
        "clear_sandbox_data" => to_json(sandbox::clear_sandbox_data(&cfg).map_err(err_str)?),

        // ─── CorePepin Dashboard / Matters / Nodes / Events ───
        "get_dashboard" => {
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::get_dashboard(&conn, db::today_date()).map_err(err_str)?)
        }
        "list_matters" => {
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let cg = opt_str(&args, "clientGroup", "client_group");
            let search = opt_str(&args, "search", "search");
            let inc = opt_bool(&args, "includeArchived", "include_archived").unwrap_or(false);
            to_json(
                db::list_matters(&conn, db::today_date(), cg.as_deref(), search.as_deref(), inc)
                    .map_err(err_str)?,
            )
        }
        "get_matter_detail" => {
            let mc = req_str(&args, "matterCode", "matter_code")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::get_matter_detail(&conn, db::today_date(), &mc).map_err(err_str)?)
        }
        "update_matter" => {
            let mc = req_str(&args, "matterCode", "matter_code")?;
            let patch: UpdateMatterInput = req_typed(&args, "patch", "patch")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::update_matter(&conn, db::today_date(), &mc, patch).map_err(err_str)?)
        }
        "list_nodes" => {
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let mc = opt_str(&args, "matterCode", "matter_code");
            let cg = opt_str(&args, "clientGroup", "client_group");
            let st = opt_str(&args, "status", "status");
            let oo = opt_bool(&args, "onlyOpen", "only_open").unwrap_or(false);
            let onr = opt_bool(&args, "onlyNeedsReview", "only_needs_review").unwrap_or(false);
            let search = opt_str(&args, "search", "search");
            to_json(
                db::list_nodes(
                    &conn,
                    db::today_date(),
                    mc.as_deref(),
                    cg.as_deref(),
                    st.as_deref(),
                    oo,
                    onr,
                    search.as_deref(),
                )
                .map_err(err_str)?,
            )
        }
        "create_node" => {
            let input: CreateNodeInput = req_typed(&args, "input", "input")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::create_node(&conn, db::today_date(), input).map_err(err_str)?)
        }
        "create_nodes_batch" => {
            let input: CreateNodeBatchInput = req_typed(&args, "input", "input")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::create_nodes_batch(&conn, db::today_date(), input).map_err(err_str)?)
        }
        "update_node" => {
            let nc = req_str(&args, "nodeCode", "node_code")?;
            let patch: UpdateNodeInput = req_typed(&args, "patch", "patch")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::update_node(&conn, db::today_date(), &nc, patch).map_err(err_str)?)
        }
        "batch_update_nodes" => {
            let input: BatchUpdateNodesInput = req_typed(&args, "input", "input")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::batch_update_nodes(&conn, db::today_date(), input).map_err(err_str)?)
        }
        "complete_nodes" => {
            let node_codes: Vec<String> = req_typed(&args, "nodeCodes", "node_codes")?;
            let note = opt_str(&args, "note", "note");
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(
                db::complete_nodes(&conn, db::today_date(), &node_codes, note.as_deref())
                    .map_err(err_str)?,
            )
        }
        "delete_nodes" => {
            let node_codes: Vec<String> = req_typed(&args, "nodeCodes", "node_codes")?;
            bridges::delete_nodes_with_sync(&cfg, &node_codes)
                .await
                .map_err(err_str)
        }
        "list_events" => {
            let mc = opt_str(&args, "matterCode", "matter_code");
            let limit = opt_i64(&args, "limit", "limit").unwrap_or(50);
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::list_events(&conn, mc.as_deref(), limit).map_err(err_str)?)
        }
        "create_event" => {
            let input: CreateEventInput = req_typed(&args, "input", "input")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::create_event(&conn, db::today_date(), input).map_err(err_str)?)
        }
        "update_event" => {
            let event_id = opt_i64(&args, "eventId", "event_id")
                .ok_or_else(|| "缺少 eventId".to_string())?;
            let patch: UpdateEventInput = req_typed(&args, "patch", "patch")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::update_event(&conn, event_id, patch).map_err(err_str)?)
        }
        "enrich_event_draft_ai" => {
            let input: EventAiDraftInput = req_typed(&args, "input", "input")?;
            to_json(
                pocket::enrich_event_draft_ai(cfg, input)
                    .await
                    .map_err(err_str)?,
            )
        }
        "enrich_stage_summary_ai" => {
            let input: StageSummaryAiInput = req_typed(&args, "input", "input")?;
            to_json(
                pocket::enrich_stage_summary_ai(cfg, input)
                    .await
                    .map_err(err_str)?,
            )
        }
        "enrich_journal_draft_ai" => {
            let input: JournalDraftAiInput = req_typed(&args, "input", "input")?;
            to_json(
                pocket::enrich_journal_draft_ai(cfg, input)
                    .await
                    .map_err(err_str)?,
            )
        }
        "list_files" => {
            let mc = opt_str(&args, "matterCode", "matter_code");
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::list_files(&conn, mc.as_deref()).map_err(err_str)?)
        }
        "list_workflows" => {
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::list_workflows(&conn).map_err(err_str)?)
        }
        "apply_workflow" => {
            let tc = req_str(&args, "templateCode", "template_code")?;
            let mc = req_str(&args, "matterCode", "matter_code")?;
            let anchor = req_str(&args, "anchorDate", "anchor_date")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(
                db::apply_workflow(&conn, db::today_date(), &tc, &mc, &anchor).map_err(err_str)?,
            )
        }

        // ─── Deadlines & Reports ───
        "list_deadline_rules" => to_json(deadlines::list_statutory_rules()),
        "calculate_deadline" => {
            let rule_id = req_str(&args, "ruleId", "rule_id")?;
            let base_date = req_str(&args, "baseDate", "base_date")?;
            let custom = opt_u64(&args, "customAmount", "custom_amount").map(|n| n as u32);
            to_json(deadlines::calculate_deadline(&rule_id, &base_date, custom).map_err(err_str)?)
        }
        "get_daily_brief" => {
            let d = parse_target_date(opt_str(&args, "date", "date"));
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
            to_json(brief)
        }
        "get_weekly_summary" => {
            let d = parse_target_date(opt_str(&args, "date", "date"));
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(reports::generate_weekly_summary(&conn, d).map_err(err_str)?)
        }
        "polish_report" => {
            let md = req_str(&args, "markdown", "markdown")?;
            let kind = req_str(&args, "kind", "kind")?;
            let model = opt_str(&args, "model", "model");
            let out = reports::polish_report_narrative(&cfg, &md, &kind, model.as_deref())
                .await
                .map_err(err_str)?;
            to_json(out)
        }
        "export_report" => {
            let kind = req_str(&args, "kind", "kind")?;
            let format = req_str(&args, "format", "format")?;
            let style_id = req_str(&args, "styleId", "style_id")?;
            let date = req_str(&args, "date", "date")?;
            let polished = opt_str(&args, "polishedNarrative", "polished_narrative");
            let res = tokio::task::spawn_blocking(move || {
                reports::export_report_to_disk(
                    &cfg,
                    &kind,
                    &format,
                    &style_id,
                    &date,
                    polished.as_deref(),
                )
            })
            .await
            .map_err(err_str)?
            .map_err(err_str)?;
            to_json(res)
        }
        "preview_professional_report" => {
            let req: ProfessionalReportRequest = req_typed(&args, "req", "req")?;
            let res =
                tokio::task::spawn_blocking(move || reports::build_professional_report_html(&cfg, &req))
                    .await
                    .map_err(err_str)?
                    .map_err(err_str)?;
            to_json(res)
        }
        "export_professional_report" => {
            let req: ProfessionalReportRequest = req_typed(&args, "req", "req")?;
            let format = req_str(&args, "format", "format")?;
            let res = tokio::task::spawn_blocking(move || {
                reports::export_professional_report(&cfg, &req, &format)
            })
            .await
            .map_err(err_str)?
            .map_err(err_str)?;
            to_json(res)
        }
        "save_report_png" => {
            let filename = req_str(&args, "filename", "filename")?;
            let b64 = req_str(&args, "base64Png", "base64_png")?;
            to_json(reports::save_report_png_to_disk(&cfg, &filename, &b64).map_err(err_str)?)
        }
        "generate_personal_brief" => {
            let kind = req_str(&args, "kind", "kind")?;
            let d = parse_target_date(opt_str(&args, "date", "date"));
            to_json(reports::generate_personal_brief(&cfg, &kind, d).map_err(err_str)?)
        }
        "export_html_snapshot_to_pdf" => {
            let file_stem = req_str(&args, "fileStem", "file_stem")?;
            let html = req_str(&args, "html", "html")?;
            let layout = opt_str(&args, "layout", "layout");
            let res = tokio::task::spawn_blocking(move || {
                reports::export_html_snapshot_to_pdf(&cfg, &file_stem, &html, layout.as_deref())
            })
            .await
            .map_err(err_str)?
            .map_err(err_str)?;
            to_json(res)
        }
        "export_html_snapshot_to_png" => {
            let file_stem = req_str(&args, "fileStem", "file_stem")?;
            let html = req_str(&args, "html", "html")?;
            let viewport_width = opt_u64(&args, "viewportWidth", "viewport_width")
                .map(|v| v as u32);
            let res = tokio::task::spawn_blocking(move || {
                reports::export_html_snapshot_to_png(&cfg, &file_stem, &html, viewport_width)
            })
            .await
            .map_err(err_str)?
            .map_err(err_str)?;
            to_json(res)
        }
        "hydrate_keepsake_html_cmd" => {
            let html = req_str(&args, "html", "html")?;
            Ok(Value::String(reports::hydrate_keepsake_html(&html)))
        }
        "export_html_snapshot_to_html" => {
            let file_stem = req_str(&args, "fileStem", "file_stem")?;
            let html = req_str(&args, "html", "html")?;
            to_json(reports::export_html_snapshot_to_html(&cfg, &file_stem, &html).map_err(err_str)?)
        }

        // ─── Rhythm & Focus ───
        "get_today_rhythm" => {
            let d = parse_target_date(opt_str(&args, "date", "date"));
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(workbench_db::get_today_rhythm(&wb, &pepin, d).map_err(err_str)?)
        }
        "toggle_daily_pin" => {
            let nc = req_str(&args, "nodeCode", "node_code")?;
            let d = parse_target_date(opt_str(&args, "date", "date"));
            let ymd = d.format("%Y-%m-%d").to_string();
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(workbench_db::toggle_daily_pin(&wb, &pepin, &ymd, &nc).map_err(err_str)?)
        }
        "auto_recommend_top3" => {
            let d = parse_target_date(opt_str(&args, "date", "date"));
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            workbench_db::auto_recommend_top3(&wb, &pepin, d).map_err(err_str)?;
            to_json(workbench_db::get_today_rhythm(&wb, &pepin, d).map_err(err_str)?)
        }
        "record_focus_session" => {
            let input: RecordFocusInput = req_typed(&args, "input", "input")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(
                workbench_db::record_focus_session(&wb, &pepin, db::today_date(), input)
                    .map_err(err_str)?,
            )
        }
        "save_journal_note" => {
            let kind = req_str(&args, "kind", "kind")?;
            let date_key = req_str(&args, "dateKey", "date_key")?;
            let mood = req_str(&args, "mood", "mood")?;
            let note_text = req_str(&args, "noteText", "note_text")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                workbench_db::save_journal_note(&wb, &kind, &date_key, &mood, &note_text)
                    .map_err(err_str)?,
            )
        }
        "load_journal_note" => {
            let kind = req_str(&args, "kind", "kind")?;
            let date_key = req_str(&args, "dateKey", "date_key")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(workbench_db::load_journal_note(&wb, &kind, &date_key).map_err(err_str)?)
        }

        // ─── Dossier Library ───
        "dossier_sync" => to_json(dossier::sync_all_dossier_sources(&cfg).map_err(err_str)?),
        "dossier_summary" => {
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::get_dossier_summary(&wb).map_err(err_str)?)
        }
        "dossier_list" => {
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let mc = opt_str(&args, "matterCode", "matter_code");
            let sf = opt_str(&args, "stageFolder", "stage_folder");
            let pr = opt_str(&args, "partyRole", "party_role");
            let sv = opt_str(&args, "smartView", "smart_view");
            let search = opt_str(&args, "search", "search");
            let sb = opt_str(&args, "sortBy", "sort_by");
            let limit = opt_u64(&args, "limit", "limit").map(|v| v as usize);
            let mut list = dossier::list_dossier_entries(
                &wb,
                mc.as_deref(),
                sf.as_deref(),
                pr.as_deref(),
                sv.as_deref(),
                search.as_deref(),
                sb.as_deref(),
            )
            .map_err(err_str)?;
            if let Some(lim) = limit {
                list.truncate(lim);
            }
            to_json(list)
        }
        "dossier_inspect" => {
            let full_path = req_str(&args, "fullPath", "full_path")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
            to_json(dossier::inspect_file_content(wb.as_ref(), &full_path).map_err(err_str)?)
        }
        "dossier_update" => {
            let entry_id = opt_i64(&args, "entryId", "entry_id")
                .ok_or_else(|| "缺少 entryId".to_string())?;
            let patch: dossier::UpdateDossierInput = req_typed(&args, "patch", "patch")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                dossier::update_dossier_entry(&wb, pepin.as_ref(), entry_id, patch)
                    .map_err(err_str)?,
            )
        }
        "dossier_add_root" => {
            let label = req_str(&args, "label", "label")?;
            let root_path = req_str(&args, "rootPath", "root_path")?;
            let dmc = opt_str(&args, "defaultMatterCode", "default_matter_code");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let root = dossier::add_dossier_root(&wb, &label, &root_path, dmc.as_deref().unwrap_or(""))
                .map_err(err_str)?;
            let _ = dossier::sync_all_dossier_sources(&cfg);
            to_json(root)
        }
        "dossier_remove_root" => {
            let root_id = opt_i64(&args, "rootId", "root_id")
                .ok_or_else(|| "缺少 rootId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            dossier::remove_dossier_root(&wb, root_id).map_err(err_str)?;
            Ok(Value::Null)
        }
        "dossier_register_files" => {
            let paths: Vec<String> = req_typed(&args, "paths", "paths")?;
            let mc = opt_str(&args, "matterCode", "matter_code");
            let sf = opt_str(&args, "stageFolder", "stage_folder");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                dossier::register_external_files(
                    &wb,
                    pepin.as_ref(),
                    &paths,
                    mc.as_deref().unwrap_or(""),
                    sf.as_deref(),
                )
                .map_err(err_str)?,
            )
        }
        "dossier_rematch_all" => {
            let only_unfiled = opt_bool(&args, "onlyUnfiled", "only_unfiled").unwrap_or(true);
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(dossier::rematch_dossier_entries(&wb, &pepin, only_unfiled).map_err(err_str)?)
        }
        "dossier_export_catalog" => {
            let mc = opt_str(&args, "matterCode", "matter_code");
            let fmt = opt_str(&args, "format", "format").unwrap_or_else(|| "html".into());
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let (path, bytes) =
                dossier::export_dossier_catalog(&wb, &cfg, mc.as_deref(), &fmt).map_err(err_str)?;
            to_json(reports::ExportResult { path, format: fmt, bytes })
        }
        "dossier_query_page" => {
            let req: dossier::DossierQueryRequest = req_typed(&args, "req", "req")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::query_dossier_page(&wb, &req).map_err(err_str)?)
        }
        "dossier_batch_update" => {
            let input: dossier::BatchUpdateDossierInput = req_typed(&args, "input", "input")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(dossier::batch_update_entries(&wb, pepin.as_ref(), input).map_err(err_str)?)
        }
        "dossier_relink_root" => {
            let root_id = opt_i64(&args, "rootId", "root_id")
                .ok_or_else(|| "缺少 rootId".to_string())?;
            let new_root_path = req_str(&args, "newRootPath", "new_root_path")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::relink_dossier_root(&wb, root_id, &new_root_path).map_err(err_str)?)
        }
        "dossier_import_manifest" => {
            let manifest_path = req_str(&args, "manifestPath", "manifest_path")?;
            let virtual_root_path = req_str(&args, "virtualRootPath", "virtual_root_path")?;
            let label = req_str(&args, "label", "label")?;
            let dmc = opt_str(&args, "defaultMatterCode", "default_matter_code");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                dossier::import_manifest_jsonl(
                    &wb,
                    pepin.as_ref(),
                    &manifest_path,
                    &virtual_root_path,
                    &label,
                    dmc.as_deref().unwrap_or(""),
                )
                .map_err(err_str)?,
            )
        }
        "dossier_compute_hashes" => {
            let root_id = opt_i64(&args, "rootId", "root_id");
            let max_mb = opt_i64(&args, "maxMb", "max_mb").unwrap_or(50);
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::compute_missing_hashes(&wb, root_id, max_mb).map_err(err_str)?)
        }
        "dossier_create_collection" => {
            let name = req_str(&args, "name", "name")?;
            let kind = opt_str(&args, "kind", "kind").unwrap_or_else(|| "submission".into());
            let mc = opt_str(&args, "matterCode", "matter_code").unwrap_or_default();
            let note = opt_str(&args, "note", "note").unwrap_or_default();
            let entry_ids: Vec<i64> = req_typed(&args, "entryIds", "entry_ids")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::create_collection(&wb, &name, &kind, &mc, &note, &entry_ids).map_err(err_str)?)
        }
        "dossier_add_to_collection" => {
            let collection_id = opt_i64(&args, "collectionId", "collection_id")
                .ok_or_else(|| "缺少 collectionId".to_string())?;
            let entry_ids: Vec<i64> = req_typed(&args, "entryIds", "entry_ids")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::add_to_collection(&wb, collection_id, &entry_ids).map_err(err_str)?)
        }
        "dossier_remove_from_collection" => {
            let collection_id = opt_i64(&args, "collectionId", "collection_id")
                .ok_or_else(|| "缺少 collectionId".to_string())?;
            let entry_ids: Vec<i64> = req_typed(&args, "entryIds", "entry_ids")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::remove_from_collection(&wb, collection_id, &entry_ids).map_err(err_str)?)
        }
        "dossier_delete_collection" => {
            let collection_id = opt_i64(&args, "collectionId", "collection_id")
                .ok_or_else(|| "缺少 collectionId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            dossier::delete_collection(&wb, collection_id).map_err(err_str)?;
            Ok(Value::Null)
        }
        "dossier_export_collection" => {
            let collection_id = opt_i64(&args, "collectionId", "collection_id")
                .ok_or_else(|| "缺少 collectionId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let (path, bytes) =
                dossier::export_collection_catalog(&wb, &cfg, collection_id).map_err(err_str)?;
            to_json(reports::ExportResult {
                path,
                format: "html".into(),
                bytes,
            })
        }
        "dossier_save_view" => {
            let name = req_str(&args, "name", "name")?;
            let query_json = req_str(&args, "queryJson", "query_json")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::save_dossier_view(&wb, &name, &query_json).map_err(err_str)?)
        }
        "dossier_delete_view" => {
            let view_id = opt_i64(&args, "viewId", "view_id")
                .ok_or_else(|| "缺少 viewId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            dossier::delete_dossier_view(&wb, view_id).map_err(err_str)?;
            Ok(Value::Null)
        }
        "pick_local_paths" => {
            let dir = opt_bool(&args, "directory", "directory").unwrap_or(false);
            let mult = opt_bool(&args, "multiple", "multiple").unwrap_or(true);
            let picked = tokio::task::spawn_blocking(move || dossier::pick_macos_paths(dir, mult))
                .await
                .map_err(err_str)?
                .map_err(err_str)?;
            to_json(picked)
        }

        // ─── Recommender & Playbooks ───
        "recommend_for_target" => {
            let req: RecommendationRequest = req_typed(&args, "req", "req")?;
            let res = tokio::task::spawn_blocking(move || {
                let pepin = db::open_conn(&cfg.db_path)?;
                let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
                recommender::analyze_and_recommend(&cfg, &pepin, wb.as_ref(), &req)
            })
            .await
            .map_err(err_str)?
            .map_err(err_str)?;
            to_json(res)
        }
        "recommend_ai_enrich" => {
            let req: RecommendationRequest = req_typed(&args, "req", "req")?;
            to_json(
                recommender::ai_enrich_recommendation(&cfg, &req)
                    .await
                    .map_err(err_str)?,
            )
        }
        "adopt_recommendations" => {
            let input: AdoptRecommendationInput = req_typed(&args, "input", "input")?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
            to_json(
                recommender::adopt_recommendations(&pepin, wb.as_ref(), input).map_err(err_str)?,
            )
        }
        "list_playbooks" => to_json(recommender::load_playbooks(&cfg).map_err(err_str)?),
        "upsert_playbook" => {
            let pb: LegalPlaybook = req_typed(&args, "playbook", "playbook")?;
            to_json(recommender::upsert_playbook(&cfg, pb).map_err(err_str)?)
        }
        "delete_playbook" => {
            let id = req_str(&args, "id", "id")?;
            to_json(recommender::delete_playbook(&cfg, &id).map_err(err_str)?)
        }
        "reset_playbooks" => to_json(recommender::reset_playbooks(&cfg).map_err(err_str)?),

        // ─── Omni-Pocket & Quick Todos ───
        "pocket_get_rules" => to_json(pocket::load_pocket_rules(&cfg)),
        "pocket_save_rules" => {
            let rules: PocketRuleConfig = req_typed(&args, "rules", "rules")?;
            to_json(pocket::save_pocket_rules(&cfg, rules).map_err(err_str)?)
        }
        "pocket_analyze_files" => {
            let paths: Vec<String> = req_typed(&args, "paths", "paths")?;
            let use_ai = opt_bool(&args, "useAi", "use_ai").unwrap_or(false);
            let dmc = opt_str(&args, "defaultMatterCode", "default_matter_code");
            let note = opt_str(&args, "userNote", "user_note");
            to_json(
                pocket::analyze_pocket_files_async(cfg, paths, use_ai, dmc, note)
                    .await
                    .map_err(err_str)?,
            )
        }
        "pocket_preview_input" => {
            let raw = req_str(&args, "rawText", "raw_text")?;
            let dmc = opt_str(&args, "defaultMatterCode", "default_matter_code");
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
            to_json(
                pocket::preview_universal_input(&pepin, wb.as_ref(), &raw, dmc.as_deref())
                    .map_err(err_str)?,
            )
        }
        "pocket_enrich_input_ai" => {
            let raw = req_str(&args, "rawText", "raw_text")?;
            let dmc = opt_str(&args, "defaultMatterCode", "default_matter_code");
            to_json(
                pocket::enrich_universal_input_async(cfg, raw, dmc)
                    .await
                    .map_err(err_str)?,
            )
        }
        "pocket_submit_input" => {
            let input: UniversalSubmitInput = req_typed(&args, "input", "input")?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(pocket::submit_universal_input(&pepin, &wb, input).map_err(err_str)?)
        }
        "pocket_execute_plan" => {
            let items: Vec<PocketCommitItem> = req_typed(&args, "items", "items")?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let rules = pocket::load_pocket_rules(&cfg);
            to_json(
                pocket::execute_pocket_plan_with_connections(&pepin, &wb, &rules, &items)
                    .map_err(err_str)?,
            )
        }
        "pocket_undo_batch" => {
            let bid = req_str(&args, "batchId", "batch_id")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(pocket::undo_pocket_batch(&wb, pepin.as_ref(), &bid).map_err(err_str)?)
        }
        "pocket_list_recent_batches" => {
            let limit = opt_u64(&args, "limit", "limit").unwrap_or(20) as usize;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(pocket::list_recent_operations(&wb, limit).map_err(err_str)?)
        }
        "pocket_save_clipboard_image" => {
            let b64 = req_str(&args, "base64Data", "base64_data")?;
            to_json(pocket::save_clipboard_image_png(&cfg, &b64).map_err(err_str)?)
        }
        "pocket_answer_query" => {
            let q = req_str(&args, "query", "query")?;
            let dmc = opt_str(&args, "defaultMatterCode", "default_matter_code");
            to_json(
                pocket::answer_quick_query_async(cfg, q, dmc)
                    .await
                    .map_err(err_str)?,
            )
        }
        "extract_tasks_from_text" => {
            let text = req_str(&args, "text", "text")?;
            let defaults: Vec<String> = args
                .get("defaultMatterCodes")
                .or_else(|| args.get("default_matter_codes"))
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            to_json(
                pocket::extract_tasks_from_text(&cfg, &text, &defaults)
                    .await
                    .map_err(err_str)?,
            )
        }
        "quick_todo_list" => {
            let inc = opt_bool(&args, "includeDone", "include_done").unwrap_or(false);
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(workbench_db::list_quick_todos(&wb, inc).map_err(err_str)?)
        }
        "quick_todo_create" => {
            let title = req_str(&args, "title", "title")?;
            let mc = opt_str(&args, "matterCode", "matter_code").unwrap_or_default();
            let dd = opt_str(&args, "dueDate", "due_date").unwrap_or_default();
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(workbench_db::create_quick_todo(&wb, &title, &mc, &dd).map_err(err_str)?)
        }
        "quick_todo_toggle" => {
            let id = opt_i64(&args, "id", "id").ok_or_else(|| "缺少 id".to_string())?;
            let done = opt_bool(&args, "done", "done").unwrap_or(false);
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(workbench_db::toggle_quick_todo(&wb, id, done).map_err(err_str)?)
        }
        "quick_todo_delete" => {
            let id = opt_i64(&args, "id", "id").ok_or_else(|| "缺少 id".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(workbench_db::delete_quick_todo(&wb, id).map_err(err_str)?)
        }
        "quick_todo_update" => {
            let id = opt_i64(&args, "id", "id").ok_or_else(|| "缺少 id".to_string())?;
            let title = opt_str(&args, "title", "title");
            let mc = opt_str(&args, "matterCode", "matter_code");
            let dd = opt_str(&args, "dueDate", "due_date");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                workbench_db::update_quick_todo(
                    &wb,
                    id,
                    title.as_deref(),
                    mc.as_deref(),
                    dd.as_deref(),
                )
                .map_err(err_str)?,
            )
        }

        // ─── 4-Track Procedures & Intake ───
        "list_procedure_tracks" => to_json(procedures::list_procedure_tracks()),
        "list_matter_procedure_bundles" => {
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
            to_json(
                procedures::list_all_matter_procedure_bundles(&pepin, wb.as_ref())
                    .map_err(err_str)?,
            )
        }
        "get_matter_procedure_bundle" => {
            let mc = req_str(&args, "matterCode", "matter_code")?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).ok();
            to_json(
                procedures::get_matter_procedure_bundle(&pepin, wb.as_ref(), &mc)
                    .map_err(err_str)?,
            )
        }
        "update_matter_procedure_profile" => {
            let mc = req_str(&args, "matterCode", "matter_code")?;
            let prof: MatterProfile = req_typed(&args, "profile", "profile")?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                procedures::update_matter_procedure_profile(&pepin, &wb, &mc, prof)
                    .map_err(err_str)?,
            )
        }
        "add_matter_relation" => {
            let src = req_str(&args, "sourceCode", "source_code")?;
            let dst = req_str(&args, "targetCode", "target_code")?;
            let rt = opt_str(&args, "relationType", "relation_type");
            let note = opt_str(&args, "note", "note");
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            procedures::add_matter_relation(&pepin, &src, &dst, rt.as_deref(), note.as_deref())
                .map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "remove_matter_relation" => {
            let src = req_str(&args, "sourceCode", "source_code")?;
            let dst = req_str(&args, "targetCode", "target_code")?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            procedures::remove_matter_relation(&pepin, &src, &dst).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "parse_case_intake" => {
            let raw = opt_str(&args, "rawText", "raw_text").unwrap_or_default();
            let paths: Vec<String> = opt_typed(&args, "filePaths", "file_paths")?.unwrap_or_default();
            let use_ai = opt_bool(&args, "useAi", "use_ai").unwrap_or(false);
            to_json(
                procedures::parse_case_intake_async(cfg, raw, paths, use_ai)
                    .await
                    .map_err(err_str)?,
            )
        }
        "create_case_intake" => {
            let draft: CaseIntakeDraft = req_typed(&args, "draft", "draft")?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let rules = pocket::load_pocket_rules(&cfg);
            to_json(procedures::create_case_intake(&pepin, &wb, &rules, draft).map_err(err_str)?)
        }

        // ─── Bridges & Feishu (Guarded by Sandbox Airgap!) ───
        "maiia_digest" => {
            let limit = opt_u64(&args, "limit", "limit").unwrap_or(20) as u32;
            let unacked = opt_bool(&args, "onlyUnacked", "only_unacked").unwrap_or(false);
            bridges::maiia_digest(&cfg, limit, unacked).await.map_err(err_str)
        }
        "maiia_search" => {
            let q = req_str(&args, "query", "query")?;
            let limit = opt_u64(&args, "limit", "limit").unwrap_or(20) as u32;
            bridges::maiia_search(&cfg, &q, limit).await.map_err(err_str)
        }
        "maiia_read_email" => {
            let fp = req_str(&args, "folderPath", "folder_path")?;
            bridges::maiia_read_email(&cfg, &fp).await.map_err(err_str)
        }
        "myna_search" => {
            let q = req_str(&args, "query", "query")?;
            let limit = opt_u64(&args, "limit", "limit").unwrap_or(15) as u32;
            bridges::myna_search(&cfg, &q, limit).await.map_err(err_str)
        }
        "feishu_get_status" => to_json(feishu::get_feishu_status(&cfg)),
        "feishu_save_config" => {
            let input: feishu::SaveFeishuConfigInput = req_typed(&args, "input", "input")?;
            to_json(feishu::save_feishu_config(&cfg, input).map_err(err_str)?)
        }
        "sync_feishu_pull" => to_json(feishu::pull_from_feishu(&cfg).await.map_err(err_str)?),
        "sync_feishu_push" => to_json(feishu::push_to_feishu(&cfg).await.map_err(err_str)?),
        "export_pepin_sheet" => {
            let kind = req_str(&args, "kind", "kind")?;
            let mc = opt_str(&args, "matterCode", "matter_code");
            let mcs: Option<Vec<String>> = args
                .get("matterCodes")
                .or_else(|| args.get("matter_codes"))
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let ncs: Option<Vec<String>> = args
                .get("nodeCodes")
                .or_else(|| args.get("node_codes"))
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let fmt = opt_str(&args, "format", "format");
            let resolved_matters = if mcs.as_ref().map(|v| !v.is_empty()).unwrap_or(false) {
                mcs
            } else {
                mc.map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .map(|s| vec![s])
            };
            bridges::run_pepin_export_filtered(&cfg, &kind, resolved_matters, ncs, fmt.as_deref())
                .await
                .map_err(err_str)
        }
        "open_local_path" => {
            let path = req_str(&args, "path", "path")?;
            let reveal = opt_bool(&args, "revealInFinder", "reveal_in_finder").unwrap_or(false);
            bridges::open_path_in_macos(&path, reveal)
                .await
                .map_err(err_str)?;
            Ok(Value::Null)
        }

        // ─── Agent Sessions (Headless Sandbox Compatible) ───
        "agent_list_sessions" => to_json(sessions::list_sessions(&cfg.sessions_dir).map_err(err_str)?),
        "agent_create_session" => {
            let title = opt_str(&args, "title", "title");
            let model = opt_str(&args, "model", "model");
            to_json(
                sessions::create_session(&cfg.sessions_dir, title.as_deref(), model.as_deref())
                    .map_err(err_str)?,
            )
        }
        "agent_load_session" => {
            let sid = req_str(&args, "sessionId", "session_id")?;
            to_json(sessions::load_session(&cfg.sessions_dir, &sid).map_err(err_str)?)
        }
        "agent_delete_session" => {
            let sid = req_str(&args, "sessionId", "session_id")?;
            sessions::delete_session(&cfg.sessions_dir, &sid).map_err(err_str)?;
            Ok(Value::Null)
        }
        "agent_rename_session" => {
            let sid = req_str(&args, "sessionId", "session_id")?;
            let title = req_str(&args, "title", "title")?;
            to_json(sessions::rename_session(&cfg.sessions_dir, &sid, &title).map_err(err_str)?)
        }
        "agent_compact_session" => {
            let sid = req_str(&args, "sessionId", "session_id")?;
            to_json(sessions::compact_session(&cfg, &sid).await.map_err(err_str)?)
        }
        "agent_send_message" => {
            let sid = req_str(&args, "sessionId", "session_id")?;
            let msg = req_str(&args, "message", "message")?;
            let model = req_str(&args, "model", "model")?;
            let matter_ctx = opt_str(&args, "matterContext", "matter_context");
            let now = db::now_iso();
            let user_msg = SessionMessage {
                id: format!("msg-u-{}", uuid::Uuid::new_v4().simple()),
                timestamp: now.clone(),
                role: "user".into(),
                content: msg.clone(),
                tool_calls: vec![],
                tool_call_id: None,
                tool_name: None,
                model: Some(model.clone()),
                reasoning_content: String::new(),
                interrupted: false,
            };
            sessions::append_message(&cfg.sessions_dir, &sid, &user_msg).map_err(err_str)?;
            let reply_text = build_sandbox_agent_reply(&cfg, &msg, matter_ctx.as_deref());
            let assistant_msg = SessionMessage {
                id: format!("msg-a-{}", uuid::Uuid::new_v4().simple()),
                timestamp: db::now_iso(),
                role: "assistant".into(),
                content: reply_text,
                tool_calls: vec![],
                tool_call_id: None,
                tool_name: None,
                model: Some(model),
                reasoning_content: String::new(),
                interrupted: false,
            };
            sessions::append_message(&cfg.sessions_dir, &sid, &assistant_msg).map_err(err_str)?;
            Ok(Value::String(format!("dev-run-{}", uuid::Uuid::new_v4().simple())))
        }
        "agent_enqueue_message" => {
            let sid = req_str(&args, "sessionId", "session_id")?;
            let msg = req_str(&args, "message", "message")?;
            let model = opt_str(&args, "model", "model").unwrap_or_else(|| cfg.mimo_default_model.clone());
            let matter_ctx = opt_str(&args, "matterContext", "matter_context");
            let user_msg = SessionMessage {
                id: format!("msg-u-{}", uuid::Uuid::new_v4().simple()),
                timestamp: db::now_iso(),
                role: "user".into(),
                content: msg.clone(),
                tool_calls: vec![],
                tool_call_id: None,
                tool_name: None,
                model: Some(model.clone()),
                reasoning_content: String::new(),
                interrupted: false,
            };
            sessions::append_message(&cfg.sessions_dir, &sid, &user_msg).map_err(err_str)?;
            let reply_text = build_sandbox_agent_reply(&cfg, &msg, matter_ctx.as_deref());
            let assistant_msg = SessionMessage {
                id: format!("msg-a-{}", uuid::Uuid::new_v4().simple()),
                timestamp: db::now_iso(),
                role: "assistant".into(),
                content: reply_text,
                tool_calls: vec![],
                tool_call_id: None,
                tool_name: None,
                model: Some(model),
                reasoning_content: String::new(),
                interrupted: false,
            };
            sessions::append_message(&cfg.sessions_dir, &sid, &assistant_msg).map_err(err_str)?;
            to_json(Vec::<casy_next_lib::agent::runner::AgentQueueItem>::new())
        }
        "agent_manage_queue" => to_json(Vec::<casy_next_lib::agent::runner::AgentQueueItem>::new()),
        "agent_list_approvals" => to_json(Vec::<casy_next_lib::agent::runner::ApprovalRequestPayload>::new()),
        "agent_resolve_approval" => Ok(Value::Bool(true)),
        "agent_resolve_all_approvals" => Ok(Value::from(1)),
        "agent_cancel_run" => Ok(Value::Bool(true)),
        "agent_export_diagnostics" => {
            to_json(casy_next_lib::agent::runner::export_agent_diagnostics(&cfg).map_err(err_str)?)
        }

        // ─── DadaDuck Commands (Headless Sink) ───
        "dadaduck_get_settings" => to_json(dd_queue.get_settings()),
        "dadaduck_update_settings" => {
            let settings: AppSettings = req_typed(&args, "settings", "settings")?;
            to_json(dd_queue.update_settings(settings)?)
        }
        "dadaduck_save_lawyer_profile" => {
            let name = req_str(&args, "name", "name")?;
            let mobile = req_str(&args, "mobileLast4", "mobile_last4")?;
            let id4 = opt_str(&args, "idLast4", "id_last4");
            let mut cur = dd_queue.get_settings();
            store::upsert_profile(&mut cur, name, mobile, id4)?;
            to_json(dd_queue.update_settings(cur)?)
        }
        "dadaduck_batch_save_lawyer_profiles" => {
            let raw = req_str(&args, "rawText", "raw_text")?;
            let mut cur = dd_queue.get_settings();
            let cnt = store::batch_upsert_profiles(&mut cur, &raw)?;
            let saved = dd_queue.update_settings(cur)?;
            to_json((saved, cnt))
        }
        "dadaduck_delete_lawyer_profile" => {
            let pid = req_str(&args, "profileId", "profile_id")?;
            let mut cur = dd_queue.get_settings();
            cur.profiles.retain(|p: &LawyerProfile| p.id != pid);
            to_json(dd_queue.update_settings(cur)?)
        }
        "dadaduck_get_queue_snapshot" => to_json(dd_queue.snapshot()),
        "dadaduck_parse_and_enqueue" => {
            let raw = req_str(&args, "rawInput", "raw_input")?;
            to_json(dd_queue.add_batch(&raw, &HeadlessProgressSink))
        }
        "dadaduck_start_queue" => Ok(Value::Bool(dd_queue.start_queue(HeadlessProgressSink))),
        "dadaduck_respond_to_receipt" => {
            let pid = req_str(&args, "promptId", "prompt_id")?;
            let submit = opt_bool(&args, "submit", "submit").unwrap_or(false);
            let rem = opt_bool(&args, "remember", "remember").unwrap_or(false);
            to_json(dd_queue.respond_to_receipt(&pid, submit, rem, &HeadlessProgressSink)?)
        }
        "dadaduck_pause_queue" => {
            dd_queue.pause_queue(&HeadlessProgressSink);
            Ok(Value::Null)
        }
        "dadaduck_resume_queue" => {
            dd_queue.resume_queue(&HeadlessProgressSink);
            Ok(Value::Null)
        }
        "dadaduck_cancel_queue" => {
            dd_queue.cancel_queue(&HeadlessProgressSink);
            Ok(Value::Null)
        }
        "dadaduck_retry_failed" => Ok(Value::Bool(dd_queue.retry_failed(HeadlessProgressSink))),
        "dadaduck_remove_queue_item" => {
            let tid = req_str(&args, "taskId", "task_id")?;
            dd_queue.remove_item(&tid, &HeadlessProgressSink);
            Ok(Value::Null)
        }
        "dadaduck_clear_finished" => {
            dd_queue.clear_finished(&HeadlessProgressSink);
            Ok(Value::Null)
        }
        "dadaduck_clear_local_data" => {
            if dd_fallback.snapshot().is_some() {
                return Err("请先结束当前内置取件，再清除本机记录。".into());
            }
            to_json(dd_queue.clear_local_data(&HeadlessProgressSink)?)
        }
        "dadaduck_submit_identity" => {
            let tid = req_str(&args, "taskId", "task_id")?;
            let method = req_str(&args, "method", "method")?;
            let tail = req_str(&args, "tail", "tail")?;
            dd_queue
                .verify_and_download(tid, method, tail, HeadlessProgressSink)
                .await?;
            Ok(Value::Null)
        }
        "dadaduck_archive_demo_document" => {
            to_json(dd_queue.archive_demo_document(&HeadlessProgressSink).await?)
        }
        "dadaduck_open_output_dir" => {
            let dir = dd_queue.get_settings().output_dir;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "dadaduck_open_download" => Ok(Value::Null),
        "dadaduck_open_external_url" => Ok(Value::Null),
        "dadaduck_retry_save_document" => {
            let tid = req_str(&args, "taskId", "task_id")?;
            let idx = opt_u64(&args, "index", "index").unwrap_or(0) as usize;
            dd_queue
                .retry_save_document(tid, idx, HeadlessProgressSink)
                .await?;
            Ok(Value::Null)
        }
        "dadaduck_refresh_document_statuses" => {
            dd_queue.refresh_document_statuses(HeadlessProgressSink).await;
            Ok(Value::String("ok".into()))
        }
        "dadaduck_remove_downloaded_file" => {
            let tid = req_str(&args, "taskId", "task_id")?;
            let idx = opt_u64(&args, "index", "index").unwrap_or(0) as usize;
            dd_queue
                .remove_downloaded_file(tid, idx, HeadlessProgressSink)
                .await?;
            Ok(Value::Null)
        }
        "dadaduck_update_item_case_number" => {
            let tid = req_str(&args, "taskId", "task_id")?;
            let cn = opt_str(&args, "caseNumber", "case_number");
            dd_queue.update_item_case_number(&tid, cn, &HeadlessProgressSink)?;
            Ok(Value::Null)
        }
        "dadaduck_preview_archive_path" => {
            let subdir_mode: SubdirMode = req_typed(&args, "subdirMode", "subdir_mode")?;
            let rename_template: RenameTemplate =
                req_typed(&args, "renameTemplate", "rename_template")?;
            let custom_template = opt_str(&args, "customTemplate", "custom_template").unwrap_or_default();
            let prefix_index = opt_bool(&args, "prefixIndex", "prefix_index").unwrap_or(false);
            let output_dir = opt_str(&args, "outputDir", "output_dir");
            let _unused: Option<AndroidStorageMode> =
                opt_typed(&args, "androidStorageMode", "android_storage_mode")?;
            let settings = dd_queue.get_settings();
            let eff = output_dir
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(settings.output_dir);
            Ok(Value::String(renamer::preview_sample_archive_path(
                eff.as_str(),
                &subdir_mode,
                &rename_template,
                &custom_template,
                prefix_index,
            )))
        }
        "dadaduck_scan_legacy_documents" => Ok(Value::Array(vec![])),
        "dadaduck_open_legacy_document" => {
            let path = req_str(&args, "path", "path")?;
            if !Path::new(&path).is_file() {
                return Err("旧归档文件不存在或不可访问".into());
            }
            Ok(Value::Null)
        }
        "dadaduck_export_legacy_documents" => {
            let items: Vec<LegacyExportInput> = req_typed(&args, "items", "items")?;
            to_json(dd_queue.export_legacy_documents(items).await)
        }
        "dadaduck_import_task_documents" => {
            let task_id = req_str(&args, "taskId", "task_id")?;
            let paths: Vec<String> = req_typed(&args, "paths", "paths")?;
            let mut imported = 0usize;
            let mut errors = Vec::new();
            for raw_path in paths {
                let p = std::path::PathBuf::from(&raw_path);
                let suggested = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("document")
                    .to_string();
                match dd_queue
                    .ingest_captured_file(&task_id, &p, &suggested, None, false, &HeadlessProgressSink)
                    .await
                {
                    Ok(_) => imported += 1,
                    Err(err) => errors.push(format!("{suggested}：{err}")),
                }
            }
            to_json(ImportTaskDocsResult { imported, errors })
        }
        "dadaduck_supports_embedded_fallback" => {
            Ok(Value::Bool(browser_fallback::supports_embedded_fallback()))
        }
        "dadaduck_get_fallback_session" => to_json(dd_fallback.snapshot()),
        "dadaduck_open_fallback_browser"
        | "dadaduck_open_browser_fallback"
        | "dadaduck_fill_fallback_code"
        | "dadaduck_fill_fallback_sms_code"
        | "dadaduck_scan_fallback_documents"
        | "dadaduck_focus_fallback_window"
        | "dadaduck_close_fallback_window" => {
            Err("内置回退浏览器仅在原生 Tauri 桌面窗口中可用".into())
        }
        "dadaduck_match_preview" => {
            let cn = opt_str(&args, "caseNumber", "case_number");
            let ct = opt_str(&args, "courtName", "court_name");
            let names: Vec<String> = opt_typed(&args, "docNames", "doc_names")?.unwrap_or_default();
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(match_text_to_matter(&pepin, cn.as_deref(), ct.as_deref(), &names))
        }
        "dadaduck_ingest_task_to_casy" => {
            let tid = req_str(&args, "taskId", "task_id")?;
            let mc_override = opt_str(&args, "matterCodeOverride", "matter_code_override");
            let create_missing =
                opt_bool(&args, "createMatterIfMissing", "create_matter_if_missing").unwrap_or(false);
            let snap = dd_queue.snapshot();
            let item = snap
                .items
                .into_iter()
                .find(|i| i.id == tid)
                .ok_or_else(|| "未找到对应的送达任务记录".to_string())?;
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                ingest_item_with_connections(
                    &pepin,
                    &wb,
                    &item,
                    mc_override.as_deref(),
                    create_missing,
                )
                .map_err(err_str)?,
            )
        }
        "organizer_scan_folder" => {
            let folder_path = req_str(&args, "folderPath", "folder_path")?;
            let naming_style = opt_str(&args, "namingStyle", "naming_style");
            let organize_mode = opt_str(&args, "organizeMode", "organize_mode");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                organizer::scan_folder_tidy_plan(
                    &wb,
                    pepin.as_ref(),
                    &cfg,
                    &folder_path,
                    naming_style.as_deref(),
                    organize_mode.as_deref(),
                )
                .map_err(err_str)?,
            )
        }
        "organizer_execute_plan" => {
            let items: Vec<OrganizerExecuteItem> = req_typed(&args, "items", "items")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                organizer::execute_organizer_plan(&wb, pepin.as_ref(), &items).map_err(err_str)?,
            )
        }
        "organizer_rename_entry" => {
            let entry_id =
                opt_i64(&args, "entryId", "entry_id").ok_or_else(|| "缺少 entryId".to_string())?;
            let new_file_name = req_str(&args, "newFileName", "new_file_name")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            let (entry, _) =
                organizer::physical_rename_entry(&wb, pepin.as_ref(), entry_id, &new_file_name)
                    .map_err(err_str)?;
            to_json(entry)
        }
        "organizer_list_rules" => {
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(organizer::list_organizer_rules(&wb).map_err(err_str)?)
        }
        "organizer_upsert_rule" => {
            let input: UpsertOrganizerRuleInput = req_typed(&args, "input", "input")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(organizer::upsert_organizer_rule(&wb, input).map_err(err_str)?)
        }
        "organizer_delete_rule" => {
            let rule_id =
                opt_i64(&args, "ruleId", "rule_id").ok_or_else(|| "缺少 ruleId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            organizer::delete_organizer_rule(&wb, rule_id).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "organizer_dry_run_rules" => {
            let folder_path = req_str(&args, "folderPath", "folder_path")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                organizer::dry_run_rules(&wb, pepin.as_ref(), &cfg, &folder_path)
                    .map_err(err_str)?,
            )
        }
        "organizer_run_rules" => {
            let folder_path = req_str(&args, "folderPath", "folder_path")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                organizer::run_organizer_rules(&wb, pepin.as_ref(), &cfg, &folder_path)
                    .map_err(err_str)?,
            )
        }
        "organizer_list_batches" => {
            let limit = opt_u64(&args, "limit", "limit").unwrap_or(50) as usize;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(organizer::list_organizer_batches(&wb, limit).map_err(err_str)?)
        }
        "organizer_undo_batch" => {
            let batch_id = req_str(&args, "batchId", "batch_id")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(organizer::undo_organizer_batch(&wb, &batch_id).map_err(err_str)?)
        }
        "dossier_link_bilingual" => {
            let zh_entry_id = opt_i64(&args, "zhEntryId", "zh_entry_id")
                .ok_or_else(|| "缺少 zhEntryId".to_string())?;
            let en_entry_id = opt_i64(&args, "enEntryId", "en_entry_id")
                .ok_or_else(|| "缺少 enEntryId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(dossier::link_bilingual_pair(&wb, zh_entry_id, en_entry_id).map_err(err_str)?)
        }
        "dossier_unlink_bilingual" => {
            let entry_id =
                opt_i64(&args, "entryId", "entry_id").ok_or_else(|| "缺少 entryId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            dossier::unlink_bilingual_pair(&wb, entry_id).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "dossier_create_followup_task" => {
            let entry_id =
                opt_i64(&args, "entryId", "entry_id").ok_or_else(|| "缺少 entryId".to_string())?;
            let task_kind = req_str(&args, "taskKind", "task_kind")?;
            let due_date = opt_str(&args, "dueDate", "due_date");
            let pepin = db::open_conn(&cfg.db_path).map_err(err_str)?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                organizer::create_dossier_followup_task(
                    &pepin,
                    &wb,
                    entry_id,
                    &task_kind,
                    due_date.as_deref(),
                )
                .map_err(err_str)?,
            )
        }
        "sync_target_list" => {
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(organizer::list_sync_targets(&wb).map_err(err_str)?)
        }
        "sync_target_upsert" => {
            let input: UpsertSyncTargetInput = req_typed(&args, "input", "input")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(organizer::upsert_sync_target(&wb, input).map_err(err_str)?)
        }
        "sync_target_delete" => {
            let target_id = opt_i64(&args, "targetId", "target_id")
                .ok_or_else(|| "缺少 targetId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            organizer::delete_sync_target(&wb, target_id).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "sync_target_preview" => {
            let target_id = opt_i64(&args, "targetId", "target_id")
                .ok_or_else(|| "缺少 targetId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(organizer::preview_sync_target(&wb, target_id).map_err(err_str)?)
        }
        "sync_target_execute" => {
            let target_id = opt_i64(&args, "targetId", "target_id")
                .ok_or_else(|| "缺少 targetId".to_string())?;
            let push_missing = opt_bool(&args, "pushMissing", "push_missing").unwrap_or(true);
            let push_outdated = opt_bool(&args, "pushOutdated", "push_outdated").unwrap_or(true);
            let pull_extra = opt_bool(&args, "pullExtra", "pull_extra").unwrap_or(false);
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                organizer::execute_sync_target(
                    &wb,
                    pepin.as_ref(),
                    &cfg,
                    target_id,
                    push_missing,
                    push_outdated,
                    pull_extra,
                )
                .map_err(err_str)?,
            )
        }
        "list_calendar_marks" => {
            let from_date = req_str(&args, "fromDate", "from_date")?;
            let to_date = req_str(&args, "toDate", "to_date")?;
            to_json(deadlines::list_calendar_marks(&from_date, &to_date)?)
        }
        "preview_workflow" => {
            let template_code = req_str(&args, "templateCode", "template_code")?;
            let anchor_date = req_str(&args, "anchorDate", "anchor_date")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::preview_workflow(&conn, &template_code, &anchor_date).map_err(err_str)?)
        }
        "apply_workflow_selected" => {
            let template_code = req_str(&args, "templateCode", "template_code")?;
            let matter_code = req_str(&args, "matterCode", "matter_code")?;
            let anchor_date = req_str(&args, "anchorDate", "anchor_date")?;
            let selected_keys: Option<Vec<String>> =
                opt_typed(&args, "selectedKeys", "selected_keys")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(
                db::apply_workflow_selected(
                    &conn,
                    db::today_date(),
                    &template_code,
                    &matter_code,
                    &anchor_date,
                    selected_keys.as_deref(),
                )
                .map_err(err_str)?,
            )
        }
        "upsert_workflow_template" => {
            let input: UpsertWorkflowInput = req_typed(&args, "input", "input")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::upsert_workflow_template(&conn, input).map_err(err_str)?)
        }
        "delete_workflow_template" => {
            let id = opt_i64(&args, "id", "id").ok_or_else(|| "缺少 id".to_string())?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            db::delete_workflow_template(&conn, id).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "reset_builtin_workflows" => {
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::reset_builtin_workflows(&conn).map_err(err_str)?)
        }
        "promote_event_to_node" => {
            let event_id = opt_i64(&args, "eventId", "event_id")
                .ok_or_else(|| "缺少 eventId".to_string())?;
            let due_date = opt_str(&args, "dueDate", "due_date");
            let node_kind = opt_str(&args, "nodeKind", "node_kind");
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(
                db::promote_event_to_node(&conn, db::today_date(), event_id, due_date, node_kind)
                    .map_err(err_str)?,
            )
        }
        "update_event_importance" => {
            let event_id = opt_i64(&args, "eventId", "event_id")
                .ok_or_else(|| "缺少 eventId".to_string())?;
            let importance = req_str(&args, "importance", "importance")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            db::update_event_importance(&conn, event_id, &importance).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "delete_event" => {
            let event_id = opt_i64(&args, "eventId", "event_id")
                .ok_or_else(|| "缺少 eventId".to_string())?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            db::delete_event(&conn, event_id).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "export_matter_chronicle" => {
            let matter_code = req_str(&args, "matterCode", "matter_code")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(
                reports::export_matter_chronicle(&cfg, &conn, db::today_date(), &matter_code)
                    .map_err(err_str)?,
            )
        }
        "list_contacts" => {
            let matter_code = opt_str(&args, "matterCode", "matter_code");
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::list_contacts(&conn, matter_code.as_deref()).map_err(err_str)?)
        }
        "upsert_contact" => {
            let input: UpsertContactInput = req_typed(&args, "input", "input")?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            to_json(db::upsert_contact(&conn, input).map_err(err_str)?)
        }
        "delete_contact" => {
            let id = opt_i64(&args, "id", "id").ok_or_else(|| "缺少 id".to_string())?;
            let conn = db::open_conn(&cfg.db_path).map_err(err_str)?;
            db::delete_contact(&conn, id).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "saved_view_list" => {
            let scope = req_str(&args, "scope", "scope")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(workbench_db::list_workspace_saved_views(&wb, &scope).map_err(err_str)?)
        }
        "saved_view_upsert" => {
            let id = opt_i64(&args, "id", "id");
            let scope = req_str(&args, "scope", "scope")?;
            let name = req_str(&args, "name", "name")?;
            let state_json = req_str(&args, "stateJson", "state_json")?;
            let pinned = opt_bool(&args, "pinned", "pinned");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                workbench_db::upsert_workspace_saved_view(&wb, id, &scope, &name, &state_json, pinned)
                    .map_err(err_str)?,
            )
        }
        "saved_view_delete" => {
            let id = opt_i64(&args, "id", "id").ok_or_else(|| "缺少 id".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            workbench_db::delete_workspace_saved_view(&wb, id).map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "node_dep_list" => {
            let matter_code = opt_str(&args, "matterCode", "matter_code");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let pepin = db::open_conn(&cfg.db_path).ok();
            to_json(
                workbench_db::list_node_dependencies(&wb, pepin.as_ref(), matter_code.as_deref())
                    .map_err(err_str)?,
            )
        }
        "node_dep_add" => {
            let from_node_code = req_str(&args, "fromNodeCode", "from_node_code")?;
            let to_node_code = req_str(&args, "toNodeCode", "to_node_code")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                workbench_db::add_node_dependency(&wb, &from_node_code, &to_node_code)
                    .map_err(err_str)?,
            )
        }
        "node_dep_remove" => {
            let from_node_code = req_str(&args, "fromNodeCode", "from_node_code")?;
            let to_node_code = req_str(&args, "toNodeCode", "to_node_code")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            workbench_db::remove_node_dependency(&wb, &from_node_code, &to_node_code)
                .map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "node_link_dossier_list" => {
            let node_code = opt_str(&args, "nodeCode", "node_code");
            let dossier_entry_id = opt_i64(&args, "dossierEntryId", "dossier_entry_id");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                workbench_db::list_node_dossier_links(&wb, node_code.as_deref(), dossier_entry_id)
                    .map_err(err_str)?,
            )
        }
        "node_link_dossier_add" => {
            let node_code = req_str(&args, "nodeCode", "node_code")?;
            let dossier_entry_id = opt_i64(&args, "dossierEntryId", "dossier_entry_id")
                .ok_or_else(|| "缺少 dossierEntryId".to_string())?;
            let role = opt_str(&args, "role", "role");
            let note = opt_str(&args, "note", "note");
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                workbench_db::add_node_dossier_link(
                    &wb,
                    &node_code,
                    dossier_entry_id,
                    role.as_deref(),
                    note.as_deref(),
                )
                .map_err(err_str)?,
            )
        }
        "node_link_dossier_remove" => {
            let node_code = req_str(&args, "nodeCode", "node_code")?;
            let dossier_entry_id = opt_i64(&args, "dossierEntryId", "dossier_entry_id")
                .ok_or_else(|| "缺少 dossierEntryId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            workbench_db::remove_node_dossier_link(&wb, &node_code, dossier_entry_id)
                .map_err(err_str)?;
            Ok(Value::Bool(true))
        }
        "dossier_list_collection_items" => {
            let collection_id = opt_i64(&args, "collectionId", "collection_id")
                .ok_or_else(|| "缺少 collectionId".to_string())?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            let _ = dossier::recompute_collection_page_ranges(&wb, collection_id);
            to_json(dossier::list_collection_items_detailed(&wb, collection_id).map_err(err_str)?)
        }
        "dossier_update_collection_item" => {
            let collection_id = opt_i64(&args, "collectionId", "collection_id")
                .ok_or_else(|| "缺少 collectionId".to_string())?;
            let entry_id = opt_i64(&args, "entryId", "entry_id")
                .ok_or_else(|| "缺少 entryId".to_string())?;
            let patch: dossier::UpdateCollectionItemInput = req_typed(&args, "patch", "patch")?;
            let wb = workbench_db::open_workbench_conn(&cfg.workbench_db_path).map_err(err_str)?;
            to_json(
                dossier::update_collection_item_meta(&wb, collection_id, entry_id, patch)
                    .map_err(err_str)?,
            )
        }
        "dossier_export_evidence_docx" => {
            let collection_id = opt_i64(&args, "collectionId", "collection_id")
                .ok_or_else(|| "缺少 collectionId".to_string())?;
            let custom_title = opt_str(&args, "customTitle", "custom_title");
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
            to_json(reports::ExportResult {
                path,
                format: "docx".into(),
                bytes,
            })
        }
        "dossier_enrich_evidence_ai" => {
            let input: dossier::DossierEvidenceAiInput = req_typed(&args, "input", "input")?;
            to_json(
                dossier::enrich_evidence_ai(cfg, input)
                    .await
                    .map_err(err_str)?,
            )
        }
        "webdav_get_status" => to_json(webdav_sync::get_webdav_status(&cfg)),
        "webdav_save_config" => {
            let input: SaveWebDavConfigInput = req_typed(&args, "input", "input")?;
            to_json(webdav_sync::save_webdav_config(&cfg, input).map_err(err_str)?)
        }
        "webdav_test_connection" => {
            let res = webdav_sync::webdav_test_connection(&cfg).await.map_err(err_str)?;
            to_json(res)
        }
        "webdav_sync_push" => {
            let res = webdav_sync::webdav_sync_push(&cfg).await.map_err(err_str)?;
            to_json(res)
        }
        "webdav_sync_pull" => {
            let res = webdav_sync::webdav_sync_pull(&cfg).await.map_err(err_str)?;
            to_json(res)
        }
        "dossier_configure_cloud_root" => {
            let root_id = opt_i64(&args, "rootId", "root_id")
                .ok_or_else(|| "缺少 rootId".to_string())?;
            let sync_key = opt_str(&args, "syncKey", "sync_key").unwrap_or_default();
            let cloud_provider = opt_str(&args, "cloudProvider", "cloud_provider").unwrap_or_default();
            let local_path_override = opt_str(&args, "localPathOverride", "local_path_override");
            to_json(
                webdav_sync::configure_cloud_root(
                    &cfg,
                    root_id,
                    &sync_key,
                    &cloud_provider,
                    local_path_override.as_deref(),
                )
                .map_err(err_str)?,
            )
        }
        "dossier_audit_cloud_sync" => {
            let root_id = opt_i64(&args, "rootId", "root_id");
            let res = tokio::task::spawn_blocking(move || {
                webdav_sync::audit_cloud_dossier_sync(&cfg, root_id)
            })
            .await
            .map_err(err_str)?
            .map_err(err_str)?;
            to_json(res)
        }
        "dossier_list_sync_changes" => {
            let root_id = opt_i64(&args, "rootId", "root_id");
            let inc = opt_bool(&args, "includeAcknowledged", "include_acknowledged").unwrap_or(false);
            let limit = opt_u64(&args, "limit", "limit").unwrap_or(100) as usize;
            to_json(webdav_sync::list_sync_changes(&cfg, root_id, inc, limit).map_err(err_str)?)
        }
        "dossier_ack_sync_changes" => {
            let ids: Option<Vec<i64>> = opt_typed(&args, "ids", "ids")?;
            let root_id = opt_i64(&args, "rootId", "root_id");
            to_json(webdav_sync::ack_sync_changes(&cfg, ids, root_id).map_err(err_str)?)
        }
        "app_get_update_config" => to_json(updater::load_updater_config(&cfg)),
        "app_save_update_config" => {
            let input: SaveUpdaterConfigInput = req_typed(&args, "input", "input")?;
            to_json(updater::save_updater_config(&cfg, input).map_err(err_str)?)
        }
        "app_check_update" => to_json(updater::check_for_update(&cfg).await.map_err(err_str)?),
        "app_install_update" => {
            let (mut res, _) = updater::install_update(&cfg, |_| {}).await.map_err(err_str)?;
            res.will_relaunch = false;
            to_json(res)
        }
        _ => Err(format!("dev_bridge 未实现的命令: {cmd}")),
    }
}

fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("txt") | Some("md") | Some("csv") | Some("json") | Some("log") => {
            "text/plain; charset=utf-8"
        }
        _ => "application/octet-stream",
    }
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.shutdown().await;
}

async fn handle_client(mut stream: TcpStream, ctx: Arc<BridgeContext>) {
    let mut buf = Vec::with_capacity(8192);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        match stream.read(&mut tmp).await {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
                if buf.len() > 64 * 1024 {
                    write_http_response(&mut stream, "431 Request Header Fields Too Large", "text/plain", b"header too large", &[]).await;
                    return;
                }
            }
            Err(_) => return,
        }
    }

    let (method, target, content_length) = {
        let header_str = String::from_utf8_lossy(&buf[..header_end]);
        let mut lines = header_str.lines();
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let m = parts.next().unwrap_or("GET").to_string();
        let t = parts.next().unwrap_or("/").to_string();

        let mut cl: usize = 0;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    cl = v.trim().parse::<usize>().unwrap_or(0);
                }
            }
        }
        (m, t, cl)
    };
    let method = method.as_str();
    let target = target.as_str();
    if content_length > 32 * 1024 * 1024 {
        write_http_response(&mut stream, "413 Payload Too Large", "text/plain", b"too large", &[]).await;
        return;
    }

    while buf.len() < header_end + content_length {
        match stream.read(&mut tmp).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let body = &buf[header_end..(header_end + content_length).min(buf.len())];

    if method == "OPTIONS" {
        write_http_response(&mut stream, "204 No Content", "text/plain", b"", &[]).await;
        return;
    }

    if method == "GET" && target.starts_with("/health") {
        let cfg = ctx.app_state.config_snapshot();
        let payload = serde_json::to_vec(&json!({
            "ok": true,
            "sandboxMode": cfg.sandbox_mode,
            "casyDataDir": cfg.casy_data_dir.to_string_lossy(),
        }))
        .unwrap_or_default();
        write_http_response(&mut stream, "200 OK", "application/json; charset=utf-8", &payload, &[]).await;
        return;
    }

    if method == "GET" && target.starts_with("/asset") {
        let parsed = Url::parse(&format!("http://localhost{target}"));
        let req_path = parsed
            .ok()
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == "path")
                    .map(|(_, v)| v.to_string())
            })
            .unwrap_or_default();

        if req_path.trim().is_empty() {
            write_http_response(&mut stream, "400 Bad Request", "text/plain", b"missing path", &[]).await;
            return;
        }
        let cfg = ctx.app_state.config_snapshot();
        let Ok(canon) = std::fs::canonicalize(&req_path) else {
            write_http_response(&mut stream, "404 Not Found", "text/plain", b"file not found", &[]).await;
            return;
        };
        let allowed_roots = [
            std::fs::canonicalize(&cfg.casy_data_dir).ok(),
            std::fs::canonicalize(&cfg.reports_dir).ok(),
            std::fs::canonicalize(std::env::temp_dir()).ok(),
        ];
        if !allowed_roots
            .iter()
            .flatten()
            .any(|root| canon.starts_with(root))
        {
            write_http_response(&mut stream, "403 Forbidden", "text/plain", b"forbidden path", &[]).await;
            return;
        }
        match std::fs::read(&canon) {
            Ok(bytes) => {
                let mime = mime_for_path(&canon);
                write_http_response(
                    &mut stream,
                    "200 OK",
                    mime,
                    &bytes,
                    &[("Content-Disposition", "inline")],
                )
                .await;
            }
            Err(_) => {
                write_http_response(&mut stream, "404 Not Found", "text/plain", b"read failed", &[]).await;
            }
        }
        return;
    }

    if method == "POST" && target.starts_with("/invoke") {
        let req: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => {
                let err = serde_json::to_vec(&json!({ "ok": false, "error": format!("JSON 解析失败: {e}") })).unwrap_or_default();
                write_http_response(&mut stream, "400 Bad Request", "application/json; charset=utf-8", &err, &[]).await;
                return;
            }
        };
        let cmd = req.get("cmd").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let args = req.get("args").cloned().unwrap_or_else(|| json!({}));
        match dispatch_rpc(&cmd, args, &ctx).await {
            Ok(data) => {
                let payload = serde_json::to_vec(&json!({ "ok": true, "data": data })).unwrap_or_default();
                write_http_response(&mut stream, "200 OK", "application/json; charset=utf-8", &payload, &[]).await;
            }
            Err(error) => {
                let payload = serde_json::to_vec(&json!({ "ok": false, "error": error })).unwrap_or_default();
                write_http_response(&mut stream, "200 OK", "application/json; charset=utf-8", &payload, &[]).await;
            }
        }
        return;
    }

    write_http_response(&mut stream, "404 Not Found", "text/plain", b"not found", &[]).await;
}

#[tokio::main]
async fn main() {
    if std::env::var("CASY_SANDBOX_MODE").is_err() {
        std::env::set_var("CASY_SANDBOX_MODE", "1");
    }
    if std::env::var("CASY_DATA_DIR").is_err() {
        std::env::set_var("CASY_DATA_DIR", "/tmp/casy-dev-sandbox");
    }
    let cfg = AppConfig::load();
    eprintln!(
        "[dev_bridge] sandbox_mode={} casy_data_dir={}",
        cfg.sandbox_mode,
        cfg.casy_data_dir.display()
    );

    let (dd_queue, dd_fallback) = dadaduck::init_dadaduck_managers_headless(&cfg);
    let _ = dossier::sync_all_dossier_sources(&cfg);
    let app_state = AppState::new(cfg);

    let ctx = Arc::new(BridgeContext {
        app_state,
        dd_queue,
        dd_fallback,
    });

    let port = std::env::var("CASY_DEV_BRIDGE_PORT").unwrap_or_else(|_| "1422".into());
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind dev_bridge at {addr}: {e}"));
    eprintln!("[dev_bridge] listening on http://{addr}");

    loop {
        if let Ok((stream, _)) = listener.accept().await {
            let ctx_clone = ctx.clone();
            tokio::spawn(async move {
                handle_client(stream, ctx_clone).await;
            });
        }
    }
}
