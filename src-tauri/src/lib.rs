pub mod ai;
mod app_log;
pub mod background_jobs;
pub mod processing;
pub mod commands;
pub mod capture_assets;
mod credentials;
pub mod db;
mod deadline;
mod docsy_engine;
pub mod document_pipeline;
pub mod dossier;
mod email;
mod error_code;
mod files;
mod formula;
mod mcp;
pub mod ocr_provider;
mod parse;
// 公开是为了让集成测试能断言"资料真的落在 CASY_TEST_DATA_DIR 指向的隔离目录里"。
// data_root()/documents_root() 是备份恢复、资产路径、迁移升级的共同前提，
// 而这个前提以前只能靠间接推断（比如从 db::get_db_path() 反推），
// 反推式断言在目录结构一变时就悄悄失效——那种失效不报错，只是不再有约束力。
pub mod runtime_paths;
pub mod sync;
mod tray;
pub mod types;
mod watcher;
pub mod workspace_sync;

#[cfg(test)]
mod export_bindings;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8};
use std::sync::Arc;
use tauri::Manager;

/// Global app handle for emitting events from non-command contexts.
static APP_HANDLE: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

pub fn get_app_handle() -> Option<&'static tauri::AppHandle> {
    APP_HANDLE.get()
}

/// Shared state for long-running conversion operations.
pub struct ConversionState {
    pub timed_out: AtomicBool,
    pub response: AtomicU8,
    pub pid: AtomicU64,
}

impl Default for ConversionState {
    fn default() -> Self {
        Self::new()
    }
}

impl ConversionState {
    pub fn new() -> Self {
        Self {
            timed_out: AtomicBool::new(false),
            response: AtomicU8::new(0),
            pid: AtomicU64::new(0),
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _log_guard = app_log::init();
    let conversion_state = Arc::new(ConversionState::new());

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            // **不要在这里挂 `with_handler` 兜底。** 插件对每个已注册快捷键都是
            // "先派发自己的 handler，再派发这个全局 handler"（tauri-plugin-global-shortcut
            // 2.3.2 的 GlobalHotKeyEvent::set_event_handler 里两段都调）。原来这里有一个
            // 无条件发 `tray:clipboard_to_inbox` 的兜底，于是 Cmd+I/E/N/T 每按一次都额外
            // 触发一轮剪贴板捕获 + 跳 /inbox——用户只想记一笔，系统去读了他的剪贴板。
            // 现在每个快捷键只挂自己那一个 handler（见下方 setup 里的注册块）。
            tauri_plugin_global_shortcut::Builder::new().build(),
        )
        .manage(conversion_state)
        .setup(|app| {
            app.manage(runtime_paths::ProfileLock::acquire(&runtime_paths::data_root())?);
            let _ = APP_HANDLE.set(app.handle().clone());
            commands::portable_backup::recover_interrupted_restore()?;
            // 初始化数据库
            let conn = db::open_db()?;
            db::init_db(&conn)?;
            // 捕获资产启动恢复：上次进程留下的一半状态（未提交的暂存文件、
            // 已提交但文件不见的资产）在这里收口。放在 init_db 之后——
            // 表可能刚被这次迁移建出来，空库恢复是 no-op。
            if let Err(error) = db::with_conn(capture_assets::recover_interrupted_captures) {
                log::warn!("捕获资产启动恢复失败（不影响启动）：{error}");
            }
            // 桌面便签窗口恢复（V2 规格 §6.1）。只在用户开了"启动时恢复便签"
            // 时才建窗——默认关，用户没要求过就弹一堆窗是违背产品意图的。
            // Casy 退出后系统不会单独跑便签：这里恢复的窗属于本进程，
            // 进程一退全部消失（规格 §6.1 最后一条）。
            {
                let restored = commands::sticky::restore_sticky_windows_on_launch(app.handle());
                if restored > 0 {
                    log::info!("已恢复 {restored} 个便签窗口");
                }
            }
            // 启动闲时后台任务处理器 (Phase 3 Rust)
            background_jobs::start_background_worker(app.handle().clone());

            // 系统托盘
            tray::setup_tray(app.handle())?;

            // 全局热键: Cmd+Shift+V → 剪贴板到收件箱
            //
            // 用 `on_shortcut` 而不是 `register`：`register(...)?` 在组合键被占用或
            // 没有辅助功能权限时会让整个 setup 失败、主程序起不来（规格 §2.4 明确
            // 不允许）。失败只记日志，热键不生效，程序照常跑。
            {
                use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};
                let shortcut = Shortcut::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::KeyV);
                let handle = app.handle().clone();
                if let Err(error) = app.global_shortcut().on_shortcut(
                    shortcut,
                    move |_app, _shortcut, event| {
                        if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                            let _ = tauri::Emitter::emit(&handle, "tray:clipboard_to_inbox", ());
                        }
                    },
                ) {
                    log::warn!("注册全局热键 Cmd+Shift+V 失败（不影响启动）：{error}");
                }
            }

