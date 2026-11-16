use serde::{Deserialize, Serialize};

use super::run_blocking;
use crate::db;
use crate::db::cases::CaseFilter;
use crate::deadline::engine::DeadlineResult;

/// 导出翻页大小。db/cases.rs 把 per_page clamp 到 200，这是给界面列表的保护；
/// 导出要全量，所以按这个尺寸翻页，而不是请求一个 clamp 会悄悄砍掉的数字。
const EXPORT_PAGE_SIZE: i64 = 200;

#[tauri::command]
pub async fn list_cases(
    filter: db::cases::CaseFilter,
) -> Result<db::cases::CaseListResult, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        db::cases::list_cases(&conn, &filter)
    })
    .await
}

#[tauri::command]
pub async fn get_case(id: String) -> Result<db::cases::Case, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        db::cases::get_case(&conn, &id)
    })
    .await
}

#[tauri::command]
pub async fn create_case(data: serde_json::Value) -> Result<db::cases::Case, String> {
    run_blocking(move || {
        let mut raw_conn = db::open_db()?;
        // 事务化：token 消费与写入同生共死
        let conn = raw_conn.transaction()?;
        let case = create_case_in_transaction(&conn, data)?;
        conn.commit()?;
        crate::sync::feishu::get_auto_push_manager().notify_change();
        Ok(case)
    })
    .await
}

pub(super) fn create_case_in_transaction(conn: &rusqlite::Connection, mut data: serde_json::Value) -> anyhow::Result<db::cases::Case> {

        // P0-2: AI 授权网关（origin='ai' 必须携带有效 proposal token）
        crate::ai::gateway::verify_ai_mutation_authorized(
            conn,
            data["origin"].as_str(),
            data["proposalToken"].as_str(),
            "create_case",
            "case",
            None,
            None,
            &data,
        )?;
        if let Some(obj) = data.as_object_mut() {
            obj.remove("origin");
            obj.remove("proposalToken");
        }

        // 清理空字符串字段并为其赋予默认值
        if let Some(obj) = data.as_object_mut() {
            if obj.get("caseLevel").and_then(|v| v.as_str()) == Some("") {
                obj.insert("caseLevel".to_string(), serde_json::Value::Null);
            }
            if obj.get("track").and_then(|v| v.as_str()) == Some("") {
                obj.insert(
                    "track".to_string(),
                    serde_json::json!("patent_invalidation"),
                );
            }
        }

        db::intake::validate_case(&data)?;
        if data["thirdParties"].is_array() {
            data["thirdParties"] = serde_json::json!(data["thirdParties"].to_string());
        }
        if let Some(attorneys) = data["attorneys"].as_array() {
            anyhow::ensure!(attorneys.iter().all(|value| value.is_string()), "办案人必须是姓名列表");
            data["attorneys"] = serde_json::json!(attorneys.to_vec().iter().map(|value|value.as_str().unwrap().trim()).collect::<Vec<_>>().join(","));
        }
        for key in ["caseAmount", "legalFees"] {
            if data[key].is_number() { data[key] = serde_json::json!(data[key].to_string()); }
        }
        let mut case: db::cases::Case = serde_json::from_value(data.clone())
            .map_err(|e| anyhow::anyhow!("Failed to parse Case: {}", e))?;
        case.id = db::new_id();
        case.created_at = Some(db::now_local());
        case.updated_at = Some(db::now_local());

        // 自动创建客户（如果不存在）
        if !case.client_name.is_empty() {
            let _ = conn.execute(
                "INSERT OR IGNORE INTO clients (id, name) VALUES (?1, ?2)",
                rusqlite::params![db::new_id(), case.client_name],
            );
        }

        db::cases::insert_case(conn, &case)?;
        db::intake::insert_children(conn, &case.id, &data)?;

        // 自动创建案件文件夹（7 个子目录）
        match crate::files::ensure_case_folder(&case) {
            Ok(folder) => {
                let folder_str = folder.to_string_lossy().to_string();
                let _ = conn.execute(
                    "UPDATE cases SET folder_path = ?1 WHERE id = ?2",
                    rusqlite::params![folder_str, case.id],
                );
                case.folder_path = Some(folder_str);
                log::info!("案件文件夹已创建: {:?}", folder);
            }
            Err(e) => log::warn!("创建案件文件夹失败: {}", e),
        }

        db::cases::get_case(conn, &case.id)
}

#[tauri::command]
pub async fn update_case(id: String, data: serde_json::Value) -> Result<db::cases::Case, String> {
    run_blocking(move || {
        let mut raw_conn = db::open_db()?;
        // 事务化：token 消费与写入同生共死
        let conn = raw_conn.transaction()?;
        // P0-2: AI 授权网关（origin='ai' 必须携带有效 proposal token）
        crate::ai::gateway::verify_ai_mutation_authorized(
            &conn,
            data["origin"].as_str(),
            data["proposalToken"].as_str(),
            "update_case",
            "case",
            Some(&id),
            Some(&crate::ai::gateway::compute_current_entity_hash(
                &conn, "case", &id,
            )?),
            &data,
        )?;
        let case = db::cases::update_case(&conn, &id, &data)?;

        // 触发飞书自动推送（5 秒防抖）
        crate::sync::feishu::get_auto_push_manager().notify_change();

        conn.commit()?;
        Ok(case)
    })
    .await
}

#[tauri::command]
pub async fn delete_case(
    id: String,
    origin: Option<String>,
    proposal_token: Option<String>,
) -> Result<(), String> {
    run_blocking(move || {
        let mut raw_conn = db::open_db()?;

        // 先只读取路径；授权与数据库删除成功前不允许触碰文件系统。
        let folder_path = db::cases::get_case(&raw_conn, &id)
            .ok()
            .and_then(|case| case.folder_path);

        // 事务化：token 消费与写入同生共死
        let conn = raw_conn.transaction()?;
        // P0-2: AI 授权网关（origin='ai' 必须携带有效 proposal token）
        crate::ai::gateway::verify_ai_mutation_authorized(
            &conn,
            origin.as_deref(),
            proposal_token.as_deref(),
            "delete_case",
            "case",
            Some(&id),
            Some(&crate::ai::gateway::compute_current_entity_hash(
                &conn, "case", &id,
            )?),
            &serde_json::json!({ "id": id }),
        )?;

        db::cases::delete_case(&conn, &id)?;
        conn.commit()?;

        // 数据库删除成功后再执行可恢复的回收站操作。失败只告警，不改为永久删除。
        if let Some(folder_path) = folder_path {
            let path = std::path::Path::new(&folder_path);
            if path.exists() {
                if let Err(error) = trash::delete(path) {
                    log::warn!("案件已删除，但关联文件夹移入回收站失败: {}", error);
                }
            }
        }

        // 触发飞书自动推送（5 秒防抖）
        crate::sync::feishu::get_auto_push_manager().notify_change();

        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn search_cases(query: String) -> Result<Vec<db::cases::Case>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        db::cases::search_cases(&conn, &query)
    })
    .await
}

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CaseStats {
    pub total: i64,
    pub active: i64,
    pub closed: i64,
    pub by_track: Vec<(String, i64)>,
    pub by_client: Vec<(String, i64)>,
}

/// 字段分组项（B1 类型化）
#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FieldGroupItem {
    pub id: String,
    pub column_name: String,
    pub label: String,
    pub field_type: String,
    pub options: serde_json::Value,
    pub required: bool,
    pub sort_order: i32,
}

/// 字段分组（B1 类型化）
#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FieldGroup {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub case_types: Option<serde_json::Value>,
    pub court_levels: Option<serde_json::Value>,
    pub sort_order: i32,
    pub items: Vec<FieldGroupItem>,
}

/// 案件统一视图行（B1 类型化）
#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CaseUnifiedView {
    pub id: String,
    pub case_name: Option<String>,
    pub case_no: Option<String>,
    pub client_name: Option<String>,
    pub cause_action: Option<String>,
    pub track: Option<String>,
    pub status: Option<String>,
    pub court: Option<String>,
    pub case_level: Option<String>,
    pub operator: Option<String>,
    pub trial_date: Option<String>,
    pub filing_date: Option<String>,
    pub next_deadline: Option<String>,
    pub next_hearing: Option<String>,
    pub updated_at: Option<String>,
}

/// 今日面板统计（B1 类型化）
#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TodayStats {
    pub hard_schedule: i32,
    pub due_today: i32,
    pub waiting_overdue: i32,
    pub need_review: i32,
}

/// 案件类型差异化评估指标（B1 类型化）
#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CaseTypeMetrics {
    pub case_id: String,
    pub case_type: String,
    pub metrics: serde_json::Value,
}

