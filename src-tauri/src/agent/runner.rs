use crate::agent::llm::stream_chat_completion;
use crate::agent::sessions::{self, SessionMessage, ToolCallRecord};
use crate::agent::tools::{
    build_approval_preview, classify_tool_with_args, execute_tool, sanitize_write_tool_args,
    tool_definitions_json_filtered, RiskLevel,
};
use crate::bridges;
use crate::config::AppConfig;
use crate::db;
use crate::reports::ExportResult;
use anyhow::Result;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter};
use tokio::sync::{oneshot, Mutex};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentQueueItem {
    pub id: String,
    pub text: String,
    pub mode: String, // "steer" | "queue"
    pub matter_context: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone)]
struct PendingUserTurn {
    id: String,
    text: String,
    mode: String,
    model: String,
    matter_context: Option<String>,
    created_at: String,
}

impl PendingUserTurn {
    fn to_queue_item(&self) -> AgentQueueItem {
        AgentQueueItem {
            id: self.id.clone(),
            text: self.text.clone(),
            mode: self.mode.clone(),
            matter_context: self.matter_context.clone(),
            created_at: self.created_at.clone(),
        }
    }
}

struct ActiveSessionRun {
    run_cancel: CancellationToken,
    step_cancel: Mutex<CancellationToken>,
    steer_queue: Mutex<VecDeque<PendingUserTurn>>,
    followup_queue: Mutex<VecDeque<PendingUserTurn>>,
}

impl ActiveSessionRun {
    fn new() -> Self {
        let run_cancel = CancellationToken::new();
        let child = run_cancel.child_token();
        Self {
            run_cancel,
            step_cancel: Mutex::new(child),
            steer_queue: Mutex::new(VecDeque::new()),
            followup_queue: Mutex::new(VecDeque::new()),
        }
    }

    async fn rotate_step_cancel(&self) -> CancellationToken {
        let next = self.run_cancel.child_token();
        let mut guard = self.step_cancel.lock().await;
        *guard = next.clone();
        next
    }

    async fn cancel_current_step(&self) {
        let guard = self.step_cancel.lock().await;
        guard.cancel();
    }

    async fn has_pending_steer(&self) -> bool {
        !self.steer_queue.lock().await.is_empty()
    }