            // 全局热键: Cmd+I → 速记入袋（设计哲学 §10）
            {
                use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};
                let shortcut = Shortcut::new(Some(Modifiers::SUPER), Code::KeyI);
                let handle = app.handle().clone();
                let _ =
                    app.global_shortcut()
                        .on_shortcut(shortcut, move |_app, _shortcut, event| {
                            if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                                let _ =
                                    tauri::Emitter::emit(&handle, "global:quick_capture", "note");
                            }
                        });
            }

            // 全局热键: Cmd+E → 新日程入袋
            {
                use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};
                let shortcut = Shortcut::new(Some(Modifiers::SUPER), Code::KeyE);
                let handle = app.handle().clone();
                let _ =
                    app.global_shortcut()
                        .on_shortcut(shortcut, move |_app, _shortcut, event| {
                            if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                                let _ =
                                    tauri::Emitter::emit(&handle, "global:quick_capture", "event");
                            }
                        });
            }

            // 全局热键: Cmd+N → 新笔记入袋
            {
                use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};
                let shortcut = Shortcut::new(Some(Modifiers::SUPER), Code::KeyN);
                let handle = app.handle().clone();
                let _ =
                    app.global_shortcut()
                        .on_shortcut(shortcut, move |_app, _shortcut, event| {
                            if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                                let _ =
                                    tauri::Emitter::emit(&handle, "global:quick_capture", "note");
                            }
                        });
            }

            // 全局热键: Cmd+T → 新任务入袋（设计哲学 §10）
            {
                use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};
                let shortcut = Shortcut::new(Some(Modifiers::SUPER), Code::KeyT);
                let handle = app.handle().clone();
                let _ =
                    app.global_shortcut()
                        .on_shortcut(shortcut, move |_app, _shortcut, event| {
                            if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                                let _ =
                                    tauri::Emitter::emit(&handle, "global:quick_capture", "task");
                            }
                        });
            }

            // 文件夹监听: ~/Documents/Casy/inbox/
            // start 返回持有所有权的 RecommendedWatcher，交给 managed state 保管；
            // 应用退出时随状态一起被 drop（macOS 上 Drop 会停掉 FSEvents 监听线程），
            // 不再用 std::mem::forget 泄漏。
            match watcher::start_inbox_watcher() {
                Ok(watcher) => {
                    processing::service("inbox","收件箱目录监听","waiting","等待新文件",None);
                    app.manage(watcher::InboxWatcherState::new(watcher));
                }
                Err(e) => {
                    processing::service("inbox","收件箱目录监听","failed","启动失败",Some(&e.to_string()));
                    log::warn!("收件箱文件夹监听启动失败: {}", e);
                }
            }

            // MCP Server（设计哲学 §11.11）：只读数据接口，绑定 127.0.0.1:37877
            // settings 表 mcp_server_enabled（默认 'true'），绑定失败只记日志不 panic
            {
                let mcp_enabled = db::get_setting(&conn, "mcp_server_enabled")
                    .ok()
                    .flatten()
                    .map(|v| v != "false")
                    .unwrap_or(true);
                if mcp_enabled {
                    tauri::async_runtime::spawn(async {
                        if let Err(e) = mcp::server::run().await {
                            processing::service("mcp","本地 MCP 服务","failed","启动失败",Some(&e.to_string()));
                            log::error!("MCP server 未启动: {}", e);
                        }
                    });
                } else {
                    processing::service("mcp","本地 MCP 服务","disabled","设置已禁用",None);
                    log::info!("MCP server 已禁用（settings.mcp_server_enabled=false）");
                }
            }

            // Credential migration is an explicit settings action, never a startup task.

            // IMAP 邮件监听自启（S-7）：只要配置了启用的 IMAP 账号就启动监听，
            // 启动时会在 email::start 内做一次真实连通性探测；失败只记日志不阻断
            // 应用启动（与收件箱目录监听 / MCP server 同一模式）。
            tauri::async_runtime::spawn(async {
                match email::load_enabled_accounts() {
                    Ok(accounts) if accounts.is_empty() => {
                        log::info!("未配置 IMAP 账号，跳过邮件监听自启");
                    }
                    Ok(_) => {
                        if let Err(e) = email::start_email_monitor().await {
                            processing::service("email","邮件监听","failed","启动失败",Some(&e.to_string()));
                            log::warn!("IMAP 邮件监听自启失败: {}", e);
                        }
                    }
                    Err(e) => log::warn!("读取 IMAP 账号失败，跳过邮件监听自启: {}", e),
                }
            });

            // 恢复飞书自动推送状态并启动后台 watcher
            {
                let conn = db::open_db()?;
                if let Ok(Some(enabled_str)) = db::get_setting(&conn, "feishu_auto_push_enabled") {
                    if enabled_str == "true" {
                        sync::feishu::get_auto_push_manager().set_enabled(true);
                        log::info!("飞书自动推送已恢复启用");
                    }
                }
                // 启动 watch 通道监听（无论是否启用，task 始终运行等待信号）
                sync::feishu::start_auto_push_watcher();
            }

            // 启动每日期限重算定时器（每天 00:01）
            tauri::async_runtime::spawn(async {
                deadline_recalc_scheduler().await;
            });

            // 自动报表调度（设计哲学 §11.3）
            // 每天 08:00 生成早报；每周日 21:00 生成周报
            tauri::async_runtime::spawn(async {
                daily_brief_scheduler().await;
            });
            tauri::async_runtime::spawn(async {
                weekly_report_scheduler().await;
            });

            // 决策复核调度（设计哲学 §11.7）：每日 08:30（早报之后）
            tauri::async_runtime::spawn(async {
                decision_review_scheduler().await;
            });

            // 数据蒸馏调度（设计哲学 §11.10）：每周日 23:00 清理 + 提炼
            tauri::async_runtime::spawn(async {
                distillation_scheduler().await;
            });

            // 隐性关联学习调度（设计哲学 §3.2 通道 B）：每周六 22:00
            // （错开周日 21:00 周报 / 23:00 蒸馏）
            tauri::async_runtime::spawn(async {
                insights_scheduler().await;
            });

            // 启动提醒引擎（每 5 分钟检查期限/开庭/任务规则）
            // 幂等：引擎内部 running 标志保证单实例
            tauri::async_runtime::spawn(async move {
                match commands::reminder::start_reminder_engine(Some(300)).await {
                    Ok(_) => log::info!("提醒引擎已在启动时拉起"),
                    Err(e) => log::warn!("提醒引擎启动失败: {}", e),
                }
            });

            Ok(())
        })
        .invoke_handler(commands::build_handler())
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                use tauri::Manager;
                let windows = app.webview_windows();
                if !windows.is_empty() {
                    api.prevent_exit();
                    for window in windows.values() {
                        let _ = window.close();
                    }
                }
            }
        });
}