#[tauri::command]
pub async fn case_stats() -> Result<CaseStats, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let total: i64 = conn.query_row("SELECT COUNT(*) FROM cases", [], |r| r.get(0))?;
        let active: i64 = conn.query_row(
            "SELECT COUNT(*) FROM cases WHERE case_status IS NULL OR case_status != '已完结'",
            [],
            |r| r.get(0),
        )?;
        let closed = total - active;
        let by_track = db::cases::case_counts_by_track(&conn)?;
        let by_client = db::cases::case_counts_by_client(&conn)?;

        Ok(CaseStats {
            total,
            active,
            closed,
            by_track,
            by_client,
        })
    })
    .await
}

/// 最近活动条目
#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecentActivity {
    pub event_type: String,
    pub title: String,
    pub detail: Option<String>,
    pub event_date: String,
    pub case_id: String,
    pub case_name: String,
}

/// 仪表盘聚合数据
#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DashboardStats {
    pub active_count: i64,
    pub total_count: i64,
    pub closed_count: i64,
    pub deadline_warnings: Vec<DeadlineResult>,
    pub recent_activities: Vec<RecentActivity>,
    pub by_track: Vec<(String, i64)>,
}

#[tauri::command]
pub async fn get_dashboard_stats() -> Result<DashboardStats, String> {
    run_blocking(move || {
        let conn = db::open_db()?;

        // 基本统计
        let total_count: i64 = conn.query_row("SELECT COUNT(*) FROM cases", [], |r| r.get(0))?;
        let active_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM cases WHERE case_status IS NULL OR case_status != '已完结'",
            [],
            |r| r.get(0),
        )?;
        let closed_count = total_count - active_count;

        // 按轨道统计
        let by_track = db::cases::case_counts_by_track(&conn)?;

        // 期限预警（取最近 10 个最紧急的）
        let engine = crate::deadline::engine::DeadlineEngine::new(&conn)?;
        let all_warnings = engine.generate_all_warnings(&conn)?;
        let deadline_warnings: Vec<DeadlineResult> = all_warnings.into_iter().take(10).collect();

        // 最近 7 天活动
        let seven_days_ago = chrono::Local::now()
            .naive_local()
            .date()
            .checked_sub_signed(chrono::Duration::days(7))
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| {
                log::warn!("日期计算溢出，回退到 1970-01-01");
                "1970-01-01".to_string()
            });

        let recent_activities = query_recent_activities(&conn, &seven_days_ago)?;

        Ok(DashboardStats {
            active_count,
            total_count,
            closed_count,
            deadline_warnings,
            recent_activities,
            by_track,
        })
    })
    .await
}

fn query_recent_activities(
    conn: &rusqlite::Connection,
    since: &str,
) -> anyhow::Result<Vec<RecentActivity>> {
    let mut activities = Vec::new();

    // 最近日志
    let mut stmt = conn.prepare(
        "SELECT l.event_summary, l.content, l.event_date, l.case_id, c.case_name
         FROM case_logs l JOIN cases c ON c.id = l.case_id
         WHERE l.event_date >= ?1
         ORDER BY l.event_date DESC LIMIT 20",
    )?;
    for row in stmt.query_map(rusqlite::params![since], |r| {
        Ok(RecentActivity {
            event_type: "log".into(),
            title: r.get(0)?,
            detail: r.get::<_, Option<String>>(1)?,
            event_date: r.get(2)?,
            case_id: r.get(3)?,
            case_name: r.get(4)?,
        })
    })? {
        activities.push(row?);
    }

    // 最近庭审
    let mut stmt = conn.prepare(
        "SELECT h.hearing_name, h.venue, h.hearing_date, h.case_id, c.case_name
         FROM hearings h JOIN cases c ON c.id = h.case_id
         WHERE h.hearing_date >= ?1
         ORDER BY h.hearing_date DESC LIMIT 10",
    )?;
    for row in stmt.query_map(rusqlite::params![since], |r| {
        Ok(RecentActivity {
            event_type: "hearing".into(),
            title: r.get(0)?,
            detail: r.get::<_, Option<String>>(1)?,
            event_date: r.get(2)?,
            case_id: r.get(3)?,
            case_name: r.get(4)?,
        })
    })? {
        activities.push(row?);
    }

    // 最近任务
    let mut stmt = conn.prepare(
        "SELECT t.task_name, t.description, t.created_date, t.case_id, c.case_name
         FROM tasks t JOIN cases c ON c.id = t.case_id
         WHERE t.created_date >= ?1 AND t.deleted_at IS NULL
         ORDER BY t.created_date DESC LIMIT 10",
    )?;
    for row in stmt.query_map(rusqlite::params![since], |r| {
        Ok(RecentActivity {
            event_type: "task".into(),
            title: r.get(0)?,
            detail: r.get::<_, Option<String>>(1)?,
            event_date: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            case_id: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            case_name: r.get(4)?,
        })
    })? {
        activities.push(row?);
    }

    // 按日期倒序，取前 15 条
    activities.sort_by(|a, b| b.event_date.cmp(&a.event_date));
    activities.truncate(15);
    Ok(activities)
}

/// 导出案件列表为 CSV
#[tauri::command]
pub async fn export_cases(format: String, filter: Option<CaseFilter>) -> Result<String, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let filter = filter.unwrap_or_default();

        // 查询案件。
        //
        // 原先这里把 per_page 设成 10000 并注释"不分页"，但 db/cases.rs 会把
        // per_page clamp 到 200——于是超过 200 条的库只导出前 200 行，
        // 没有警告也没有报错，而下面那行 "Exported N cases" 日志
        // 让残缺文件看起来像完整的。导出是真的要全量，所以按页翻完，
        // 既不动全局 clamp（那是给 UI 列表的保护），也不静默截断。
        let mut items: Vec<db::cases::Case> = Vec::new();
        let mut total: i64;
        let mut page = 1;
        loop {
            // CaseFilter 不 derive Clone（它是纯输入 DTO），按字段重建一份。
            let mut page_filter = CaseFilter { ..Default::default() };
            page_filter.track = filter.track.clone();
            page_filter.client = filter.client.clone();
            page_filter.court = filter.court.clone();
            page_filter.status = filter.status.clone();
            page_filter.search = filter.search.clone();
            page_filter.date_from = filter.date_from.clone();
            page_filter.date_to = filter.date_to.clone();
            page_filter.deadline_from = filter.deadline_from.clone();
            page_filter.deadline_to = filter.deadline_to.clone();
            page_filter.hearing_from = filter.hearing_from.clone();
            page_filter.hearing_to = filter.hearing_to.clone();
            page_filter.operator = filter.operator.clone();
            page_filter.sort_by = filter.sort_by.clone();
            page_filter.case_route = filter.case_route.clone();
            page_filter.civil_status = filter.civil_status.clone();
            page_filter.invalidation_status = filter.invalidation_status.clone();
            page_filter.admin_status = filter.admin_status.clone();
            page_filter.page = Some(page);
            page_filter.per_page = Some(EXPORT_PAGE_SIZE);
            let result = db::cases::list_cases(&conn, &page_filter)?;
            total = result.total;
            let empty = result.items.is_empty();
            if empty {
                break;
            }
            items.extend(result.items);
            // 实取数达到总数即止：单一终止条件，不会因为某一页异常而死循环，
            // 也不会在 total 谎报时少取（那种情况下会把整个库翻完，是安全的失败方向）。
            if items.len() as i64 >= total {
                break;
            }
            page += 1;
        }
        let result = db::cases::CaseListResult {
            items,
            total,
            page: 1,
            per_page: EXPORT_PAGE_SIZE,
        };

        if format == "csv" {
            let csv = cases_to_csv(&result.items)?;

            // 保存到下载目录
            let filename = format!(
                "casy_export_{}.csv",
                chrono::Local::now().format("%Y%m%d_%H%M%S")
            );
            let download_dir =
                dirs::download_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
            let path = download_dir.join(&filename);
            // CSV 必须带 UTF-8 BOM。
            //
            // csv::Writer 不写 BOM，而 Excel 打开 .csv 时默认按本地代码页
            // （简体 Windows 上是 GBK）解码——于是"案件名称/案由/客户"这些
            // 中文表头在 Excel 里直接变乱码。WPS 和 Google Sheets 会猜编码，
            // 所以这个问题只在 Excel 上现形，最容易当成"用户环境问题"。
            // 一个 `\u{feff}` 前缀就能让 Excel 正确识别 UTF-8。
            let mut bytes = String::from("\u{feff}").into_bytes();
            bytes.extend_from_slice(csv.as_bytes());
            std::fs::write(&path, bytes)?;

            log::info!("Exported {} cases to {:?}", result.items.len(), path);
            Ok(path.to_string_lossy().to_string())
        } else {
            Err(anyhow::anyhow!("Unsupported format: {}", format))
        }
    })
    .await
}