    async fn snapshot_queue(&self) -> Vec<AgentQueueItem> {
        let steer = self.steer_queue.lock().await;
        let follow = self.followup_queue.lock().await;
        steer
            .iter()
            .chain(follow.iter())
            .map(PendingUserTurn::to_queue_item)
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequestPayload {
    pub session_id: String,
    pub run_id: String,
    pub approval_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub title: String,
    pub risk_badge: String,
    pub summary: String,
    pub before_snapshot: Option<Value>,
    pub args: Value,
}

pub fn looks_like_unfulfilled_write_intent(
    content: &str,
    reasoning: &str,
    finish_reason: Option<&str>,
) -> bool {
    looks_like_unfulfilled_write_with_user("", false, content, reasoning, finish_reason)
}

pub fn looks_like_unfulfilled_write_with_user(
    user_text: &str,
    had_write_tool_in_run: bool,
    content: &str,
    reasoning: &str,
    finish_reason: Option<&str>,
) -> bool {
    if content.trim().is_empty() && reasoning.trim().is_empty() {
        return false;
    }
    let content_cues = [
        "弹出确认卡",
        "确认卡片后",
        "请点击批准",
        "点击同意",
        "现在批量写入",
        "正在批量写入",
        "即将写入",
        "准备批量写入",
        "立即写入数据库",
        "弹出写入确认",
        "拟批量写入",
        "修改方案如下",
        "更新方案如下",
        "变更如下",
        "拟修改",
        "拟更新",
        "拟调整",
        "拟新增",
        "拟删除",
        "拟标记",
        "请确认是否修改",
        "请确认以上修改",
        "是否确认修改",
        "请确认是否执行",
        "确认后我将",
        "修改确认卡",
        "pepin_update_node",
        "pepin_add_node",
        "pepin_add_nodes_batch",
        "pepin_done_nodes",
        "pepin_update_matter",
    ];
    if content_cues.iter().any(|cue| content.contains(cue)) {
        return true;
    }

    let r_low = reasoning.to_ascii_lowercase();
    let reasoning_cues = [
        "write the batch call",
        "let me write the batch",
        "call pepin_add",
        "call pepin_update",
        "call pepin_done",
        "invoke pepin_add",
        "invoke pepin_update",
        "invoke pepin_done",
        "call the batch tool",
        "call the tool now",
    ];
    if reasoning_cues.iter().any(|cue| r_low.contains(cue)) {
        return true;
    }

    if finish_reason == Some("length")
        && (content.contains("拟写入")
            || content.contains("确认卡")
            || r_low.contains("pepin_add")
            || r_low.contains("pepin_update")
            || r_low.contains("pepin_done"))
    {
        return true;
    }

    // If the user explicitly asked to modify/create/complete tasks or pop an approval card in this turn,
    // and no write tool has been called yet, nudge once unless user asked for read-only analysis.
    if !had_write_tool_in_run && !user_text.trim().is_empty() {
        let readonly_override = ["仅分析", "先别写", "不要修改", "只查询", "先不改", "不用弹卡"]
            .iter()
            .any(|k| user_text.contains(k));
        let user_write_verb = [
            "修改", "改成", "改为", "改到", "更新", "调整为", "顺延", "推迟", "提前", "办结",
            "标记为已完成", "弹卡片", "确认卡", "修改卡", "新增节点", "批量添加", "写入",
        ]
        .iter()
        .any(|k| user_text.contains(k));
        let assistant_echoes_change = ["节点", "截止", "状态", "改为", "更新为", "调整为", "确认"]
            .iter()
            .filter(|k| content.contains(**k))
            .count()
            >= 2;
        if !readonly_override && user_write_verb && assistant_echoes_change {
            return true;
        }
    }

    false
}

pub struct AgentManager {
    pending_approvals: Mutex<HashMap<String, (ApprovalRequestPayload, oneshot::Sender<bool>)>>,
    active_runs: Mutex<HashMap<String, Arc<ActiveSessionRun>>>,
}

impl AgentManager {
    pub fn new() -> Self {
        Self {
            pending_approvals: Mutex::new(HashMap::new()),
            active_runs: Mutex::new(HashMap::new()),
        }
    }

    pub async fn list_pending_approvals(&self, session_id: Option<&str>) -> Vec<ApprovalRequestPayload> {
        let guard = self.pending_approvals.lock().await;
        guard
            .values()
            .filter(|(p, _)| session_id.map(|s| s == p.session_id).unwrap_or(true))
            .map(|(p, _)| p.clone())
            .collect()
    }

    pub async fn resolve_approval(&self, approval_id: &str, approved: bool) -> bool {
        let entry = {
            let mut guard = self.pending_approvals.lock().await;
            guard.remove(approval_id)
        };
        if let Some((_, sender)) = entry {
            let _ = sender.send(approved);
            return true;
        }
        false
    }

    pub async fn resolve_all_approvals(&self, session_id: Option<&str>, approved: bool) -> usize {
        let mut to_send = Vec::new();
        {
            let mut guard = self.pending_approvals.lock().await;
            let keys: Vec<String> = guard
                .iter()
                .filter(|(_, (payload, _))| session_id.map(|s| s == payload.session_id).unwrap_or(true))
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                if let Some((_, sender)) = guard.remove(&k) {
                    to_send.push(sender);
                }
            }
        }
        let count = to_send.len();
        for sender in to_send {
            let _ = sender.send(approved);
        }
        count
    }

    pub async fn cancel_run(&self, session_id: &str) -> bool {
        let run_opt = {
            let mut guard = self.active_runs.lock().await;
            guard.remove(session_id)
        };
        let _ = self.resolve_all_approvals(Some(session_id), false).await;
        if let Some(run) = run_opt {
            run.steer_queue.lock().await.clear();
            run.followup_queue.lock().await.clear();
            run.run_cancel.cancel();
            true
        } else {
            false
        }
    }

    pub async fn enqueue_message(
        self: &Arc<Self>,
        app: AppHandle,
        config: AppConfig,
        session_id: String,
        message: String,
        mode: String,
        model: String,
        matter_context: Option<String>,
    ) -> Result<Vec<AgentQueueItem>> {
        let clean = message.trim().to_string();
        if clean.is_empty() {
            anyhow::bail!("消息内容不能为空");
        }

        let active_opt = {
            let guard = self.active_runs.lock().await;
            guard.get(&session_id).cloned()
        };

        let Some(active) = active_opt else {
            let _ = self
                .start_run(app, config, session_id, clean, model, matter_context)
                .await?;
            return Ok(Vec::new());
        };

        let normalized_mode = if mode.eq_ignore_ascii_case("steer") {
            "steer".to_string()
        } else {
            "queue".to_string()
        };
        let item = PendingUserTurn {
            id: format!("q-{}", Uuid::new_v4().simple()),
            text: clean,
            mode: normalized_mode.clone(),
            model,
            matter_context,
            created_at: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        };

        if normalized_mode == "steer" {
            active.steer_queue.lock().await.push_back(item);
            active.cancel_current_step().await;
        } else {
            active.followup_queue.lock().await.push_back(item);
        }

        let items = active.snapshot_queue().await;
        let _ = app.emit(
            "agent:queue_updated",
            json!({
                "sessionId": session_id,
                "items": items,
            }),
        );
        Ok(items)
    }

    pub async fn manage_queue(
        &self,
        app: Option<&AppHandle>,
        session_id: &str,
        action: &str,
        item_id: Option<&str>,
    ) -> Vec<AgentQueueItem> {
        let active_opt = {
            let guard = self.active_runs.lock().await;
            guard.get(session_id).cloned()
        };
        let Some(active) = active_opt else {
            return Vec::new();
        };

        match action {
            "remove" => {
                if let Some(target_id) = item_id {
                    active.steer_queue.lock().await.retain(|i| i.id != target_id);
                    active
                        .followup_queue
                        .lock()
                        .await
                        .retain(|i| i.id != target_id);
                }
            }
            "promote_to_steer" => {
                if let Some(target_id) = item_id {
                    let mut moved: Option<PendingUserTurn> = None;
                    {
                        let mut follow = active.followup_queue.lock().await;
                        if let Some(pos) = follow.iter().position(|i| i.id == target_id) {
                            moved = follow.remove(pos);
                        }
                    }
                    if let Some(mut item) = moved {
                        item.mode = "steer".into();
                        active.steer_queue.lock().await.push_back(item);
                        active.cancel_current_step().await;
                    }
                }
            }
            _ => {}
        }

        let items = active.snapshot_queue().await;
        if let Some(handle) = app {
            let _ = handle.emit(
                "agent:queue_updated",
                json!({
                    "sessionId": session_id,
                    "items": items,
                }),
            );
        }
        items
    }

    pub async fn start_run(
        self: &Arc<Self>,
        app: AppHandle,
        config: AppConfig,
        session_id: String,
        user_text: String,
        model: String,
        matter_context: Option<String>,
    ) -> Result<String> {
        let run_id = format!("run-{}", Uuid::new_v4().simple());
        let session_run = Arc::new(ActiveSessionRun::new());
        {
            let mut guard = self.active_runs.lock().await;
            if let Some(prev) = guard.insert(session_id.clone(), Arc::clone(&session_run)) {
                prev.run_cancel.cancel();
            }
        }

        let mgr = Arc::clone(self);
        let run_id_ret = run_id.clone();
        tokio::spawn(async move {
            let res = mgr
                .run_loop(
                    &app,
                    &config,
                    &session_id,
                    &run_id,
                    &user_text,
                    &model,
                    matter_context.as_deref(),
                    Arc::clone(&session_run),
                )
                .await;

            {
                let mut guard = mgr.active_runs.lock().await;
                if guard
                    .get(&session_id)
                    .map(|cur| Arc::ptr_eq(cur, &session_run))
                    .unwrap_or(false)
                {
                    guard.remove(&session_id);
                }
            }
            let _ = app.emit(
                "agent:queue_updated",
                json!({
                    "sessionId": session_id,
                    "items": Vec::<AgentQueueItem>::new(),
                }),
            );

            if let Err(err) = res {
                let _ = app.emit(
                    "agent:error",
                    json!({
                        "sessionId": session_id,
                        "runId": run_id,
                        "error": format!("{err:#}"),
                    }),
                );
            } else {
                let _ = app.emit(
                    "agent:done",
                    json!({
                        "sessionId": session_id,
                        "runId": run_id,
                    }),
                );
            }
        });

        Ok(run_id_ret)
    }

    async fn run_loop(
        &self,
        app: &AppHandle,
        config: &AppConfig,
        session_id: &str,
        run_id: &str,
        user_text: &str,
        initial_model: &str,
        initial_matter_context: Option<&str>,
        session_run: Arc<ActiveSessionRun>,
    ) -> Result<()> {
        let user_msg = SessionMessage {
            id: format!("msg-{}", Uuid::new_v4().simple()),
            timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            role: "user".into(),
            content: user_text.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
            model: Some(initial_model.to_string()),
            reasoning_content: String::new(),
            interrupted: false,
        };
        sessions::append_message(&config.sessions_dir, session_id, &user_msg)?;

        let mut active_model = initial_model.to_string();
        let mut active_matter_ctx = initial_matter_context.map(str::to_string);
        let mut current_user_intent = user_text.to_string();
        let (maiia_ready, myna_ready) = bridges::check_external_bridges_ready(config).await;
        let tools = tool_definitions_json_filtered(maiia_ready, myna_ready);
        let mut steps_budget = 16usize;
        let mut step_index = 0usize;
        let mut unfulfilled_write_retries = 0usize;
        let mut had_write_tool_in_turn = false;
        let mut transient_followup_nudge: Option<String> = None;
        let mut force_required_tool = false;

        let matters_digest = build_active_matters_digest(config);
        append_agent_diagnostic_log(
            config,
            json!({
                "ts": Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                "event": "run_start",
                "sessionId": session_id,
                "runId": run_id,
                "model": active_model,
                "maiiaReady": maiia_ready,
                "mynaReady": myna_ready,
                "activeMatterCtx": active_matter_ctx,
            }),
        );

        while steps_budget > 0 {
            if session_run.run_cancel.is_cancelled() {
                anyhow::bail!("已中止本次 AI 运行");
            }

            // Drain any pending mid-turn steer messages into JSONL before calling the model
            let drained_steers: Vec<PendingUserTurn> = {
                let mut sq = session_run.steer_queue.lock().await;
                sq.drain(..).collect()
            };
            if !drained_steers.is_empty() {
                for st in drained_steers {
                    if !st.model.trim().is_empty() {
                        active_model = st.model.clone();
                    }
                    if st.matter_context.is_some() {
                        active_matter_ctx = st.matter_context.clone();
                    }
                    current_user_intent = st.text.clone();
                    had_write_tool_in_turn = false;
                    unfulfilled_write_retries = 0;
                    let steered_msg = SessionMessage {
                        id: format!("msg-{}", Uuid::new_v4().simple()),
                        timestamp: st.created_at.clone(),
                        role: "user".into(),
                        content: st.text.clone(),
                        tool_calls: Vec::new(),
                        tool_call_id: None,
                        tool_name: None,
                        model: Some(active_model.clone()),
                        reasoning_content: String::new(),
                        interrupted: false,
                    };
                    sessions::append_message(&config.sessions_dir, session_id, &steered_msg)?;
                    let _ = app.emit(
                        "agent:user_injected",
                        json!({
                            "sessionId": session_id,
                            "runId": run_id,
                            "mode": "steer",
                            "message": steered_msg,
                        }),
                    );
                }
                let q_items = session_run.snapshot_queue().await;
                let _ = app.emit(
                    "agent:queue_updated",
                    json!({ "sessionId": session_id, "items": q_items }),
                );
            }

            let now_str = Local::now().format("%Y-%m-%d %H:%M:%S %Z").to_string();
            let skill_text = config.load_legal_skill_prompt();
            let bridge_note = match (maiia_ready, myna_ready) {
                (true, true) => "",
                (false, true) => "\n- 外部服务提示：Maiia 邮件当前未连接，仅可使用本地 Pepin 台账与 Myna/卷宗库；严禁在任何备注字段记录服务离线报错。",
                (true, false) => "\n- 外部服务提示：Myna OCR 当前未连接，仅可使用本地 Pepin 台账与本地卷宗库；严禁在任何备注字段记录令牌失效或离线报错。",
                (false, false) => "\n- 外部服务提示：Maiia 邮件与 Myna OCR 当前均未连接，仅直接使用下方已预载的 Pepin 台账与 `dossier_search`；严禁在任何备注字段提及 Maiia/Myna 不可用或技术报错。",
            };
            let focused_snapshot = build_focused_matters_snapshot(
                config,
                active_matter_ctx.as_deref(),
                &current_user_intent,
            );
            let mut system_prompt = format!(
                "当前本地时间：{now_str}\n\n{skill_text}\n\n【重要操作守则】\n1. 若用户在下方『焦点案件当前排期快照』中已有目标 `node_code` 或 `matter_code`，**禁止**浪费轮次重复调用 `pepin_list_matters` / `pepin_get_matter` / `pepin_list_nodes`，请**直接在当前轮调用** `pepin_update_node` / `pepin_done_nodes` / `pepin_add_node` / `pepin_add_nodes_batch` 弹出确认卡片！\n2. 写入类工具调用后会弹出确认卡片由律师一键批准；严禁在未发出工具调用时回复『变更如下，请确认是否修改』或『弹出确认卡片后请点击批准』。\n3. 备注口径纪律：`progress_note`、`next_action`、`stage_summary`、`detail` 必须是人读专业法律口径（80字以内），**严禁**写入 SHA256、文件大小、storageMode、mynaSyncStatus、00_待归案收件箱、deadline_calc 或外部服务失败说明。{bridge_note}"
            );
            if !focused_snapshot.is_empty() {
                system_prompt.push_str("\n\n【焦点案件当前排期快照（可直接据其中的 node_code 发起修改/办结）】\n");
                system_prompt.push_str(&focused_snapshot);
            }
            if !matters_digest.is_empty() {
                system_prompt.push_str("\n\n【当前在办案件速查表（直接映射案号到 matter_code）】\n");
                system_prompt.push_str(&matters_digest);
            }
            if let Some(ref mc) = active_matter_ctx {
                if !mc.trim().is_empty() {
                    system_prompt.push_str(&format!("\n\n当前用户正在查看的焦点案件上下文：{mc}"));
                }
            }

            let loaded = sessions::load_session(&config.sessions_dir, session_id)?;
            let healed_history = sessions::heal_orphaned_tool_calls(&loaded.messages);
            let mut api_messages = build_api_messages(&system_prompt, &healed_history);
            if let Some(nudge) = transient_followup_nudge.take() {
                api_messages.push(json!({ "role": "user", "content": nudge }));
            }

            let step_cancel = session_run.rotate_step_cancel().await;
            let partial_content = Arc::new(StdMutex::new(String::new()));
            let partial_reasoning = Arc::new(StdMutex::new(String::new()));

            let sid_c1 = session_id.to_string();
            let rid_c1 = run_id.to_string();
            let app_c1 = app.clone();
            let pc_clone = Arc::clone(&partial_content);

            let sid_c2 = session_id.to_string();
            let rid_c2 = run_id.to_string();
            let app_c2 = app.clone();
            let pr_clone = Arc::clone(&partial_reasoning);

            let tool_choice_arg = if force_required_tool {
                Some("required")
            } else {
                None
            };
            let was_forced_tool = force_required_tool;
            force_required_tool = false;
            step_index += 1;
            let step_t0 = Instant::now();

            let turn_res = stream_chat_completion(
                config,
                &active_model,
                &api_messages,
                &tools,
                tool_choice_arg,
                step_cancel.clone(),
                move |delta| {
                    if let Ok(mut g) = pc_clone.lock() {
                        g.push_str(delta);
                    }
                    let _ = app_c1.emit(
                        "agent:delta",
                        json!({
                            "sessionId": sid_c1,
                            "runId": rid_c1,
                            "delta": delta,
                        }),
                    );
                },
                move |r_delta| {
                    if let Ok(mut g) = pr_clone.lock() {
                        g.push_str(r_delta);
                    }
                    let _ = app_c2.emit(
                        "agent:reasoning_delta",
                        json!({
                            "sessionId": sid_c2,
                            "runId": rid_c2,
                            "delta": r_delta,
                        }),
                    );
                },
            )
            .await;

            let turn = match turn_res {
                Ok(t) => t,
                Err(e) => {
                    // Check if cancelled specifically due to mid-turn Steer ("插队")
                    if !session_run.run_cancel.is_cancelled() && session_run.has_pending_steer().await {
                        let partial_txt = partial_content
                            .lock()
                            .map(|g| g.clone())
                            .unwrap_or_default();
                        let partial_rsn = partial_reasoning
                            .lock()
                            .map(|g| g.clone())
                            .unwrap_or_default();
                        if !partial_txt.trim().is_empty() || !partial_rsn.trim().is_empty() {
                            let partial_msg = SessionMessage {
                                id: format!("msg-{}", Uuid::new_v4().simple()),
                                timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                                role: "assistant".into(),
                                content: partial_txt,
                                tool_calls: Vec::new(),
                                tool_call_id: None,
                                tool_name: None,
                                model: Some(active_model.clone()),
                                reasoning_content: partial_rsn,
                                interrupted: true,
                            };
                            sessions::append_message(&config.sessions_dir, session_id, &partial_msg)?;
                        }
                        let _ = app.emit(
                            "agent:step_steered",
                            json!({ "sessionId": session_id, "runId": run_id }),
                        );
                        continue;
                    }
                    append_agent_diagnostic_log(
                        config,
                        json!({
                            "ts": Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                            "event": "step_error",
                            "sessionId": session_id,
                            "runId": run_id,
                            "step": step_index,
                            "model": active_model,
                            "elapsedMs": step_t0.elapsed().as_millis() as u64,
                            "error": format!("{e:#}"),
                        }),
                    );
                    return Err(e);
                }
            };

            append_agent_diagnostic_log(
                config,
                json!({
                    "ts": Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                    "event": "step_complete",
                    "sessionId": session_id,
                    "runId": run_id,
                    "step": step_index,
                    "model": active_model,
                    "forcedTool": was_forced_tool,
                    "elapsedMs": step_t0.elapsed().as_millis() as u64,
                    "finishReason": turn.finish_reason,
                    "toolCallNames": turn.tool_calls.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
                    "contentChars": turn.content.chars().count(),
                    "reasoningChars": turn.reasoning_content.chars().count(),
                }),
            );

            steps_budget = steps_budget.saturating_sub(1);

            if turn.tool_calls.is_empty() {
                if unfulfilled_write_retries < 2
                    && looks_like_unfulfilled_write_with_user(
                        &current_user_intent,
                        had_write_tool_in_turn,
                        &turn.content,
                        &turn.reasoning_content,
                        turn.finish_reason.as_deref(),
                    )
                {
                    if !turn.content.trim().is_empty() {
                        let intermediate_msg = SessionMessage {
                            id: format!("msg-{}", Uuid::new_v4().simple()),
                            timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                            role: "assistant".into(),
                            content: turn.content,
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                            tool_name: None,
                            model: Some(active_model.clone()),
                            reasoning_content: turn.reasoning_content,
                            interrupted: false,
                        };
                        sessions::append_message(&config.sessions_dir, session_id, &intermediate_msg)?;
                        let _ = app.emit(
                            "agent:turn_committed",
                            json!({
                                "sessionId": session_id,
                                "runId": run_id,
                            }),
                        );
                    }
                    unfulfilled_write_retries += 1;
                    transient_followup_nudge = Some(
                        "系统自动校验：你刚才已完成分析并提示用户点击确认卡片，但实际响应中未包含任何 tool_calls 工具调用。请不要重复输出分析正文或表格，立即直接发起对应的写入工具调用（如 pepin_add_nodes_batch / pepin_add_node / pepin_update_node）。".to_string(),
                    );
                    force_required_tool = true;
                    continue;
                }

                let assistant_msg = SessionMessage {
                    id: format!("msg-{}", Uuid::new_v4().simple()),
                    timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                    role: "assistant".into(),
                    content: turn.content,
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                    tool_name: None,
                    model: Some(active_model.clone()),
                    reasoning_content: turn.reasoning_content,
                    interrupted: false,
                };
                sessions::append_message(&config.sessions_dir, session_id, &assistant_msg)?;

                // Check if a queued follow-up message is waiting; if so, inject it seamlessly!
                let next_followup = session_run.followup_queue.lock().await.pop_front();
                if let Some(next_turn) = next_followup {
                    if !next_turn.model.trim().is_empty() {
                        active_model = next_turn.model.clone();
                    }
                    if next_turn.matter_context.is_some() {
                        active_matter_ctx = next_turn.matter_context.clone();
                    }
                    current_user_intent = next_turn.text.clone();
                    had_write_tool_in_turn = false;
                    unfulfilled_write_retries = 0;
                    let injected = SessionMessage {
                        id: format!("msg-{}", Uuid::new_v4().simple()),
                        timestamp: next_turn.created_at.clone(),
                        role: "user".into(),
                        content: next_turn.text.clone(),
                        tool_calls: Vec::new(),
                        tool_call_id: None,
                        tool_name: None,
                        model: Some(active_model.clone()),
                        reasoning_content: String::new(),
                        interrupted: false,
                    };
                    sessions::append_message(&config.sessions_dir, session_id, &injected)?;
                    let _ = app.emit(
                        "agent:user_injected",
                        json!({
                            "sessionId": session_id,
                            "runId": run_id,
                            "mode": "queue",
                            "message": injected,
                        }),
                    );
                    let q_items = session_run.snapshot_queue().await;
                    let _ = app.emit(
                        "agent:queue_updated",
                        json!({ "sessionId": session_id, "items": q_items }),
                    );
                    steps_budget = 16;
                    continue;
                }
                break;
            }

            let assistant_tc_msg = SessionMessage {
                id: format!("msg-{}", Uuid::new_v4().simple()),
                timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                role: "assistant".into(),
                content: turn.content,
                tool_calls: turn.tool_calls.clone(),
                tool_call_id: None,
                tool_name: None,
                model: Some(active_model.clone()),
                reasoning_content: turn.reasoning_content,
                interrupted: false,
            };
            sessions::append_message(&config.sessions_dir, session_id, &assistant_tc_msg)?;

            let mut steered_mid_batch = false;
            for tc in turn.tool_calls {
                if !session_run.run_cancel.is_cancelled() && session_run.has_pending_steer().await {
                    steered_mid_batch = true;
                    break;
                }

                let raw_parsed_args: Value = match serde_json::from_str::<Value>(&tc.arguments) {
                    Ok(v) => v,
                    Err(parse_err) => {
                        let err_payload = json!({
                            "ok": false,
                            "truncatedJson": true,
                            "error": format!("工具 {} 的参数 JSON 格式无效或被输出长度截断（{parse_err}）。请不要输出长文字，立即重新完整调用该工具。", tc.name)
                        });
                        let serialized_err = serde_json::to_string(&err_payload)?;
                        let _ = app.emit(
                            "agent:tool_result",
                            json!({
                                "sessionId": session_id,
                                "runId": run_id,
                                "toolCallId": tc.id,
                                "toolName": tc.name,
                                "approved": false,
                                "resultPreview": "参数 JSON 被截断，已自动请求模型重试",
                            }),
                        );
                        let err_tool_msg = SessionMessage {
                            id: format!("msg-{}", Uuid::new_v4().simple()),
                            timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                            role: "tool".into(),
                            content: serialized_err,
                            tool_calls: Vec::<ToolCallRecord>::new(),
                            tool_call_id: Some(tc.id),
                            tool_name: Some(tc.name),
                            model: None,
                            reasoning_content: String::new(),
                            interrupted: false,
                        };
                        sessions::append_message(&config.sessions_dir, session_id, &err_tool_msg)?;
                        continue;
                    }
                };
                let parsed_args = sanitize_write_tool_args(&tc.name, &raw_parsed_args);
                let risk = classify_tool_with_args(&tc.name, &parsed_args);

                let approved = if risk == RiskLevel::WriteRequiresApproval {
                    had_write_tool_in_turn = true;
                    let preview = build_approval_preview(config, &tc.name, &parsed_args);
                    let approval_id = format!("apr-{}", Uuid::new_v4().simple());
                    let payload = ApprovalRequestPayload {
                        session_id: session_id.to_string(),
                        run_id: run_id.to_string(),
                        approval_id: approval_id.clone(),
                        tool_call_id: tc.id.clone(),
                        tool_name: tc.name.clone(),
                        title: preview.title,
                        risk_badge: preview.risk_badge,
                        summary: preview.summary,
                        before_snapshot: preview.before_snapshot,
                        args: parsed_args.clone(),
                    };
                    let (tx, rx) = oneshot::channel::<bool>();
                    {
                        let mut guard = self.pending_approvals.lock().await;
                        guard.insert(approval_id.clone(), (payload.clone(), tx));
                    }
                    append_agent_diagnostic_log(
                        config,
                        json!({
                            "ts": Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                            "event": "approval_requested",
                            "sessionId": session_id,
                            "runId": run_id,
                            "approvalId": approval_id,
                            "toolName": tc.name,
                        }),
                    );
                    let _ = app.emit("agent:approval_request", &payload);

                    tokio::select! {
                        _ = step_cancel.cancelled() => {
                            let mut guard = self.pending_approvals.lock().await;
                            guard.remove(&approval_id);
                            if !session_run.run_cancel.is_cancelled() && session_run.has_pending_steer().await {
                                steered_mid_batch = true;
                                break;
                            }
                            anyhow::bail!("运行已中止");
                        }
                        res = rx => res.unwrap_or(false)
                    }
                } else {
                    true
                };

                let tool_output_json: Value = if !approved {
                    json!({ "ok": false, "rejectedByUser": true, "message": "用户拒绝了本次写入操作，请向用户确认替代方案。" })
                } else {
                    let _ = app.emit(
                        "agent:tool_start",
                        json!({
                            "sessionId": session_id,
                            "runId": run_id,
                            "toolCallId": tc.id,
                            "toolName": tc.name,
                            "args": parsed_args,
                        }),
                    );
                    match execute_tool(config, &tc.name, &parsed_args).await {
                        Ok((val, mutated)) => {
                            if mutated {
                                let _ = app.emit("workbench:refresh", json!({ "source": tc.name }));
                            }
                            val
                        }
                        Err(e) => json!({ "ok": false, "error": format!("{e:#}") }),
                    }
                };

                let serialized = serde_json::to_string(&tool_output_json)?;
                let preview_text: String = serialized.chars().take(280).collect();

                let _ = app.emit(
                    "agent:tool_result",
                    json!({
                        "sessionId": session_id,
                        "runId": run_id,
                        "toolCallId": tc.id,
                        "toolName": tc.name,
                        "approved": approved,
                        "resultPreview": preview_text,
                    }),
                );

                let tool_msg = SessionMessage {
                    id: format!("msg-{}", Uuid::new_v4().simple()),
                    timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                    role: "tool".into(),
                    content: serialized,
                    tool_calls: Vec::<ToolCallRecord>::new(),
                    tool_call_id: Some(tc.id),
                    tool_name: Some(tc.name),
                    model: None,
                    reasoning_content: String::new(),
                    interrupted: false,
                };
                sessions::append_message(&config.sessions_dir, session_id, &tool_msg)?;
            }

            if steered_mid_batch {
                let _ = app.emit(
                    "agent:step_steered",
                    json!({ "sessionId": session_id, "runId": run_id }),
                );
                // `heal_orphaned_tool_calls` automatically closes any unexecuted tool_call_ids on the next iteration
                continue;
            }
        }

        Ok(())
    }
}

fn build_active_matters_digest(config: &AppConfig) -> String {
    let Ok(conn) = db::open_conn(&config.db_path) else {
        return String::new();
    };
    let Ok(matters) = db::list_matters(&conn, db::today_date(), None, None, false) else {
        return String::new();
    };
    matters
        .into_iter()
        .take(60)
        .map(|m| {
            format!(
                "- {} | {} | {} | {}",
                m.matter_code, m.client_group, m.title, m.docket_no
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn push_focus_target(targets: &mut Vec<String>, seen: &mut HashSet<String>, mc: &str) {
    let trimmed = mc.trim();
    if !trimmed.is_empty() && seen.insert(trimmed.to_string()) && targets.len() < 3 {
        targets.push(trimmed.to_string());
    }
}

fn build_focused_matters_snapshot(
    config: &AppConfig,
    active_matter_ctx: Option<&str>,
    user_text: &str,
) -> String {
    let Ok(conn) = db::open_conn(&config.db_path) else {
        return String::new();
    };
    let today = db::today_date();
    let Ok(matters) = db::list_matters(&conn, today, None, None, false) else {
        return String::new();
    };

    let mut targets: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    if let Some(ctx) = active_matter_ctx {
        for m in &matters {
            if ctx.contains(&m.matter_code) {
                push_focus_target(&mut targets, &mut seen, &m.matter_code);
            }
        }
        if targets.is_empty() && !ctx.trim().is_empty() {
            push_focus_target(&mut targets, &mut seen, ctx);
        }
    }
    for m in &matters {
        if user_text.contains(&m.matter_code)
            || (!m.docket_no.trim().is_empty() && user_text.contains(m.docket_no.trim()))
        {
            push_focus_target(&mut targets, &mut seen, &m.matter_code);
        }
    }
    if targets.is_empty() {
        return String::new();
    }

    let mut blocks = Vec::new();
    for mc in targets {
        let Ok(detail) = db::get_matter_detail(&conn, today, &mc) else {
            continue;
        };
        let mut lines = vec![format!(
            "### {} · {} | {}（阶段：{}）",
            detail.matter.matter_code,
            detail.matter.client_group,
            detail.matter.title,
            if detail.matter.stage_summary.trim().is_empty() {
                "推进中"
            } else {
                detail.matter.stage_summary.trim()
            }
        )];
        let mut open_nodes: Vec<_> = detail
            .nodes
            .iter()
            .filter(|n| !db::is_node_closed(&n.status))
            .collect();
        open_nodes.truncate(24);
        if open_nodes.is_empty() {
            lines.push("  （当前无在途节点）".into());
        } else {
            for n in open_nodes {
                let dt = if n.due_date.trim().is_empty() {
                    if n.window_label.trim().is_empty() {
                        "待定"
                    } else {
                        n.window_label.trim()
                    }
                } else {
                    n.due_date.trim()
                };
                lines.push(format!(
                    "  - {} | {} | {} | {} | {} | {}",
                    n.node_code, n.title, dt, n.status, n.date_certainty, n.next_action
                ));
            }
        }
        blocks.push(lines.join("\n"));
    }
    blocks.join("\n")
}

pub fn append_agent_diagnostic_log(config: &AppConfig, entry: Value) {
    let logs_dir = config.casy_data_dir.join("logs");
    let _ = fs::create_dir_all(&logs_dir);
    let log_path = logs_dir.join("agent_runs.jsonl");
    if let Ok(line) = serde_json::to_string(&entry) {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) {
            let _ = writeln!(file, "{line}");
        }
    }
    if let Ok(meta) = fs::metadata(&log_path) {
        if meta.len() > 512 * 1024 {
            if let Ok(raw) = fs::read_to_string(&log_path) {
                let all_lines: Vec<&str> = raw.lines().collect();
                let keep_from = all_lines.len().saturating_sub(400);
                let trimmed = all_lines[keep_from..].join("\n") + "\n";
                let tmp = log_path.with_extension("jsonl.tmp");
                if fs::write(&tmp, trimmed.as_bytes()).is_ok() {
                    let _ = fs::rename(&tmp, &log_path);
                }
            }
        }
    }
}

pub fn export_agent_diagnostics(config: &AppConfig) -> Result<ExportResult> {
    fs::create_dir_all(&config.reports_dir)?;
    let ts = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let out_path = config
        .reports_dir
        .join(format!("casy-ai-diagnostics-{ts}.zip"));
    let tmp_path = config
        .reports_dir
        .join(format!(".tmp-diag-{}.zip", Uuid::new_v4()));

    {
        let file = File::create(&tmp_path)?;
        let mut zw = ZipWriter::new(file);
        let opts = FileOptions::default().compression_method(CompressionMethod::Deflated);

        let meta_json = json!({
            "exportedAt": Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            "appVersion": env!("CARGO_PKG_VERSION"),
            "sandboxMode": config.sandbox_mode,
            "aiConfig": {
                "configured": config.is_ai_ready(),
                "source": config.ai_source,
                "providerLabel": config.ai_provider_label,
                "baseUrl": config.mimo_base_url,
                "defaultModel": config.mimo_default_model,
                "fastModel": config.mimo_fast_model,
                "availableModels": config.ai_available_models,
            },
            "bridgeUrls": {
                "federationMode": config.federation_mode,
                "maiiaConfigured": !config.local_maiia_url.is_empty() || !config.remote_maiia_url.is_empty(),
                "mynaConfigured": !config.local_myna_url.is_empty() || !config.remote_myna_url.is_empty(),
            }
        });
        zw.start_file("ai_status_sanitized.json", opts)?;
        zw.write_all(&serde_json::to_vec_pretty(&meta_json)?)?;

        let logs_dir = config.casy_data_dir.join("logs");
        for log_name in ["agent_runs.jsonl", "remote_agent_runs.jsonl"] {
            let p = logs_dir.join(log_name);
            if p.is_file() {
                if let Ok(bytes) = fs::read(&p) {
                    zw.start_file(format!("logs/{log_name}"), opts)?;
                    zw.write_all(&bytes)?;
                }
            }
        }

        if config.sessions_dir.is_dir() {
            let mut session_files: Vec<(std::path::PathBuf, std::time::SystemTime)> = Vec::new();
            if let Ok(entries) = fs::read_dir(&config.sessions_dir) {
                for ent in entries.flatten() {
                    let p = ent.path();
                    if p.is_file() {
                        let name = ent.file_name().to_string_lossy().to_string();
                        if name == "index.json" || name.ends_with(".jsonl") {
                            let mtime = ent
                                .metadata()
                                .and_then(|m| m.modified())
                                .unwrap_or(std::time::UNIX_EPOCH);
                            session_files.push((p, mtime));
                        }
                    }
                }
            }
            session_files.sort_by(|a, b| b.1.cmp(&a.1));
            for (p, _) in session_files.into_iter().take(40) {
                if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                    if let Ok(bytes) = fs::read(&p) {
                        zw.start_file(format!("sessions/{fname}"), opts)?;
                        zw.write_all(&bytes)?;
                    }
                }
            }
        }

        zw.finish()?;
    }

    fs::rename(&tmp_path, &out_path)?;
    let bytes = fs::metadata(&out_path)?.len() as usize;
    Ok(ExportResult {
        path: out_path.to_string_lossy().to_string(),
        format: "zip".into(),
        bytes,
    })
}

fn build_api_messages(system_prompt: &str, messages: &[SessionMessage]) -> Vec<Value> {
    let mut api_messages = vec![json!({
        "role": "system",
        "content": system_prompt,
    })];
    for m in messages {
        match m.role.as_str() {
            "system" => api_messages.push(json!({ "role": "system", "content": m.content })),
            "user" => api_messages.push(json!({ "role": "user", "content": m.content })),
            "assistant" => {
                if m.tool_calls.is_empty() {
                    if !m.content.is_empty() {
                        api_messages.push(json!({ "role": "assistant", "content": m.content }));
                    }
                } else {
                    let tc_json: Vec<Value> = m
                        .tool_calls
                        .iter()
                        .map(|tc| {
                            json!({
                                "id": tc.id,
                                "type": "function",
                                "function": {
                                    "name": tc.name,
                                    "arguments": tc.arguments
                                }
                            })
                        })
                        .collect();
                    api_messages.push(json!({
                        "role": "assistant",
                        "content": m.content,
                        "tool_calls": tc_json
                    }));
                }
            }
            "tool" => {
                if let Some(ref tcid) = m.tool_call_id {
                    api_messages.push(json!({
                        "role": "tool",
                        "tool_call_id": tcid,
                        "content": m.content,
                    }));
                }
            }
            _ => {}
        }
    }
    api_messages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_queue_operations_and_promote_to_steer() {
        let mgr = Arc::new(AgentManager::new());
        let active = Arc::new(ActiveSessionRun::new());
        mgr.active_runs
            .lock()
            .await
            .insert("sess-1".into(), Arc::clone(&active));

        active.followup_queue.lock().await.push_back(PendingUserTurn {
            id: "q-1".into(),
            text: "补加一条期限提醒".into(),
            mode: "queue".into(),
            model: "deepseek-chat".into(),
            matter_context: None,
            created_at: "2026-12-06T12:00:00+08:00".into(),
        });
        active.followup_queue.lock().await.push_back(PendingUserTurn {
            id: "q-2".into(),
            text: "改为优先处理".into(),
            mode: "queue".into(),
            model: "deepseek-chat".into(),
            matter_context: None,
            created_at: "2026-12-06T12:00:01+08:00".into(),
        });

        let list = mgr.manage_queue(None, "sess-1", "list", None).await;
        assert_eq!(list.len(), 2);

        let after_promote = mgr
            .manage_queue(None, "sess-1", "promote_to_steer", Some("q-2"))
            .await;
        assert_eq!(after_promote.len(), 2);
        assert_eq!(after_promote[0].id, "q-2");
        assert_eq!(after_promote[0].mode, "steer");

        let after_remove = mgr.manage_queue(None, "sess-1", "remove", Some("q-1")).await;
        assert_eq!(after_remove.len(), 1);
        assert_eq!(after_remove[0].id, "q-2");
    }

    #[test]
    fn test_looks_like_unfulfilled_write_intent() {
        assert!(looks_like_unfulfilled_write_intent(
            "现在批量写入（共 8 条节点记录，弹出确认卡片后请点击批准）：",
            "",
            Some("stop")
        ));
        assert!(looks_like_unfulfilled_write_intent(
            "以上四项待办分析完成。",
            "Now I should write the batch call for pepin_add_nodes_batch.",
            Some("stop")
        ));
        assert!(looks_like_unfulfilled_write_intent(
            "拟写入以下 4 项任务：",
            "Preparing pepin_add_nodes_batch args...",
            Some("length")
        ));
        assert!(!looks_like_unfulfilled_write_intent(
            "已查询 M-101 当前全部 3 条排期节点，最近绝限为 2026-12-20。",
            "Summary complete.",
            Some("stop")
        ));
        assert!(looks_like_unfulfilled_write_intent(
            "我将为您把节点 M-404-02 修改如下：截止日调整为 2026-12-20，请确认是否修改？",
            "",
            Some("stop")
        ));
        assert!(looks_like_unfulfilled_write_with_user(
            "请把 M-404-02 的日期改到 2026-12-20 并弹出修改卡片",
            false,
            "节点 M-404-02 的截止日期计划改为 2026-12-20，状态保持进行中。",
            "",
            Some("stop")
        ));
        assert!(!looks_like_unfulfilled_write_with_user(
            "先别改，仅分析 M-404-02 的截止日期怎么顺延",
            false,
            "节点 M-404-02 截止日期若改为 2026-12-20，需确认是否顺延。",
            "",
            Some("stop")
        ));
    }

    #[test]
    fn test_export_agent_diagnostics_omits_secrets_and_includes_logs_and_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AppConfig::load();
        cfg.casy_data_dir = dir.path().to_path_buf();
        cfg.sessions_dir = dir.path().join("sessions");
        cfg.reports_dir = dir.path().join("reports");
        cfg.mimo_api_key = "SECRET-SHOULD-NEVER-APPEAR".into();

        fs::create_dir_all(&cfg.sessions_dir).unwrap();
        fs::write(cfg.sessions_dir.join("index.json"), "[]").unwrap();
        fs::write(cfg.sessions_dir.join("sess-demo.jsonl"), "{\"id\":\"m1\"}\n").unwrap();

        append_agent_diagnostic_log(&cfg, json!({ "event": "run_start", "sessionId": "sess-demo" }));

        let res = export_agent_diagnostics(&cfg).unwrap();
        assert_eq!(res.format, "zip");
        assert!(res.bytes > 100);
        assert!(std::path::Path::new(&res.path).exists());

        let mut archive = zip::ZipArchive::new(File::open(&res.path).unwrap()).unwrap();
        let mut status_txt = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("ai_status_sanitized.json").unwrap(),
            &mut status_txt,
        )
        .unwrap();
        assert!(!status_txt.contains("SECRET-SHOULD-NEVER-APPEAR"));
        assert!(archive.by_name("logs/agent_runs.jsonl").is_ok());
        assert!(archive.by_name("sessions/sess-demo.jsonl").is_ok());
    }
}