/// 每日期限重算定时器
/// 每天 00:01 自动重算所有活跃案件的期限
async fn deadline_recalc_scheduler() {
    use tokio::time::{sleep, Duration};

    loop {
        // 计算距离下一个 00:01 的等待时间
        let now = chrono::Local::now();
        let today_target = now.date_naive().and_hms_opt(0, 1, 0).unwrap_or_else(|| {
            now.date_naive()
                .and_hms_opt(0, 0, 0)
                .unwrap_or(now.naive_local())
        });

        let wait_duration = if now.naive_local().time()
            < chrono::NaiveTime::from_hms_opt(0, 1, 0).unwrap_or(
                chrono::NaiveTime::from_hms_opt(0, 0, 0).unwrap_or(now.naive_local().time()),
            ) {
            // 还没到今天的 00:01，等到今天
            (today_target - now.naive_local())
                .to_std()
                .unwrap_or(Duration::from_secs(3600))
        } else {
            // 已经过了今天的 00:01，等到明天
            let tomorrow = now.date_naive().succ_opt().unwrap_or(now.date_naive());
            let tomorrow_run = tomorrow
                .and_hms_opt(0, 1, 0)
                .unwrap_or_else(|| tomorrow.and_hms_opt(0, 0, 0).unwrap_or(now.naive_local()));
            (tomorrow_run - now.naive_local())
                .to_std()
                .unwrap_or(Duration::from_secs(86400))
        };

        log::info!(
            "期限重算定时器已启动，下次运行: {}",
            now + chrono::Duration::from_std(wait_duration).unwrap_or_default()
        );

        processing::service("deadlines","每日期限重算","waiting",&format!("下次检查：{}",now + chrono::Duration::from_std(wait_duration).unwrap_or_default()),None);
        sleep(wait_duration).await;

        // 执行期限重算
        let activity=processing::Activity::start("scheduled","每日期限重算");
        let result=recalc_all_deadlines();
        activity.finish(&result);
        match result {
            Ok(count) => {
                log::info!("每日期限重算完成，处理 {} 个案件", count);
            }
            Err(e) => {
                log::error!("每日期限重算失败: {}", e);
            }
        }
    }
}