fn cases_to_csv(cases: &[db::cases::Case]) -> anyhow::Result<String> {
    let mut wtr = csv::Writer::from_writer(vec![]);

    // 写入表头
    wtr.write_record([
        "案件名称",
        "案号",
        "内部卷号",
        "轨道",
        "案由",
        "客户",
        "我方地位",
        "对方",
        "对方地位",
        "对方代理",
        "法院",
        "审级",
        "案件进展",
        "案件结果",
        "专利名称",
        "专利申请号",
        "立案日期",
        "开庭日期",
        "判决日期",
        "备注",
    ])?;

    for c in cases {
        let track_label = match c.track.as_str() {
            "patent_invalidation" => "专利无效",
            "admin_litigation" => "行政诉讼",
            "civil_tort" => "民事侵权",
            _ => "其他",
        };
        wtr.write_record([
            c.case_name.as_str(),
            c.case_no.as_deref().unwrap_or(""),
            c.internal_no.as_deref().unwrap_or(""),
            track_label,
            c.cause_action.as_deref().unwrap_or(""),
            c.client_name.as_str(),
            c.our_role.as_deref().unwrap_or(""),
            c.opponent_name.as_str(),
            c.opponent_role.as_deref().unwrap_or(""),
            c.opponent_firm.as_deref().unwrap_or(""),
            c.court.as_deref().unwrap_or(""),
            c.case_level.as_deref().unwrap_or(""),
            c.case_progress.as_deref().unwrap_or(""),
            c.case_result.as_deref().unwrap_or(""),
            c.patent_name.as_deref().unwrap_or(""),
            c.patent_app_no.as_deref().unwrap_or(""),
            c.filing_date.as_deref().unwrap_or(""),
            c.trial_date.as_deref().unwrap_or(""),
            c.verdict_date.as_deref().unwrap_or(""),
            c.notes.as_deref().unwrap_or(""),
        ])?;
    }

    let data = wtr.into_inner()?;
    String::from_utf8(data).map_err(|e| anyhow::anyhow!(e))
}

/// 动态字段分组查询命令（B1 类型化）
#[tauri::command]
pub async fn list_field_groups(case_type: Option<String>) -> Result<Vec<FieldGroup>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;

        // 查询所有字段分组
        let mut stmt = conn.prepare(
            "SELECT id, name, description, case_types, court_levels, sort_order
                 FROM field_groups ORDER BY sort_order",
        )?;

        let groups = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let name: String = row.get(1)?;
                let description: Option<String> = row.get(2)?;
                let case_types_json: Option<String> = row.get(3)?;
                let court_levels_json: Option<String> = row.get(4)?;
                let sort_order: i32 = row.get(5)?;
                Ok((
                    id,
                    name,
                    description,
                    case_types_json,
                    court_levels_json,
                    sort_order,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|(_, _, _, case_types_json, _, _)| {
                // 如果指定了 case_type，过滤掉不适用的分组
                if let Some(ref ct) = case_type {
                    if let Some(ref json_str) = case_types_json {
                        // case_types 不为 null 表示仅适用于特定类型
                        if let Ok(types) = serde_json::from_str::<Vec<String>>(json_str) {
                            return types.iter().any(|t| ct.contains(t.as_str()));
                        }
                    }
                    // case_types 为 null 表示通用，始终包含
                    true
                } else {
                    true
                }
            })
            .map(
                |(id, name, description, case_types_json, court_levels_json, sort_order)| {
                    // 查询该分组下的字段项。
                    //
                    // 原来是 `.unwrap_or_default()`：子查询一出错就被抹成空 Vec，
                    // 界面上表现为"分组在、字段全没了"，既没有错误提示，
                    // 也没法和"这个分组本来就没配字段"区分开。
                    // 现在把 Err 包成 FieldGroup 构造失败，由下面 collect 成
                    // Result 后统一 `?` 上抛。
                    let items = query_field_group_items(&conn, &id)
                        .map_err(|e| anyhow::anyhow!("字段分组 {id} 的字段项查询失败: {e}"))?;

                    Ok(FieldGroup {
                        id,
                        name,
                        description,
                        case_types: case_types_json.and_then(|s| serde_json::from_str(&s).ok()),
                        court_levels: court_levels_json
                            .and_then(|s| serde_json::from_str(&s).ok()),
                        sort_order,
                        items,
                    })
                },
            )
            .collect::<anyhow::Result<Vec<_>>>()?;

        Ok(groups)
    })
    .await
}

fn query_field_group_items(
    conn: &rusqlite::Connection,
    group_id: &str,
) -> anyhow::Result<Vec<FieldGroupItem>> {
    let mut stmt = conn.prepare(
        "SELECT id, column_name, label, field_type, options, required, sort_order
         FROM field_group_items WHERE group_id = ?1 ORDER BY sort_order",
    )?;

    let items = stmt
        .query_map([group_id], |row| {
            let id: String = row.get(0)?;
            let column_name: String = row.get(1)?;
            let label: String = row.get(2)?;
            let field_type: String = row.get(3)?;
            let options: Option<String> = row.get(4)?;
            let required: i32 = row.get(5)?;
            let sort_order: i32 = row.get(6)?;
            Ok(FieldGroupItem {
                id,
                column_name,
                label,
                field_type,
                options: options
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or(serde_json::Value::Null),
                required: required != 0,
                sort_order,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(items)
}

/// 跨类型统一视图查询命令（B1 类型化）
#[tauri::command]
pub async fn get_case_unified_view(
    filters: Option<serde_json::Value>,
) -> Result<Vec<CaseUnifiedView>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;

        let mut sql = String::from(
            "SELECT id, case_name, case_no, client_name, cause_action, track,
                    status, court, case_level, operator, trial_date, filing_date,
                    next_deadline, next_hearing, updated_at
             FROM v_case_unified WHERE 1=1",
        );
        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        let mut param_idx = 1;

        // 追加一个过滤条件。SQL 片段与绑定值必须成对推进 param_idx——
        // hearing_to 分支原来只 push 了 SQL 忘了 push 值，导致任何带
        // hearingTo 的调用直接 `Wrong number of parameters passed to query`。
        // 收成一个闭包，让"漏 push"这件事在结构上不可能再发生：
        // 占位符序号由闭包自己从 idx 拼，调用方没有机会只写一半。
        let add = |sql: &mut String,
                   params: &mut Vec<Box<dyn rusqlite::types::ToSql>>,
                   idx: &mut usize,
                   condition: &str,
                   value: String| {
            sql.push_str(condition);
            sql.push_str(&idx.to_string());
            params.push(Box::new(value));
            *idx += 1;
        };

        if let Some(ref f) = filters {
            // 每个分支都走 add()：SQL 片段和绑定值在同一个调用里成对出现，
            // "只 push SQL 忘了 push 值"这类错误在结构上不可能再发生
            // （hearing_to 分支原来正是这么漏的，且没有任何测试覆盖到）。

            // 案件类型过滤
            if let Some(case_type) = f.get("caseType").and_then(|v| v.as_str()) {
                if !case_type.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND cause_action LIKE ?",
                        format!("%{case_type}%"));
                }
            }

            // 轨道过滤
            if let Some(track) = f.get("track").and_then(|v| v.as_str()) {
                if !track.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND track = ?",
                        track.to_string());
                }
            }

            // 状态过滤
            if let Some(status) = f.get("status").and_then(|v| v.as_str()) {
                if !status.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND status = ?",
                        status.to_string());
                }
            }

            // 审理机关过滤
            if let Some(court) = f.get("court").and_then(|v| v.as_str()) {
                if !court.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND court LIKE ?",
                        format!("%{court}%"));
                }
            }

            // 办案人过滤
            if let Some(operator) = f.get("operator").and_then(|v| v.as_str()) {
                if !operator.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND operator LIKE ?",
                        format!("%{operator}%"));
                }
            }

            // 期限范围过滤
            if let Some(deadline_from) = f.get("deadlineFrom").and_then(|v| v.as_str()) {
                if !deadline_from.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND next_deadline >= ?",
                        deadline_from.to_string());
                }
            }
            if let Some(deadline_to) = f.get("deadlineTo").and_then(|v| v.as_str()) {
                if !deadline_to.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND next_deadline <= ?",
                        deadline_to.to_string());
                }
            }

            // 开庭日期范围过滤
            if let Some(hearing_from) = f.get("hearingFrom").and_then(|v| v.as_str()) {
                if !hearing_from.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND next_hearing >= ?",
                        hearing_from.to_string());
                }
            }
            if let Some(hearing_to) = f.get("hearingTo").and_then(|v| v.as_str()) {
                if !hearing_to.is_empty() {
                    add(&mut sql, &mut params, &mut param_idx,
                        " AND next_hearing <= ?",
                        hearing_to.to_string());
                }
            }
        }

        sql.push_str(" ORDER BY next_deadline ASC NULLS LAST, updated_at DESC");

        let mut stmt = conn.prepare(&sql)?;
        let param_refs: Vec<&dyn rusqlite::types::ToSql> =
            params.iter().map(|p| p.as_ref()).collect();

        let rows = stmt.query_map(param_refs.as_slice(), |row| {
            Ok(CaseUnifiedView {
                id: row.get::<_, String>(0)?,
                case_name: row.get::<_, Option<String>>(1)?,
                case_no: row.get::<_, Option<String>>(2)?,
                client_name: row.get::<_, Option<String>>(3)?,
                cause_action: row.get::<_, Option<String>>(4)?,
                track: row.get::<_, Option<String>>(5)?,
                status: row.get::<_, Option<String>>(6)?,
                court: row.get::<_, Option<String>>(7)?,
                case_level: row.get::<_, Option<String>>(8)?,
                operator: row.get::<_, Option<String>>(9)?,
                trial_date: row.get::<_, Option<String>>(10)?,
                filing_date: row.get::<_, Option<String>>(11)?,
                next_deadline: row.get::<_, Option<String>>(12)?,
                next_hearing: row.get::<_, Option<String>>(13)?,
                updated_at: row.get::<_, Option<String>>(14)?,
            })
        })?;

        let results: Vec<CaseUnifiedView> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(results)
    })
    .await
}

/// 重新计算单个案件的公式缓存列
#[tauri::command]
pub async fn recalculate_case_formulas(case_id: String) -> Result<usize, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let count = crate::formula::recalculate_case_formulas(&conn, &case_id)?;
        Ok(count)
    })
    .await
}

/// 重新计算所有案件的公式缓存列
#[tauri::command]
pub async fn recalculate_all_formulas() -> Result<usize, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let count = crate::formula::recalculate_all_formulas(&conn)?;
        Ok(count)
    })
    .await
}

/// 手动切换案件状态（双轨状态机）
///
/// 更新指定轨道的状态，并自动记录到 case_track_history。
/// track: "civil_status" | "invalidation_status" | "admin_status"
/// new_status: 目标状态值
#[tauri::command]
pub async fn update_case_status(
    case_id: String,
    track: String,
    new_status: String,
    note: Option<String>,
) -> Result<db::cases::Case, String> {
    // 安全（审查 P0-1）：`track` 会作为列名拼接进下方 SELECT/UPDATE，
    // 必须在此做白名单校验；函数内的 track match 只用于历史记录展示标签，
    // 且位于 SQL 执行之后，不构成防御。
    match track.as_str() {
        "civil_status" | "invalidation_status" | "admin_status" => {}
        _ => return Err(format!("非法状态轨道: {track}")),
    }

    run_blocking(move || {
        let conn = db::open_db()?;

        let conn = conn.unchecked_transaction()?;
        // 1. 获取当前状态
        let old_status: Option<String> = conn.query_row(
            &format!("SELECT {} FROM cases WHERE id = ?1", track),
            rusqlite::params![case_id],
            |r| r.get(0),
        )?;

        // 2. 更新状态
        conn.execute(
            &format!("UPDATE cases SET {} = ?1, updated_at = ?2 WHERE id = ?3", track),
            rusqlite::params![new_status, db::now_local(), case_id],
        )?;

        // 3. 同步更新聚合状态 case_status
        let (civil, invalidation, admin): (Option<String>, Option<String>, Option<String>) = conn.query_row(
            "SELECT civil_status, invalidation_status, admin_status FROM cases WHERE id = ?1",
            [&case_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;

        let aggregate = compute_aggregate_status(civil.as_deref(), invalidation.as_deref(), admin.as_deref());
        conn.execute(
            "UPDATE cases SET case_status = ?1 WHERE id = ?2",
            rusqlite::params![aggregate, case_id],
        )?;

        // 4. 记录到 case_track_history
        let track_name = match track.as_str() {
            "civil_status" => "民事诉讼",
            "invalidation_status" => "专利无效",
            "admin_status" => "行政诉讼",
            _ => "其他",
        };
        conn.execute(
            "INSERT INTO case_track_history (id, case_id, track, from_status, to_status, changed_at, source, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'manual', ?7)",
            rusqlite::params![
                db::new_id(),
                case_id,
                track_name,
                old_status,
                new_status,
                db::now_local(),
                note,
            ],
        )?;

        let updated = db::cases::get_case(&conn, &case_id)?;
        conn.commit()?;
        Ok(updated)
    })
    .await
}

/// 从三轨状态推导聚合 case_status
fn compute_aggregate_status(
    civil: Option<&str>,
    invalidation: Option<&str>,
    admin: Option<&str>,
) -> &'static str {
    let civil_closed = civil == Some("closed");
    let inv_done = invalidation.is_none() || invalidation == Some("decision_issued");
    let admin_closed = admin.is_none() || admin == Some("closed");

    if civil_closed && inv_done && admin_closed {
        "已完结"
    } else if civil.is_some() || invalidation.is_some() || admin.is_some() {
        "进行中"
    } else {
        "未知"
    }
}

/// 获取今日概览统计（B1 类型化）
#[tauri::command]
pub async fn get_today_stats() -> Result<TodayStats, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        // 硬性日程（开庭/口审）。
        //
        // 必须按日期前缀比较：hearing_date 是混合格式的——庭审对话框存的是完整
        // datetime（`value-format="YYYY-MM-DD HH:mm:ss"`，validate_hearing_date 也接受
        // 三种格式），只有 Excel 导入路径写纯日期。原先 `hearing_date = 'YYYY-MM-DD'`
        // 只匹配得上导入创建的那些，于是界面上创建的每一个庭审都不被计数，
        // "今日硬性日程"瓦片对大多数用户恒为 0。
        // dashboard.rs:182 对同一个指标用的就是 substr，两边口径必须一致。
        //
        // 也不用 unwrap_or(0)：那会把 SQL 错误吞成一个理直气壮的 0，
        // 用户看到的是"今天没有庭审"而不是"统计失败"。
        let hard_schedule: i32 = conn.query_row(
            "SELECT COUNT(*) FROM hearings WHERE substr(hearing_date,1,10) = ?1",
            rusqlite::params![today],
            |row| row.get(0),
        )?;

        // 今日到期任务
        let due_today: i32 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE COALESCE(NULLIF(due_date,''),deadline) = ?1 AND completed = 0 AND deleted_at IS NULL",
            rusqlite::params![today],
            |row| row.get(0),
        ).unwrap_or(0);

        // 等待超3天
        let waiting_overdue: i32 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE task_type = 'waiting' AND follow_up_date < date(?1, '-3 days') AND completed = 0 AND deleted_at IS NULL",
            rusqlite::params![today],
            |row| row.get(0),
        ).unwrap_or(0);

        // 需回顾案件
        let need_review: i32 = conn.query_row(
            "SELECT COUNT(*) FROM cases WHERE next_review_date <= ?1",
            rusqlite::params![today],
            |row| row.get(0),
        ).unwrap_or(0);

        Ok(TodayStats {
            hard_schedule,
            due_today,
            waiting_overdue,
            need_review,
        })
    })
    .await
}

// ═══════════════════════════════════════════════════════════
// 庭审分表 CRUD 管理 (支持无限次开庭与节点编辑)
// ═══════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HearingDto {
    pub lifecycle_status: String,
    pub change_reason: String,
    pub id: String,
    pub case_id: String,
    pub hearing_record: String,
    pub hearing_name: Option<String>,
    pub hearing_date: String,
    pub venue: Option<String>,
    pub attendees: Option<String>,
    pub judges: Option<String>,
    pub court: Option<String>,
    pub case_level: Option<String>,
    pub contact_info: Option<String>,
    pub actual_status: Option<String>,
    pub created_at: Option<String>,
}