/// 重算所有活跃案件的期限
fn recalc_all_deadlines() -> anyhow::Result<usize> {
    let conn = db::open_db()?;
    let engine = deadline::engine::DeadlineEngine::new(&conn)?;

    // 计算所有活跃案件的期限预警
    let warnings = engine.generate_all_warnings(&conn)?;
    let count = warnings.len();

    // 逾期行为事件（设计哲学 §11.9：overdue 事件支撑延期模式分析，去重按天）
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let _ = record_overdue_events(&conn, &today);

    log::debug!("期限重算完成，共 {} 条预警", count);

    Ok(count)
}

/// 为逾期未完成任务写 overdue 行为事件（同日去重）
fn record_overdue_events(conn: &rusqlite::Connection, today: &str) -> anyhow::Result<usize> {
    let overdue_tasks: Vec<(String, String)> = conn
        .prepare("SELECT id, due_date FROM tasks WHERE completed = 0 AND due_date IS NOT NULL AND due_date < ?1 AND deleted_at IS NULL")?
        .query_map(rusqlite::params![today], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut written = 0;
    for (task_id, due_date) in overdue_tasks {
        let already: i64 = conn.query_row(
            "SELECT COUNT(*) FROM task_events WHERE task_id = ?1 AND event_type = 'overdue' AND date(occurred_at) = ?2",
            rusqlite::params![task_id, today],
            |r| r.get(0),
        )?;
        if already == 0 {
            let payload = serde_json::json!({ "dueDate": due_date });
            conn.execute(
                "INSERT INTO task_events (id, task_id, event_type, occurred_at, payload, actor) VALUES (?1, ?2, 'overdue', ?3, ?4, 'system')",
                rusqlite::params![db::new_id(), task_id, db::now_local(), serde_json::to_string(&payload).unwrap_or_default()],
            )?;
            written += 1;
        }
    }
    if written > 0 {
        log::info!("逾期行为事件已记录: {} 条", written);
    }
    Ok(written)
}

/// 计算到下一个触发点的等待时长
/// weekday 为 None 表示每天触发，Some 表示每周固定星期几触发
fn next_trigger_delay(
    weekday: Option<chrono::Weekday>,
    hour: u32,
    minute: u32,
) -> std::time::Duration {
    use chrono::Datelike;
    use tokio::time::Duration;

    let now = chrono::Local::now();
    let days_ahead: i64 = match weekday {
        Some(wd) => {
            (wd.num_days_from_monday() as i64 - now.weekday().num_days_from_monday() as i64 + 7) % 7
        }
        None => 0,
    };

    let target_date = now.date_naive() + chrono::Duration::days(days_ahead);
    let mut target = target_date.and_hms_opt(hour, minute, 0).unwrap_or_else(|| {
        target_date
            .and_hms_opt(0, 0, 0)
            .unwrap_or(now.naive_local())
    });

    // 今天的触发点已过 → 推到下一周期
    if target <= now.naive_local() {
        let step = if weekday.is_some() { 7 } else { 1 };
        let next_date = target_date + chrono::Duration::days(step);
        target = next_date
            .and_hms_opt(hour, minute, 0)
            .unwrap_or_else(|| next_date.and_hms_opt(0, 0, 0).unwrap_or(now.naive_local()));
    }

    (target - now.naive_local())
        .to_std()
        .unwrap_or(Duration::from_secs(3600))
}

/// 每日早报调度：每天 08:00 自动生成（失败只记日志不 panic）
async fn daily_brief_scheduler() {
    use tokio::time::sleep;

    loop {
        let wait = next_trigger_delay(None, 8, 0);
        log::info!("每日早报定时器已启动，下次运行: {:?}", wait);
        processing::service("daily","每日早报","waiting",&format!("下次检查：{}",chrono::Local::now() + chrono::Duration::from_std(wait).unwrap_or_default()),None);
        sleep(wait).await;
        let activity=processing::Activity::start("scheduled","每日早报");

        // 先规则版落库（确定性数据一定在），再尝试叙事层覆盖 content（§11.3 / §12.5）
        let result = db::open_db().and_then(|conn| {
            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
            ai::reports::generate_daily_brief(&conn, &today)
        });

        let mut activity_error=result.as_ref().err().map(ToString::to_string);
        match result {
            Ok(_) => {
                log::info!("每日早报自动生成完成");
                let today = chrono::Local::now().format("%Y-%m-%d").to_string();
                let narrative = ai::reports::try_narrative_layer("daily", &today, "daily_brief_narrative")
                    .await;
                if let Err(e)=narrative { activity_error=Some(e.to_string()); }
            }
            Err(e) => log::error!("每日早报自动生成失败: {}", e),
        }
        activity.finish(&activity_error.map_or(Ok(()),Err));
    }
}

/// 每周总结调度：每周日 21:00 自动生成（失败只记日志不 panic）
async fn weekly_report_scheduler() {
    use tokio::time::sleep;

    loop {
        let wait = next_trigger_delay(Some(chrono::Weekday::Sun), 21, 0);
        log::info!("每周总结定时器已启动，下次运行: {:?}", wait);
        processing::service("weekly","每周总结","waiting",&format!("下次检查：{}",chrono::Local::now() + chrono::Duration::from_std(wait).unwrap_or_default()),None);
        sleep(wait).await;
        let activity=processing::Activity::start("scheduled","每周总结");

        let result = db::open_db().and_then(|conn| ai::reports::generate_weekly_summary(&conn));

        let mut activity_error=result.as_ref().err().map(ToString::to_string);
        match result {
            Ok(summary) => {
                log::info!("每周总结自动生成完成");
                // 先规则版落库，再尝试叙事层覆盖（§11.3 / §12.5）
                let narrative = ai::reports::try_narrative_layer(
                    "weekly",
                    &summary.week_start,
                    "weekly_brief_narrative",
                )
                .await;
                if let Err(e)=narrative { activity_error=Some(e.to_string()); }
            }
            Err(e) => log::error!("每周总结自动生成失败: {}", e),
        }
        activity.finish(&activity_error.map_or(Ok(()),Err));
    }
}

/// 决策复核调度（设计哲学 §11.7）：每日 08:30（早报之后）检查到期决策，
/// 有待复核决策时向前端 emit 'decision:review-due' 事件（照 reminder 模块的通知模式）
async fn decision_review_scheduler() {
    use tokio::time::sleep;

    loop {
        let wait = next_trigger_delay(None, 8, 30);
        log::info!("决策复核定时器已启动，下次运行: {:?}", wait);
        processing::service("decisions","决策复核","waiting",&format!("下次检查：{}",chrono::Local::now() + chrono::Duration::from_std(wait).unwrap_or_default()),None);
        sleep(wait).await;
        let activity=processing::Activity::start("scheduled","决策复核");

        let result =
            db::open_db().and_then(|conn| commands::decisions::pending_decision_reviews(&conn));

        activity.finish(&result);
        match result {
            Ok(pending) if !pending.is_empty() => {
                log::info!("有 {} 条决策到期待复核", pending.len());
                if let Some(handle) = get_app_handle() {
                    let _ = tauri::Emitter::emit(
                        handle,
                        "decision:review-due",
                        serde_json::json!({
                            "count": pending.len(),
                            "decisions": pending,
                            "at": db::now_local(),
                        }),
                    );
                }
            }
            Ok(_) => {}
            Err(e) => log::error!("决策复核检查失败: {}", e),
        }
    }
}

/// 数据蒸馏调度：每周日 23:00 自动清理 + 提炼（失败只记日志不 panic）
async fn distillation_scheduler() {
    use tokio::time::sleep;

    loop {
        let wait = next_trigger_delay(Some(chrono::Weekday::Sun), 23, 0);
        log::info!("数据蒸馏定时器已启动，下次运行: {:?}", wait);
        processing::service("distillation","数据蒸馏","waiting",&format!("下次检查：{}",chrono::Local::now() + chrono::Duration::from_std(wait).unwrap_or_default()),None);
        sleep(wait).await;
        let activity=processing::Activity::start("scheduled","数据蒸馏");

        let result = db::open_db().and_then(|conn| ai::distillation::run_distillation(&conn));

        activity.finish(&result);
        match result {
            Ok(r) => log::info!(
                "数据蒸馏完成：清理 {} 条，新增候选 {} 条，合并 {} 条，陈旧 {} 条，归档 {} 条",
                r.cleaned_count,
                r.inserted_count,
                r.merged_count,
                r.stale_count,
                r.archived_count
            ),
            Err(e) => log::error!("数据蒸馏失败: {}", e),
        }
    }
}

/// 隐性关联学习调度（设计哲学 §3.2 通道 B）：每周六 22:00 生成关联洞察
/// （失败只记日志不 panic；AI 未配置时静默跳过）
async fn insights_scheduler() {
    use tokio::time::sleep;

    loop {
        let wait = next_trigger_delay(Some(chrono::Weekday::Sat), 22, 0);
        log::info!("隐性关联学习定时器已启动，下次运行: {:?}", wait);
        processing::service("insights","关联洞察","waiting",&format!("下次检查：{}",chrono::Local::now() + chrono::Duration::from_std(wait).unwrap_or_default()),None);
        sleep(wait).await;
        let activity=processing::Activity::start("scheduled","关联洞察");

        // generate_relation_insights 内部会起独立 runtime 调 async AI，
        // 必须放到阻塞线程执行（照 inbox.rs 的 Runtime::new().block_on 模式）
        let result = tauri::async_runtime::spawn_blocking(|| {
            db::open_db().and_then(|conn| ai::insights::generate_relation_insights(&conn))
        })
        .await;

        let result=result.map_err(|e|anyhow::anyhow!(e)).and_then(|r|r);
        activity.finish(&result);
        match result {
            Ok((n, degraded)) => {
                if degraded {
                    log::warn!("隐性关联学习降级完成（AI 未配置或调用失败）：新增洞察 {} 条", n);
                } else {
                    log::info!("隐性关联学习完成：新增洞察 {} 条", n);
                }
            }
            Err(e) => log::error!("隐性关联学习失败: {}", e),
        }
    }
}