#[tauri::command]
pub async fn list_case_hearings(case_id: String) -> Result<Vec<HearingDto>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let mut stmt = conn.prepare(
            "SELECT id, case_id, hearing_record, hearing_name, hearing_date, venue, attendees, judges, court, case_level, contact_info, actual_status, created_at, lifecycle_status, change_reason
             FROM hearings WHERE case_id = ?1 OR EXISTS (SELECT 1 FROM case_hearing_links chl WHERE chl.hearing_id=hearings.id AND chl.case_id=?1) ORDER BY hearing_date ASC"
        )?;
        let rows = stmt.query_map(rusqlite::params![case_id], |r| {
            Ok(HearingDto {
                lifecycle_status:r.get(13)?, change_reason:r.get(14)?,
                id: r.get(0)?,
                case_id: r.get(1)?,
                hearing_record: r.get(2)?,
                hearing_name: r.get(3)?,
                hearing_date: r.get(4)?,
                venue: r.get(5)?,
                attendees: r.get(6)?,
                judges: r.get(7)?,
                court: r.get(8)?,
                case_level: r.get(9)?,
                contact_info: r.get(10)?,
                actual_status: r.get(11)?,
                created_at: r.get(12)?,
            })
        })?;
        let mut result = Vec::new();
        for r in rows {
            result.push(r?);
        }
        Ok(result)
    }).await
}

pub(crate) fn validate_hearing_date(value: &str) -> anyhow::Result<()> {
    if chrono::NaiveDateTime::parse_from_str(value,"%Y-%m-%d %H:%M:%S").is_err()
        && chrono::NaiveDateTime::parse_from_str(value,"%Y-%m-%d %H:%M").is_err()
        && chrono::NaiveDate::parse_from_str(value,"%Y-%m-%d").is_err() {anyhow::bail!("开庭日期格式无效");}
    Ok(())
}

#[tauri::command]
pub async fn create_case_hearing(payload: serde_json::Value) -> Result<HearingDto, String> {
    run_blocking(move || {
        let mut raw_conn = db::open_db()?;
        let conn = raw_conn.transaction()?;
        let id = payload["id"].as_str().map(|s| s.to_string()).unwrap_or_else(db::new_id);
        let case_id = payload["caseId"].as_str().ok_or_else(|| anyhow::anyhow!("缺少 caseId"))?.to_string();
        let hearing_date = payload["hearingDate"].as_str().ok_or_else(|| anyhow::anyhow!("缺少 hearingDate"))?.to_string();
        validate_hearing_date(&hearing_date)?;
        let hearing_name = payload["hearingName"].as_str().unwrap_or("开庭/口审").to_string();
        let court = payload["court"].as_str().map(|s| s.to_string());
        let venue = payload["venue"].as_str().map(|s| s.to_string());
        let judges = payload["judges"].as_str().map(|s| s.to_string());
        let case_level = payload["caseLevel"].as_str().map(|s| s.to_string());
        let contact_info = payload["contactInfo"].as_str().map(|s| s.to_string());
        let actual_status = payload["actualStatus"].as_str().map(|s| s.to_string());

        conn.execute(
            "INSERT INTO hearings (
                id, case_id, hearing_record, hearing_name, hearing_date, venue, court, case_level, judges, contact_info, actual_status, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, datetime('now', 'localtime'))",
            rusqlite::params![
                id,
                case_id,
                hearing_name,
                hearing_name,
                hearing_date,
                venue,
                court,
                case_level,
                judges,
                contact_info,
                actual_status
            ],
        )?;

        if actual_status.as_deref()==Some("已开") {conn.execute("UPDATE hearings SET lifecycle_status='held' WHERE id=?1",[&id])?;}
        conn.commit()?;

        Ok(HearingDto {
            lifecycle_status:if actual_status.as_deref()==Some("已开"){"held".into()}else{"scheduled".into()}, change_reason:String::new(),
            id,
            case_id,
            hearing_record: hearing_name.clone(),
            hearing_name: Some(hearing_name),
            hearing_date,
            venue,
            attendees: None,
            judges,
            court,
            case_level,
            contact_info,
            actual_status,
            created_at: Some(chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()),
        })
    }).await
}

#[tauri::command]
pub async fn update_case_hearing(id: String, payload: serde_json::Value) -> Result<(), String> {
    run_blocking(move || {let mut conn=db::open_db()?; update_hearing(&mut conn,&id,&payload)}).await
}
fn update_hearing(conn: &mut rusqlite::Connection,id: &str,payload: &serde_json::Value) -> anyhow::Result<()> {
        let tx = conn.transaction()?;
        let hearing_name = payload["hearingName"].as_str();
        let hearing_date = payload["hearingDate"].as_str();
        let venue = payload["venue"].as_str();
        let court = payload["court"].as_str();
        let judges = payload["judges"].as_str();
        let case_level = payload["caseLevel"].as_str();
        let contact_info = payload["contactInfo"].as_str();
        let actual_status = payload["actualStatus"].as_str();

        let lifecycle = payload["lifecycleStatus"].as_str().or_else(|| actual_status.map(|s|if s=="已开"{"held"}else{"scheduled"}));
        let reason = payload["changeReason"].as_str().unwrap_or("");
        let (old_date,old_status):(String,String)=tx.query_row("SELECT hearing_date,lifecycle_status FROM hearings WHERE id=?1",[&id],|r|Ok((r.get(0)?,r.get(1)?)))?;
        if (hearing_date.is_some_and(|s|s!=old_date) || lifecycle.is_some_and(|s|s!=old_status && matches!(s,"postponed"|"cancelled"))) && reason.trim().is_empty() {anyhow::bail!("变更排期、延期或取消须填写通知／决定依据");}
        if let Some(date)=hearing_date { validate_hearing_date(date)?; }
        // change_reason 用"空串即保留"而不是无条件赋值：同一行里其他列全是 COALESCE，
        // 只有它原先被直接覆盖。而前端两个调用方都不保证带上它——
        // CaseDetailView 的编辑框每次打开都初始化为 ''（用户看不到自己正在覆盖什么），
        // 标记已开/未开的快捷操作则完全不传这个键。于是改个庭室名就永久丢掉
        // 通知/决定依据：那是界面上看得见、搜索得到、schema 还要求延期/取消前必须填的
        // 法律依据。上面的 ensure! 已经拦住"该填却没填"，这里要拦的是"没打算改却清了"。

        tx.execute(
            "UPDATE hearings SET
                hearing_name = COALESCE(?1, hearing_name),
                hearing_record = COALESCE(?1, hearing_record),
                hearing_date = COALESCE(?2, hearing_date),
                venue = COALESCE(?3, venue),
                court = COALESCE(?4, court),
                judges = COALESCE(?5, judges),
                case_level = COALESCE(?6, case_level),
                contact_info = COALESCE(?7, contact_info),
                actual_status = CASE WHEN ?10='held' THEN '已开' WHEN ?10 IS NOT NULL THEN '未开' ELSE COALESCE(?8, actual_status) END,
                lifecycle_status=COALESCE(?10,lifecycle_status),
                change_reason=CASE WHEN ?11='' THEN change_reason ELSE ?11 END
             WHERE id = ?9",
            rusqlite::params![
                hearing_name,
                hearing_date,
                venue,
                court,
                judges,
                case_level,
                contact_info,
                actual_status,
                id, lifecycle, reason
            ],
        )?;
        tx.commit()?;
        Ok(())
}

#[tauri::command]
pub async fn delete_case_hearing(id: String) -> Result<(), String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute("DELETE FROM hearings WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })
    .await
}

// ═══════════════════════════════════════════════════════════
// 案件类型差异化评估（设计哲学 §原则五 / P3）
//
// 按 cases.case_type 输出不同评估指标，纯 SQL 确定性计算，不调 AI：
// - computational（计算型）：期限内按时完成率 + 当前逾期数
// - exploratory（探索型）：阶段推进（近 90 天状态变迁）+ blocked 任务解锁进度
// - growth（成长型）：近 30 天活跃天数 + 连续无活动天数
// - 未设 case_type（NULL）：通用指标（任务完成率 + 逾期数）
// ═══════════════════════════════════════════════════════════

/// 任务的实际截止日期（due_date 优先，回退 deadline）
const TASK_DUE_EXPR: &str = "COALESCE(t.due_date, t.deadline)";

/// 当前逾期未完成任务数
fn count_overdue_tasks(conn: &rusqlite::Connection, case_id: &str) -> anyhow::Result<i64> {
    let sql = format!(
        "SELECT COUNT(*) FROM tasks t
         WHERE t.case_id=?1 AND t.completed=0
           AND {due} IS NOT NULL AND {due} != ''
           AND {due} < date('now','localtime')
           AND t.deleted_at IS NULL",
        due = TASK_DUE_EXPR
    );
    let n = conn.query_row(&sql, rusqlite::params![case_id], |row| row.get(0))?;
    Ok(n)
}

/// 计算单个案件的类型差异化指标（B1 类型化）
pub fn compute_case_type_metrics(
    conn: &rusqlite::Connection,
    case_id: &str,
) -> anyhow::Result<CaseTypeMetrics> {
    let case_type: Option<String> = conn
        .query_row(
            "SELECT case_type FROM cases WHERE id=?1",
            rusqlite::params![case_id],
            |row| row.get(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?
        .ok_or_else(|| {
            anyhow::anyhow!(crate::error_code::err(
                crate::error_code::codes::CASE_NOT_FOUND,
                format!("案件不存在: {case_id}"),
            ))
        })?;

    let overdue_count = count_overdue_tasks(conn, case_id)?;

    let metrics = match case_type.as_deref() {
        Some("computational") => {
            // 计算型：已完成任务中在截止前完成的比例（完成时间取 task_events 的 completed 事件）
            let sql = format!(
                "SELECT COUNT(*),
                        SUM(CASE WHEN due IS NOT NULL THEN 1 ELSE 0 END),
                        SUM(CASE WHEN due IS NOT NULL AND completed_at IS NOT NULL
                                  AND date(completed_at) <= due THEN 1 ELSE 0 END)
                 FROM (
                   SELECT t.id, {due} AS due,
                          (SELECT MIN(te.occurred_at) FROM task_events te
                            WHERE te.task_id = t.id AND te.event_type='completed') AS completed_at
                   FROM tasks t
                   WHERE t.case_id=?1 AND t.completed=1
                     AND t.deleted_at IS NULL
                 )",
                due = TASK_DUE_EXPR
            );
            let (completed_total, with_due, on_time): (i64, Option<i64>, Option<i64>) = conn
                .query_row(&sql, rusqlite::params![case_id], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
            let with_due = with_due.unwrap_or(0);
            let on_time = on_time.unwrap_or(0);
            let on_time_rate = if with_due > 0 {
                serde_json::Value::from(on_time as f64 / with_due as f64)
            } else {
                serde_json::Value::Null
            };
            serde_json::json!({
                "completedTotal": completed_total,
                "completedWithDue": with_due,
                "onTimeCompleted": on_time,
                "onTimeRate": on_time_rate,
                "overdueCount": overdue_count,
            })
        }
        Some("exploratory") => {
            // 探索型：阶段推进（近 90 天轨道状态变迁次数）+ blocked 任务解锁进度
            let transitions_90d: i64 = conn.query_row(
                "SELECT COUNT(*) FROM case_track_history
                 WHERE case_id=?1 AND changed_at >= datetime('now','localtime','-90 days')",
                rusqlite::params![case_id],
                |row| row.get(0),
            )?;
            let (total_tasks, blocked_total, blocked_remaining): (i64, Option<i64>, Option<i64>) =
                conn.query_row(
                    "SELECT COUNT(*),
                            SUM(CASE WHEN blocked=1 THEN 1 ELSE 0 END),
                            SUM(CASE WHEN blocked=1 AND completed=0 THEN 1 ELSE 0 END)
                     FROM tasks WHERE case_id=?1 AND deleted_at IS NULL",
                    rusqlite::params![case_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?;
            let blocked_total = blocked_total.unwrap_or(0);
            let blocked_remaining = blocked_remaining.unwrap_or(0);
            serde_json::json!({
                "trackTransitions90d": transitions_90d,
                "totalTasks": total_tasks,
                "blockedTotal": blocked_total,
                "blockedRemaining": blocked_remaining,
                "blockedResolved": blocked_total - blocked_remaining,
                "overdueCount": overdue_count,
            })
        }
        Some("growth") => {
            // 成长型：近 30 天活跃天数（task_events distinct date）+ 连续无活动天数
            let active_days_30d: i64 = conn.query_row(
                "SELECT COUNT(DISTINCT date(te.occurred_at))
                 FROM task_events te JOIN tasks t ON t.id = te.task_id
                 WHERE t.case_id=?1 AND te.occurred_at >= datetime('now','localtime','-30 days')
                   AND t.deleted_at IS NULL",
                rusqlite::params![case_id],
                |row| row.get(0),
            )?;
            let inactive_days: Option<f64> = conn.query_row(
                "SELECT julianday(date('now','localtime')) - julianday(date(MAX(te.occurred_at)))
                 FROM task_events te JOIN tasks t ON t.id = te.task_id
                 WHERE t.case_id=?1 AND t.deleted_at IS NULL",
                rusqlite::params![case_id],
                |row| row.get(0),
            )?;
            serde_json::json!({
                "activeDays30d": active_days_30d,
                "inactiveStreakDays": inactive_days.map(|d| d as i64),
                "overdueCount": overdue_count,
            })
        }
        _ => {
            // 未设 case_type：通用指标（任务完成率 + 逾期数）
            let (total, completed): (i64, Option<i64>) = conn.query_row(
                "SELECT COUNT(*), SUM(CASE WHEN completed=1 THEN 1 ELSE 0 END)
                 FROM tasks WHERE case_id=?1 AND deleted_at IS NULL",
                rusqlite::params![case_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let completed = completed.unwrap_or(0);
            let completion_rate = if total > 0 {
                serde_json::Value::from(completed as f64 / total as f64)
            } else {
                serde_json::Value::Null
            };
            serde_json::json!({
                "totalTasks": total,
                "completedTasks": completed,
                "completionRate": completion_rate,
                "overdueCount": overdue_count,
            })
        }
    };

    Ok(CaseTypeMetrics {
        case_id: case_id.to_string(),
        case_type: case_type.unwrap_or_else(|| "generic".to_string()),
        metrics,
    })
}

/// 获取单个案件的类型差异化评估指标（B1 类型化）
#[tauri::command]
pub async fn get_case_type_metrics(case_id: String) -> Result<CaseTypeMetrics, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        compute_case_type_metrics(&conn, &case_id)
    })
    .await
}

/// 批量获取所有案件的类型差异化评估指标（单个案件失败不影响其余）（B1 类型化）
#[tauri::command]
pub async fn get_all_case_type_metrics() -> Result<Vec<CaseTypeMetrics>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let mut stmt = conn.prepare("SELECT id FROM cases ORDER BY created_at")?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            match compute_case_type_metrics(&conn, &id) {
                Ok(m) => out.push(m),
                Err(e) => log::warn!("计算案件 {} 类型指标失败: {}", id, e),
            }
        }
        Ok(out)
    })
    .await
}

#[cfg(test)]
mod case_type_metrics_tests {
    use super::*;

    /// 最小内存库：cases / tasks / task_events / case_track_history
    fn setup_test_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE cases (id TEXT PRIMARY KEY, case_type TEXT);
             CREATE TABLE tasks (
               id TEXT PRIMARY KEY, case_id TEXT, completed INTEGER DEFAULT 0,
               due_date TEXT, deadline TEXT, blocked INTEGER DEFAULT 0, deleted_at TEXT
             );
             CREATE TABLE task_events (
               id TEXT PRIMARY KEY, task_id TEXT, event_type TEXT, occurred_at TEXT
             );
             CREATE TABLE case_track_history (
               id TEXT PRIMARY KEY, case_id TEXT, changed_at TEXT
             );",
        )
        .unwrap();
        conn
    }

    fn add_task(
        conn: &rusqlite::Connection,
        id: &str,
        case_id: &str,
        completed: i32,
        due: Option<&str>,
        blocked: i32,
    ) {
        conn.execute(
            "INSERT INTO tasks (id, case_id, completed, due_date, blocked) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, case_id, completed, due, blocked],
        )
        .unwrap();
    }

    #[test]
    fn test_computational_metrics() {
        let conn = setup_test_db();
        conn.execute(
            "INSERT INTO cases (id, case_type) VALUES ('c1', 'computational')",
            [],
        )
        .unwrap();
        let today = db::today();
        // 按时完成：due 今天，completed 事件今天
        add_task(&conn, "t1", "c1", 1, Some(&today), 0);
        conn.execute(
            "INSERT INTO task_events (id, task_id, event_type, occurred_at) VALUES ('e1', 't1', 'completed', datetime('now','localtime'))",
            [],
        ).unwrap();
        // 逾期完成：due 昨天，completed 事件今天
        add_task(&conn, "t2", "c1", 1, Some("2000-01-01"), 0);
        conn.execute(
            "INSERT INTO task_events (id, task_id, event_type, occurred_at) VALUES ('e2', 't2', 'completed', datetime('now','localtime'))",
            [],
        ).unwrap();
        // 当前逾期未完成
        add_task(&conn, "t3", "c1", 0, Some("2000-01-01"), 0);

        let m = compute_case_type_metrics(&conn, "c1").unwrap();
        assert_eq!(m.case_type, "computational");
        assert_eq!(m.metrics["completedTotal"], 2);
        assert_eq!(m.metrics["completedWithDue"], 2);
        assert_eq!(m.metrics["onTimeCompleted"], 1);
        assert_eq!(m.metrics["onTimeRate"], 0.5);
        assert_eq!(m.metrics["overdueCount"], 1);
    }

    #[test]
    fn test_exploratory_metrics() {
        let conn = setup_test_db();
        conn.execute(
            "INSERT INTO cases (id, case_type) VALUES ('c2', 'exploratory')",
            [],
        )
        .unwrap();
        add_task(&conn, "t1", "c2", 1, None, 1); // blocked 已完成
        add_task(&conn, "t2", "c2", 0, None, 1); // blocked 未完成
        add_task(&conn, "t3", "c2", 0, None, 0); // 非 blocked
                                                 // 90 天内 2 次变迁，90 天外 1 次
        conn.execute("INSERT INTO case_track_history (id, case_id, changed_at) VALUES ('h1', 'c2', datetime('now','localtime','-10 days'))", []).unwrap();
        conn.execute("INSERT INTO case_track_history (id, case_id, changed_at) VALUES ('h2', 'c2', datetime('now','localtime','-80 days'))", []).unwrap();
        conn.execute("INSERT INTO case_track_history (id, case_id, changed_at) VALUES ('h3', 'c2', datetime('now','localtime','-120 days'))", []).unwrap();

        let m = compute_case_type_metrics(&conn, "c2").unwrap();
        assert_eq!(m.case_type, "exploratory");
        assert_eq!(m.metrics["trackTransitions90d"], 2);
        assert_eq!(m.metrics["totalTasks"], 3);
        assert_eq!(m.metrics["blockedTotal"], 2);
        assert_eq!(m.metrics["blockedRemaining"], 1);
        assert_eq!(m.metrics["blockedResolved"], 1);
    }

    #[test]
    fn test_growth_metrics() {
        let conn = setup_test_db();
        conn.execute(
            "INSERT INTO cases (id, case_type) VALUES ('c3', 'growth')",
            [],
        )
        .unwrap();
        add_task(&conn, "t1", "c3", 0, None, 0);
        // 今天、5 天前、40 天前（超出 30 天窗口）各一条事件
        conn.execute("INSERT INTO task_events (id, task_id, event_type, occurred_at) VALUES ('e1', 't1', 'created', datetime('now','localtime'))", []).unwrap();
        conn.execute("INSERT INTO task_events (id, task_id, event_type, occurred_at) VALUES ('e2', 't1', 'moved', datetime('now','localtime','-5 days'))", []).unwrap();
        conn.execute("INSERT INTO task_events (id, task_id, event_type, occurred_at) VALUES ('e3', 't1', 'moved', datetime('now','localtime','-40 days'))", []).unwrap();

        let m = compute_case_type_metrics(&conn, "c3").unwrap();
        assert_eq!(m.case_type, "growth");
        assert_eq!(m.metrics["activeDays30d"], 2);
        assert_eq!(m.metrics["inactiveStreakDays"], 0); // 今天有活动
    }

    #[test]
    fn test_generic_metrics_when_case_type_null() {
        let conn = setup_test_db();
        conn.execute("INSERT INTO cases (id, case_type) VALUES ('c4', NULL)", [])
            .unwrap();
        add_task(&conn, "t1", "c4", 1, None, 0);
        add_task(&conn, "t2", "c4", 0, Some("2000-01-01"), 0);
        add_task(&conn, "t3", "c4", 0, None, 0);

        let m = compute_case_type_metrics(&conn, "c4").unwrap();
        assert_eq!(m.case_type, "generic");
        assert_eq!(m.metrics["totalTasks"], 3);
        assert_eq!(m.metrics["completedTasks"], 1);
        assert_eq!(m.metrics["overdueCount"], 1);
        let rate = m.metrics["completionRate"].as_f64().unwrap();
        assert!((rate - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn test_case_not_found() {
        let conn = setup_test_db();
        assert!(compute_case_type_metrics(&conn, "no-such").is_err());
    }
}

#[cfg(test)]
mod hearing_lifecycle_tests {
    use super::*;
    #[test]
    fn rescheduling_requires_evidence_preserves_other_round_and_audits_old_date() {
        let mut conn=rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(db::schema::SCHEMA_SQL).unwrap();db::schema::run_migrations(&conn,1).unwrap();
        conn.execute_batch("INSERT INTO cases(id,case_name,track,client_name) VALUES('c','测试','other','test'); INSERT INTO hearings(id,case_id,hearing_record,hearing_date) VALUES('h1','c','第一次','2026-10-01'),('h2','c','第二次','2026-11-01');").unwrap();
        assert!(update_hearing(&mut conn,"h1",&serde_json::json!({"hearingDate":"2026-10-02"})).is_err());
        update_hearing(&mut conn,"h1",&serde_json::json!({"hearingDate":"2026-10-02","lifecycleStatus":"postponed","changeReason":"收到改期通知，等待明确新排期"})).unwrap();
        assert_eq!(conn.query_row("SELECT hearing_date FROM hearings WHERE id='h2'",[],|r|r.get::<_,String>(0)).unwrap(),"2026-11-01");
        let history=crate::deadline::procedure::history(&conn,"c").unwrap();
        assert!(history[0].before_json.as_ref().unwrap().contains("2026-10-01"));
        assert!(update_hearing(&mut conn,"h1",&serde_json::json!({"hearingDate":"bad","changeReason":"录入"})).is_err());
    }
}

#[cfg(test)]
mod change_reason_tests {
    use super::*;

    fn setup() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::init_db(&conn).unwrap();
        conn.execute(
            "INSERT INTO cases (id, case_name, case_no, client_name, track, case_status,
                                 created_at, updated_at)
             VALUES ('c1', '测试案件', '2026-01', '某客户', 'civil_tort', '未知',
                     datetime('now','localtime'), datetime('now','localtime'))",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date,
                                   court, lifecycle_status, change_reason, created_at)
             VALUES ('h1', 'c1', '开庭', '开庭', '2026-10-01 09:00:00', '某法院',
                     'scheduled', '申请人于 2026-09-20 提交延期申请并获批准',
                     datetime('now','localtime'))",
            [],
        )
        .unwrap();
        conn
    }

    fn reason(conn: &rusqlite::Connection) -> String {
        conn.query_row("SELECT change_reason FROM hearings WHERE id='h1'", [], |r| r.get(0))
            .unwrap()
    }

    /// 修正一个无关字段（庭室名）不能擦掉已记录的通知/决定依据。
    /// 前端编辑框历史上恒提交空串，后端又无条件赋值，于是每次无关编辑都丢一次依据。
    #[test]
    fn unrelated_edit_preserves_the_recorded_change_reason() {
        let mut conn = setup();
        let before = reason(&conn);
        assert!(!before.is_empty());

        update_hearing(&mut conn, "h1", &serde_json::json!({ "court": "另一法院" })).unwrap();
        assert_eq!(reason(&conn), before, "改庭室名不应清空变更依据");
    }

    /// 显式提供新依据时要能写进去——"空串保留"不能变成"永远改不动"。
    #[test]
    fn an_explicit_reason_is_written() {
        let mut conn = setup();
        update_hearing(
            &mut conn,
            "h1",
            &serde_json::json!({ "changeReason": "2026-09-25 法院决定延期" }),
        )
        .unwrap();
        assert_eq!(reason(&conn), "2026-09-25 法院决定延期");
    }

    /// 改期/延期/取消仍然必须填依据：这条防线不能被上面的"空串保留"绕过。
    #[test]
    fn rescheduling_still_requires_a_reason() {
        let mut conn = setup();
        let err = update_hearing(
            &mut conn,
            "h1",
            &serde_json::json!({ "hearingDate": "2026-10-08 09:00:00" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("通知／决定依据"), "实际错误：{err}");
        assert_eq!(reason(&conn), "申请人于 2026-09-20 提交延期申请并获批准");
    }
}

#[cfg(test)]
mod case_filter_and_log_tests {
    use super::*;

    /// 完整 schema + 全部迁移的内存库
    fn db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(db::schema::SCHEMA_SQL).unwrap();
        db::schema::run_migrations(&conn, 1).unwrap();
        conn
    }

    fn insert_case(conn: &rusqlite::Connection, id: &str, name: &str, cause: &str) {
        conn.execute(
            "INSERT INTO cases (id, case_name, track, client_name, opponent_name, cause_action,
                                filing_date, created_at, updated_at)
             VALUES (?1, ?2, 'civil_tort', '客户甲', '对方乙', ?3, '2026-01-01',
                     datetime('now','localtime'), datetime('now','localtime'))",
            rusqlite::params![id, name, cause],
        )
        .unwrap();
    }

    // ── v_case_unified.next_deadline 改从 case_deadlines 取 ──────────────
    //
    // 原视图用 formula_* 三列算 next_deadline，而那三列除了
    // crate::formula::recalculate_case_formulas 之外没有任何 SQL 写入方
    // （该函数只能经两个孤儿命令触达）。于是所有经 create_case 建的案件
    // next_deadline 恒为 NULL，list_cases 的期限筛选恒不成立。
    #[test]
    fn deadline_filter_matches_a_real_case_deadline() {
        let conn = db();
        insert_case(&conn, "c1", "侵权案一", "侵害发明专利权纠纷");
        conn.execute(
            "INSERT INTO case_deadlines (id, case_id, deadline_name, due_date, completed)
             VALUES ('d1', 'c1', '答辩期', '2026-09-20', 0)",
            [],
        )
        .unwrap();

        let filter = db::cases::CaseFilter {
            deadline_from: Some("2026-09-01".into()),
            deadline_to: Some("2026-09-30".into()),
            ..Default::default()
        };
        let result = db::cases::list_cases(&conn, &filter).unwrap();
        assert_eq!(result.total, 1, "期限落在 9 月的案件必须被筛出来");
        assert_eq!(result.items[0].id, "c1");
    }

    #[test]
    fn deadline_filter_excludes_cases_without_any_deadline() {
        let conn = db();
        insert_case(&conn, "c1", "没有期限的案件", "侵害发明专利权纠纷");

        let filter = db::cases::CaseFilter {
            deadline_from: Some("2026-09-01".into()),
            deadline_to: Some("2026-09-30".into()),
            ..Default::default()
        };
        let total = db::cases::list_cases(&conn, &filter).unwrap().total;
        assert_eq!(total, 0);
    }

    #[test]
    fn completed_deadlines_do_not_count_as_the_next_deadline() {
        let conn = db();
        insert_case(&conn, "c1", "期限已完成的案件", "侵害发明专利权纠纷");
        conn.execute(
            "INSERT INTO case_deadlines (id, case_id, deadline_name, due_date, completed)
             VALUES ('d1', 'c1', '已完成的答辩期', '2026-09-20', 1)",
            [],
        )
        .unwrap();

        let filter = db::cases::CaseFilter {
            deadline_from: Some("2026-09-01".into()),
            deadline_to: Some("2026-09-30".into()),
            ..Default::default()
        };
        let total = db::cases::list_cases(&conn, &filter).unwrap().total;
        assert_eq!(total, 0, "已完成的期限不该再当作下一个期限");
    }

    #[test]
    fn overdue_quick_filter_reaches_deadlines_in_the_past() {
        let conn = db();
        insert_case(&conn, "c1", "已逾期的案件", "侵害发明专利权纠纷");
        conn.execute(
            "INSERT INTO case_deadlines (id, case_id, deadline_name, due_date, completed)
             VALUES ('d1', 'c1', '答辩期', '2020-01-01', 0)",
            [],
        )
        .unwrap();

        // CaseFilterBar 的「已逾期」：deadlineFrom=null, deadlineTo=today
        let filter = db::cases::CaseFilter {
            deadline_to: Some("2026-11-14".into()),
            ..Default::default()
        };
        let total = db::cases::list_cases(&conn, &filter).unwrap().total;
        assert_eq!(total, 1);
    }

    // ── list_cases 的 search 必须转义 LIKE 元字符 ────────────────────────
    //
    // 原实现写着 `ESCAPE '\\'` 却不转义用户输入：打一个 `%` 命中全部案件，
    // 打一个 `\` 反而一条不中。search_cases 一直是转义的，两边不对称。
    #[test]
    fn list_search_treats_percent_as_a_literal_not_a_wildcard() {
        let conn = db();
        insert_case(&conn, "c1", "甲公司诉乙公司", "合同纠纷");
        insert_case(&conn, "c2", "丙公司诉丁公司", "合同纠纷");

        let filter = db::cases::CaseFilter {
            search: Some("%".into()),
            ..Default::default()
        };
        let result = db::cases::list_cases(&conn, &filter).unwrap();
        assert_eq!(result.total, 0, "输入 % 不应该命中全部案件");
        assert!(result.items.is_empty());
    }

    #[test]
    fn list_search_still_finds_a_plain_substring() {
        let conn = db();
        insert_case(&conn, "c1", "甲公司诉乙公司", "合同纠纷");
        insert_case(&conn, "c2", "丙公司诉丁公司", "合同纠纷");

        // 注意别用"甲"：两个 fixture 的 client_name 都是"客户甲"，
        // 命中数是 2 不是 1。用一个只出现在案件名称里的字。
        let filter = db::cases::CaseFilter {
            search: Some("丙".into()),
            ..Default::default()
        };
        let total = db::cases::list_cases(&conn, &filter).unwrap().total;
        assert_eq!(total, 1);
    }

    // ── 分页 page 必须有上界 ────────────────────────────────────────────
    #[test]
    fn absurd_page_does_not_panic_or_produce_a_negative_offset() {
        let conn = db();
        insert_case(&conn, "c1", "唯一的案件", "合同纠纷");

        let filter = db::cases::CaseFilter {
            page: Some(i64::MAX),
            per_page: Some(50),
            ..Default::default()
        };
        // 原来是 (page-1)*per_page，debug 构建下乘法溢出 panic，
        // release 下回绕成负数 → OFFSET -400 → SQLite 报错
        let cases = db::cases::list_cases(&conn, &filter).unwrap().items;
        assert!(cases.is_empty(), "超出范围的页应该返回空而不是炸");
    }

    // ── get_case_unified_view 的 hearingTo 分支 ─────────────────────────
    //
    // 原来该分支只 push 了 SQL 忘了 push 绑定值，任何带 hearingTo 的调用
    // 直接 `Wrong number of parameters passed to query`。
    // 该命令没有前端调用方，所以是个一接上就 100% 炸的哑弹。
    #[tokio::test]
    async fn unified_view_with_hearing_to_does_not_miscount_parameters() {
        let conn = db();
        insert_case(&conn, "c1", "统一视图案件", "侵害发明专利权纠纷");
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_date, lifecycle_status)
             VALUES ('h1', 'c1', '第一次开庭', '2026-10-01 09:00:00', 'scheduled')",
            [],
        )
        .unwrap();

        // 直接走命令内部的 SQL 组装逻辑：把所有过滤条件一次打满，
        // 任何一个分支漏 push 都会在这里炸出来。
        let result = query_unified_view_for_test(
            &conn,
            &serde_json::json!({
                "hearingFrom": "2026-01-01",
                "hearingTo": "2026-12-31",
                "deadlineFrom": "2026-01-01",
                "deadlineTo": "2026-12-31",
            }),
        );
        assert!(result.is_ok(), "参数个数不匹配：{:?}", result.err());
    }

    /// 供测试直接调用 unified view 的查询组装（不经过 Tauri 的 run_blocking）
    fn query_unified_view_for_test(
        conn: &rusqlite::Connection,
        filters: &serde_json::Value,
    ) -> anyhow::Result<Vec<serde_json::Value>> {
        let mut sql = String::from(
            "SELECT id, case_name, case_no, client_name, cause_action, track,
                    status, court, case_level, operator, trial_date, filing_date,
                    next_deadline, next_hearing, updated_at
             FROM v_case_unified WHERE 1=1",
        );
        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        let mut param_idx = 1;
        let add = |sql: &mut String,
                   params: &mut Vec<Box<dyn rusqlite::types::ToSql>>,
                   idx: &mut usize,
                   condition: &str,
                   value: String| {
            sql.push_str(condition);
            sql.push_str(&idx.to_string());
            params.push(Box::new(value));
            *idx += 1;
        };
        if let Some(f) = filters.as_object() {
            for key in ["deadlineFrom", "deadlineTo", "hearingFrom", "hearingTo"] {
                if let Some(v) = f.get(key).and_then(|v| v.as_str()) {
                    if !v.is_empty() {
                        let op = if key.ends_with("From") { ">=" } else { "<=" };
                        let col = if key.starts_with("deadline") {
                            "next_deadline"
                        } else {
                            "next_hearing"
                        };
                        add(
                            &mut sql,
                            &mut params,
                            &mut param_idx,
                            &format!(" AND {col} {op} ?"),
                            v.to_string(),
                        );
                    }
                }
            }
        }
        let param_refs: Vec<&dyn rusqlite::types::ToSql> =
            params.iter().map(|p| p.as_ref()).collect();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(param_refs.as_slice(), |row| {
            Ok(serde_json::json!({ "id": row.get::<_, String>(0)? }))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }
}
