use crate::deadlines::{calculate_deadline, HolidayCalendar};
use crate::models::*;
use anyhow::{anyhow, Context, Result};
use chrono::{Local, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

fn ensure_column(conn: &Connection, table: &str, col: &str, col_def: &str) -> Result<()> {
    let pragma = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&pragma)?;
    let existing: HashSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|x| x.ok())
        .collect();
    if !existing.contains(col) {
        let alter = format!("ALTER TABLE {table} ADD COLUMN {col} {col_def}");
        conn.execute(&alter, [])?;
    }
    Ok(())
}

pub fn ensure_pepin_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS matters (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            matter_code TEXT NOT NULL UNIQUE,
            client_group TEXT NOT NULL,
            case_type TEXT NOT NULL,
            title TEXT NOT NULL,
            docket_no TEXT NOT NULL DEFAULT '',
            patent_no TEXT NOT NULL DEFAULT '',
            forum TEXT NOT NULL DEFAULT '',
            parties TEXT NOT NULL DEFAULT '',
            health_status TEXT NOT NULL DEFAULT '🟢 正常推进',
            stage_summary TEXT NOT NULL DEFAULT '',
            lead_owners TEXT NOT NULL DEFAULT '',
            team_members TEXT NOT NULL DEFAULT '',
            client_visible INTEGER NOT NULL DEFAULT 0,
            internal_docket_no TEXT NOT NULL DEFAULT '',
            jinzhuli_no TEXT NOT NULL DEFAULT '',
            myna_folder_path TEXT NOT NULL DEFAULT '',
            maiia_case_line TEXT NOT NULL DEFAULT '',
            next_steps_summary TEXT NOT NULL DEFAULT '',
            feishu_record_id TEXT NOT NULL DEFAULT '',
            archived INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS matter_relations (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_matter_id INTEGER NOT NULL REFERENCES matters(id) ON DELETE CASCADE,
            target_matter_id INTEGER NOT NULL REFERENCES matters(id) ON DELETE CASCADE,
            relation_type TEXT NOT NULL DEFAULT '关联程序',
            note TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            UNIQUE(source_matter_id, target_matter_id, relation_type)
        );
        CREATE TABLE IF NOT EXISTS nodes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            node_code TEXT NOT NULL UNIQUE,
            matter_id INTEGER NOT NULL REFERENCES matters(id) ON DELETE CASCADE,
            parent_id INTEGER REFERENCES nodes(id) ON DELETE SET NULL,
            wbs_level TEXT NOT NULL DEFAULT '独立节点',
            sort_order INTEGER NOT NULL DEFAULT 0,
            title TEXT NOT NULL,
            node_kind TEXT NOT NULL DEFAULT '内部任务',
            date_certainty TEXT NOT NULL DEFAULT '预计窗口',
            start_date TEXT NOT NULL DEFAULT '',
            due_date TEXT NOT NULL DEFAULT '',
            due_time TEXT NOT NULL DEFAULT '',
            window_label TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT '未开始',
            rag_status TEXT NOT NULL DEFAULT '🟢 正常',
            assignee TEXT NOT NULL DEFAULT '',
            progress_pct INTEGER NOT NULL DEFAULT 0,
            progress_note TEXT NOT NULL DEFAULT '',
            next_action TEXT NOT NULL DEFAULT '',
            source_ref TEXT NOT NULL DEFAULT '',
            fee_rmb REAL NOT NULL DEFAULT 0,
            client_visible INTEGER NOT NULL DEFAULT 0,
            internal_draft_start TEXT NOT NULL DEFAULT '',
            internal_review_date TEXT NOT NULL DEFAULT '',
            send_client_date TEXT NOT NULL DEFAULT '',
            final_submit_note TEXT NOT NULL DEFAULT '',
            feishu_record_id TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            node_origin TEXT NOT NULL DEFAULT '手工录入',
            review_status TEXT NOT NULL DEFAULT '🔍 待人工核对'
        );
        CREATE INDEX IF NOT EXISTS idx_nodes_matter ON nodes(matter_id, sort_order);
        CREATE INDEX IF NOT EXISTS idx_nodes_parent ON nodes(parent_id, sort_order);
        CREATE INDEX IF NOT EXISTS idx_nodes_due ON nodes(due_date);
        CREATE TABLE IF NOT EXISTS process_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            matter_id INTEGER NOT NULL REFERENCES matters(id) ON DELETE CASCADE,
            node_id INTEGER REFERENCES nodes(id) ON DELETE SET NULL,
            event_date TEXT NOT NULL,
            category TEXT NOT NULL DEFAULT '沟通记录',
            title TEXT NOT NULL,
            detail TEXT NOT NULL DEFAULT '',
            local_file_path TEXT NOT NULL DEFAULT '',
            external_url TEXT NOT NULL DEFAULT '',
            maiia_folder_path TEXT NOT NULL DEFAULT '',
            myna_doc_id TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            file_id INTEGER,
            source_channel TEXT NOT NULL DEFAULT 'manual',
            importance TEXT NOT NULL DEFAULT 'normal'
        );
        CREATE INDEX IF NOT EXISTS idx_events_matter_date ON process_events(matter_id, event_date DESC);
        CREATE TABLE IF NOT EXISTS contacts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            role TEXT NOT NULL DEFAULT '客户对接人',
            organization TEXT NOT NULL DEFAULT '',
            contact_info TEXT NOT NULL DEFAULT '',
            notes TEXT NOT NULL DEFAULT '',
            feishu_record_id TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS contact_matters (
            contact_id INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
            matter_id INTEGER NOT NULL REFERENCES matters(id) ON DELETE CASCADE,
            PRIMARY KEY (contact_id, matter_id)
        );
        CREATE TABLE IF NOT EXISTS sync_state (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS matter_files (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            matter_id INTEGER NOT NULL REFERENCES matters(id) ON DELETE CASCADE,
            event_id INTEGER REFERENCES process_events(id) ON DELETE SET NULL,
            node_id INTEGER REFERENCES nodes(id) ON DELETE SET NULL,
            category TEXT NOT NULL DEFAULT '其他',
            original_name TEXT NOT NULL,
            stored_rel_path TEXT NOT NULL DEFAULT '',
            external_path TEXT NOT NULL DEFAULT '',
            storage_mode TEXT NOT NULL DEFAULT 'local',
            mime_type TEXT NOT NULL DEFAULT 'application/octet-stream',
            size_bytes INTEGER NOT NULL DEFAULT 0,
            sha256 TEXT NOT NULL DEFAULT '',
            myna_doc_id TEXT NOT NULL DEFAULT '',
            myna_folder_path TEXT NOT NULL DEFAULT '',
            myna_sha256 TEXT NOT NULL DEFAULT '',
            myna_sync_status TEXT NOT NULL DEFAULT 'local_only',
            notes TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_files_matter ON matter_files(matter_id, id DESC);
        CREATE INDEX IF NOT EXISTS idx_files_sha ON matter_files(sha256);
        CREATE TABLE IF NOT EXISTS ai_proposals (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_type TEXT NOT NULL DEFAULT 'text',
            source_ref TEXT NOT NULL DEFAULT '',
            raw_text TEXT NOT NULL DEFAULT '',
            extracted_text_preview TEXT NOT NULL DEFAULT '',
            attached_file_id INTEGER REFERENCES matter_files(id) ON DELETE SET NULL,
            model TEXT NOT NULL DEFAULT '',
            prompt_tokens INTEGER NOT NULL DEFAULT 0,
            completion_tokens INTEGER NOT NULL DEFAULT 0,
            proposal_json TEXT NOT NULL DEFAULT '{}',
            status TEXT NOT NULL DEFAULT 'pending',
            committed_summary_json TEXT NOT NULL DEFAULT '{}',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_proposals_status ON ai_proposals(status, id DESC);
        CREATE TABLE IF NOT EXISTS workflow_templates (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            code TEXT NOT NULL UNIQUE,
            name TEXT NOT NULL,
            category TEXT NOT NULL DEFAULT '通用程序',
            description TEXT NOT NULL DEFAULT '',
            anchor_label TEXT NOT NULL DEFAULT '程序起算日',
            default_parent_title TEXT NOT NULL DEFAULT '',
            is_builtin INTEGER NOT NULL DEFAULT 0,
            steps_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );",
    )?;

    // Idempotent column guards for older pepin.db files
    ensure_column(conn, "matters", "internal_docket_no", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "matters", "jinzhuli_no", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "matters", "myna_folder_path", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "matters", "maiia_case_line", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "matters", "next_steps_summary", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "matters", "feishu_record_id", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "matters", "archived", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(conn, "nodes", "node_origin", "TEXT NOT NULL DEFAULT '手工录入'")?;
    ensure_column(conn, "nodes", "review_status", "TEXT NOT NULL DEFAULT '🔍 待人工核对'")?;
    ensure_column(conn, "process_events", "file_id", "INTEGER")?;
    ensure_column(conn, "process_events", "source_channel", "TEXT NOT NULL DEFAULT 'manual'")?;
    ensure_column(conn, "process_events", "importance", "TEXT NOT NULL DEFAULT 'normal'")?;
    ensure_column(conn, "matter_files", "myna_sha256", "TEXT NOT NULL DEFAULT ''")?;
    seed_builtin_workflows_if_empty(conn)?;
    Ok(())
}

fn builtin_workflows_spec() -> Vec<(
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    serde_json::Value,
)> {
    vec![
        (
            "wf_patent_invalid_defense",
            "专利无效宣告答辩工作包",
            "专利无效",
            "自转送无效宣告请求文件之日起计算 1 个月意见陈述期限，并自动前置客户确认与初稿校核节点。",
            "无效转送/发文日",
            "无效宣告答辩与意见陈述阶段",
            serde_json::json!([
                {
                    "key": "draft_analysis",
                    "title": "梳理对比文件与权利要求无效答辩分析初稿",
                    "date_mode": "offset_workdays",
                    "offset_value": 5,
                    "duration_workdays": 3,
                    "node_kind": "WBS工作项",
                    "date_certainty": "内部目标",
                    "default_status": "进行中",
                    "next_action": "完成特征对比表与修改方案建议书"
                },
                {
                    "key": "client_confirm",
                    "title": "向客户汇报答辩思路并取得修改方案书面确认",
                    "date_mode": "before_step_workdays",
                    "ref_step_key": "submit_response",
                    "offset_value": 4,
                    "duration_workdays": 2,
                    "node_kind": "待客户决策",
                    "date_certainty": "内部目标",
                    "default_status": "待客户确认",
                    "next_action": "确认是否采用权利要求合并式修改方案"
                },
                {
                    "key": "submit_response",
                    "title": "向国知局递交专利无效意见陈述书（1个月法定届满）",
                    "date_mode": "statutory_rule",
                    "deadline_rule_id": "patent_invalid_response_1m",
                    "duration_workdays": 5,
                    "node_kind": "法定期限",
                    "date_certainty": "预计窗口",
                    "default_status": "未开始",
                    "next_action": "核对签章扫描件并在CPC系统完成电子提交"
                }
            ]),
        ),
        (
            "wf_civil_infringement_1st",
            "专利民事侵权一审应诉/举证工作包",
            "民事诉讼",
            "自签收起诉状副本之日起推算管辖权异议期（15日）、答辩期（15日）与庭前证据准备阶段。",
            "起诉状副本签收日",
            "一审应诉、管辖异议与举证质证",
            serde_json::json!([
                {
                    "key": "jurisdiction_check",
                    "title": "评估管辖权异议必要性及法定期限届满（15日）",
                    "date_mode": "statutory_rule",
                    "deadline_rule_id": "civil_jurisdiction_objection_15d",
                    "duration_workdays": 3,
                    "node_kind": "法定期限",
                    "date_certainty": "预计窗口",
                    "default_status": "未开始",
                    "next_action": "核查被告住所地、侵权行为地与连结管辖点"
                },
                {
                    "key": "draft_answer",
                    "title": "起草民事答辩状与现有技术抗辩提纲",
                    "date_mode": "before_step_workdays",
                    "ref_step_key": "file_answer",
                    "offset_value": 3,
                    "duration_workdays": 4,
                    "node_kind": "WBS工作项",
                    "date_certainty": "内部目标",
                    "default_status": "进行中",
                    "next_action": "汇总不侵权比对意见并内部复核"
                },
                {
                    "key": "file_answer",
                    "title": "提交一审民事答辩状与法定代表人身份证明",
                    "date_mode": "statutory_rule",
                    "deadline_rule_id": "civil_defense_15d",
                    "duration_workdays": 3,
                    "node_kind": "法定期限",
                    "date_certainty": "预计窗口",
                    "default_status": "未开始",
                    "next_action": "纸质/人民法院在线服务平台提交并留存回执"
                },
                {
                    "key": "evidence_bundle",
                    "title": "完成一审核心证据编目、公证及比对分析",
                    "date_mode": "offset_workdays",
                    "offset_value": 18,
                    "duration_workdays": 5,
                    "node_kind": "WBS工作项",
                    "date_certainty": "内部目标",
                    "default_status": "未开始",
                    "next_action": "按举证目录统一编号归档至Casy案卷库"
                }
            ]),
        ),
        (
            "wf_admin_litigation_1st",
            "无效决定不服行政诉讼一审起诉包",
            "行政诉讼",
            "自收到无效审查决定书之日起算 3 个月起诉绝限，倒排起诉状签署与立案材料递交节点。",
            "无效决定书发文/收悉日",
            "北京知产法院行政起诉立案阶段",
            serde_json::json!([
                {
                    "key": "client_sign",
                    "title": "定稿行政起诉状并完成客户授权委托/公证认证签署",
                    "date_mode": "before_step_workdays",
                    "ref_step_key": "file_complaint",
                    "offset_value": 6,
                    "duration_workdays": 4,
                    "node_kind": "待客户决策",
                    "date_certainty": "内部目标",
                    "default_status": "待客户确认",
                    "next_action": "提醒境外/境内客户安排用印与授权手续"
                },
                {
                    "key": "file_complaint",
                    "title": "递交行政起诉状及立案材料（3个月起诉期限届满）",
                    "date_mode": "statutory_rule",
                    "deadline_rule_id": "patent_invalid_admin_sue_3m",
                    "duration_workdays": 5,
                    "node_kind": "法定期限",
                    "date_certainty": "预计窗口",
                    "default_status": "未开始",
                    "next_action": "完成网上立案审核并缴纳案件受理费"
                }
            ]),
        ),
        (
            "wf_quote_engagement",
            "报价、委托签约与正式建卷启动包",
            "通用程序",
            "适用于新接案件从出具费率报价、签署委托协议到正式建卷开展首轮分析的标准推进链条。",
            "启动/洽谈日期",
            "立项报价、签约与建卷启动",
            serde_json::json!([
                {
                    "key": "fee_quote",
                    "title": "出具案件推进方案及分阶段律师费报价单",
                    "date_mode": "offset_workdays",
                    "offset_value": 2,
                    "duration_workdays": 2,
                    "node_kind": "待客户决策",
                    "date_certainty": "内部目标",
                    "default_status": "进行中",
                    "next_action": "发出中/英文报价摘要并跟进客户审批"
                },
                {
                    "key": "poa_sign",
                    "title": "完成法律服务合同及授权委托书签署归档",
                    "date_mode": "offset_workdays",
                    "offset_value": 5,
                    "duration_workdays": 3,
                    "node_kind": "WBS工作项",
                    "date_certainty": "内部目标",
                    "default_status": "未开始",
                    "next_action": "收到签章本后归入 05 合同与委托手续目录"
                },
                {
                    "key": "kickoff_memo",
                    "title": "建卷交底与首轮程序排期核查",
                    "date_mode": "offset_workdays",
                    "offset_value": 8,
                    "duration_workdays": 2,
                    "node_kind": "内部任务",
                    "date_certainty": "内部目标",
                    "default_status": "未开始",
                    "next_action": "拉齐团队分工、法定期限与双语交付要求"
                }
            ]),
        ),
    ]
}

fn seed_builtin_workflows_if_empty(conn: &Connection) -> Result<()> {
    let cnt: i64 = conn
        .query_row("SELECT COUNT(*) FROM workflow_templates", [], |r| r.get(0))
        .unwrap_or(0);
    if cnt > 0 {
        return Ok(());
    }
    let now = now_iso();
    for (code, name, cat, desc, anchor_label, parent_title, steps_val) in builtin_workflows_spec() {
        let steps_str = serde_json::to_string(&steps_val)?;
        conn.execute(
            "INSERT OR IGNORE INTO workflow_templates
             (code, name, category, description, anchor_label, default_parent_title, is_builtin, steps_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?8, ?9)",
            params![code, name, cat, desc, anchor_label, parent_title, steps_str, now, now],
        )?;
    }
    Ok(())
}

pub fn open_conn(db_path: &Path) -> Result<Connection> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(db_path)
        .with_context(|| format!("无法打开 Pepin 数据库: {}", db_path.display()))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;
    ensure_pepin_schema(&conn)?;
    Ok(conn)
}

pub fn now_iso() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

pub fn today_date() -> NaiveDate {
    Local::now().date_naive()
}

pub fn is_node_closed(status: &str) -> bool {
    status == "已完成" || status == "已取消"
}

pub fn is_wbs_l1(wbs_level: &str, node_kind: &str) -> bool {
    wbs_level.starts_with("L1") || node_kind == "工作包/阶段(WP)"
}

pub fn is_wbs_l2(wbs_level: &str, parent_id: Option<i64>) -> bool {
    wbs_level.starts_with("L2") || parent_id.is_some()
}

pub fn is_waiting_official(status: &str, date_certainty: &str) -> bool {
    status == "待通知" || date_certainty == "待通知"
}

pub fn is_node_needs_review(status: &str, review_status: &str) -> bool {
    !is_node_closed(status)
        && (review_status == "🔍 待人工核对" || review_status == "⚠️ 期限待核")
}

fn parse_ymd_opt(s: &str) -> Option<NaiveDate> {
    let trimmed = s.trim();
    if trimmed.len() < 10 {
        return None;
    }
    NaiveDate::parse_from_str(&trimmed[..10], "%Y-%m-%d").ok()
}

fn map_matter_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Matter> {
    Ok(Matter {
        id: row.get(0)?,
        matter_code: row.get(1)?,
        client_group: row.get(2)?,
        case_type: row.get(3)?,
        title: row.get(4)?,
        docket_no: row.get(5)?,
        patent_no: row.get(6)?,
        forum: row.get(7)?,
        parties: row.get(8)?,
        health_status: row.get(9)?,
        stage_summary: row.get(10)?,
        lead_owners: row.get(11)?,
        team_members: row.get(12)?,
        client_visible: row.get::<_, i64>(13)? != 0,
        internal_docket_no: row.get(14)?,
        jinzhuli_no: row.get(15)?,
        myna_folder_path: row.get(16)?,
        maiia_case_line: row.get(17)?,
        next_steps_summary: row.get(18)?,
        feishu_record_id: row.get(19)?,
        archived: row.get::<_, i64>(20)? != 0,
        created_at: row.get(21)?,
        updated_at: row.get(22)?,
        open_nodes_count: 0,
        real_open_nodes_count: 0,
        waiting_nodes_count: 0,
        nearest_due_date: None,
        nearest_node_title: None,
        nearest_node_code: None,
        nearest_certainty: None,
        nearest_window_label: None,
        nearest_days_remaining: None,
        is_quiet_waiting: false,
    })
}

fn map_node_row(row: &rusqlite::Row<'_>, today: NaiveDate) -> rusqlite::Result<NodeItem> {
    let due_date: String = row.get(10)?;
    let status: String = row.get(13)?;
    let review_status: String = row.get(28)?;
    let parsed_due = parse_ymd_opt(&due_date);
    let closed = is_node_closed(&status);
    let days_remaining = parsed_due.map(|d| (d - today).num_days());
    let is_overdue = !closed && days_remaining.map(|d| d < 0).unwrap_or(false);
    let needs_review = is_node_needs_review(&status, &review_status);

    Ok(NodeItem {
        id: row.get(0)?,
        node_code: row.get(1)?,
        matter_id: row.get(2)?,
        parent_id: row.get(3)?,
        wbs_level: row.get(4)?,
        sort_order: row.get(5)?,
        title: row.get(6)?,
        node_kind: row.get(7)?,
        date_certainty: row.get(8)?,
        start_date: row.get(9)?,
        due_date,
        due_time: row.get(11)?,
        window_label: row.get(12)?,
        status,
        rag_status: row.get(14)?,
        assignee: row.get(15)?,
        progress_pct: row.get(16)?,
        progress_note: row.get(17)?,
        next_action: row.get(18)?,
        source_ref: row.get(19)?,
        fee_rmb: row.get(20)?,
        client_visible: row.get::<_, i64>(21)? != 0,
        internal_draft_start: row.get(22)?,
        internal_review_date: row.get(23)?,
        send_client_date: row.get(24)?,
        final_submit_note: row.get(25)?,
        feishu_record_id: row.get(26)?,
        node_origin: row.get(27)?,
        review_status,
        created_at: row.get(29)?,
        updated_at: row.get(30)?,
        matter_code: row.get(31)?,
        matter_title: row.get(32)?,
        client_group: row.get(33)?,
        days_remaining,
        is_overdue,
        needs_review,
        child_count: 0,
    })
}

const SELECT_NODE_SQL: &str = "
    SELECT n.id, n.node_code, n.matter_id, n.parent_id, n.wbs_level, n.sort_order,
           n.title, n.node_kind, n.date_certainty, n.start_date, n.due_date, n.due_time,
           n.window_label, n.status, n.rag_status, n.assignee, n.progress_pct,
           n.progress_note, n.next_action, n.source_ref, n.fee_rmb, n.client_visible,
           n.internal_draft_start, n.internal_review_date, n.send_client_date,
           n.final_submit_note, n.feishu_record_id, n.node_origin, n.review_status,
           n.created_at, n.updated_at, m.matter_code, m.title, m.client_group
    FROM nodes n
    JOIN matters m ON m.id = n.matter_id
";

fn apply_wbs_rollups(nodes: &mut [NodeItem]) {
    let mut children_map: HashMap<i64, Vec<usize>> = HashMap::new();
    for (idx, n) in nodes.iter().enumerate() {
        if let Some(pid) = n.parent_id {
            children_map.entry(pid).or_default().push(idx);
        }
    }
    let snapshot: Vec<(i64, i64, String, String)> = nodes
        .iter()
        .map(|n| {
            (
                n.id,
                if is_node_closed(&n.status) { 100 } else { n.progress_pct },
                n.start_date.clone(),
                n.due_date.clone(),
            )
        })
        .collect();
    for n in nodes.iter_mut() {
        if let Some(child_indices) = children_map.get(&n.id) {
            if !child_indices.is_empty() {
                n.child_count = child_indices.len() as i64;
                let sum: i64 = child_indices.iter().map(|&i| snapshot[i].1).sum();
                n.progress_pct = sum / (child_indices.len() as i64);

                if n.start_date.trim().is_empty() {
                    if let Some(min_start) = child_indices
                        .iter()
                        .filter_map(|&i| {
                            let s = snapshot[i].2.trim();
                            if !s.is_empty() {
                                Some(s.to_string())
                            } else {
                                let d = snapshot[i].3.trim();
                                (!d.is_empty()).then(|| d.to_string())
                            }
                        })
                        .min()
                    {
                        n.start_date = min_start;
                    }
                }
                if n.due_date.trim().is_empty() {
                    if let Some(max_due) = child_indices
                        .iter()
                        .filter_map(|&i| {
                            let d = snapshot[i].3.trim();
                            (!d.is_empty()).then(|| d.to_string())
                        })
                        .max()
                    {
                        n.due_date = max_due;
                    }
                }
            }
        }
    }
}

pub fn list_nodes(
    conn: &Connection,
    today: NaiveDate,
    matter_code: Option<&str>,
    client_group: Option<&str>,
    status: Option<&str>,
    only_open: bool,
    only_needs_review: bool,
    search: Option<&str>,
) -> Result<Vec<NodeItem>> {
    let sql = format!(
        "{SELECT_NODE_SQL} ORDER BY CASE WHEN n.due_date = '' THEN 1 ELSE 0 END, n.due_date ASC, n.sort_order ASC, n.id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| map_node_row(row, today))?;
    let mut all_nodes = Vec::new();
    for r in rows {
        all_nodes.push(r?);
    }
    apply_wbs_rollups(&mut all_nodes);

    let search_q = search.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    let filtered = all_nodes
        .into_iter()
        .filter(|n| {
            if let Some(mc) = matter_code {
                if !mc.is_empty() && n.matter_code != mc {
                    return false;
                }
            }
            if let Some(cg) = client_group {
                if !cg.is_empty() && n.client_group != cg {
                    return false;
                }
            }
            if let Some(st) = status {
                if !st.is_empty() && n.status != st {
                    return false;
                }
            }
            if only_open && is_node_closed(&n.status) {
                return false;
            }
            if only_needs_review && !n.needs_review {
                return false;
            }
            if let Some(ref q) = search_q {
                let hay = format!(
                    "{} {} {} {} {} {}",
                    n.node_code, n.matter_code, n.title, n.client_group, n.source_ref, n.next_action
                )
                .to_lowercase();
                if !hay.contains(q) {
                    return false;
                }
            }
            true
        })
        .collect();
    Ok(filtered)
}

pub fn list_matters(
    conn: &Connection,
    today: NaiveDate,
    client_group: Option<&str>,
    search: Option<&str>,
    include_archived: bool,
) -> Result<Vec<Matter>> {
    let mut stmt = conn.prepare(
        "SELECT id, matter_code, client_group, case_type, title, docket_no, patent_no, forum,
                parties, health_status, stage_summary, lead_owners, team_members, client_visible,
                internal_docket_no, jinzhuli_no, myna_folder_path, maiia_case_line,
                next_steps_summary, feishu_record_id, archived, created_at, updated_at
         FROM matters
         ORDER BY client_group ASC, matter_code ASC",
    )?;
    let mut matters: Vec<Matter> = stmt
        .query_map([], map_matter_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let open_nodes = list_nodes(conn, today, None, None, None, true, false, None)?;
    let mut by_matter: HashMap<i64, Vec<&NodeItem>> = HashMap::new();
    for n in &open_nodes {
        by_matter.entry(n.matter_id).or_default().push(n);
    }

    for m in &mut matters {
        if let Some(list) = by_matter.get(&m.id) {
            m.open_nodes_count = list.len() as i64;
            let waiting_count = list
                .iter()
                .filter(|n| is_waiting_official(&n.status, &n.date_certainty))
                .count() as i64;
            let actionable: Vec<&&NodeItem> = list
                .iter()
                .filter(|n| {
                    !is_waiting_official(&n.status, &n.date_certainty)
                        && !(is_wbs_l1(&n.wbs_level, &n.node_kind) && n.child_count > 0)
                })
                .collect();
            m.waiting_nodes_count = waiting_count;
            m.real_open_nodes_count = actionable.len() as i64;
            m.is_quiet_waiting = m.real_open_nodes_count == 0
                && (m.waiting_nodes_count > 0 || m.health_status.contains('⚪'));

            let nearest = actionable
                .iter()
                .copied()
                .find(|n| !n.due_date.is_empty())
                .copied()
                .or_else(|| actionable.first().copied().copied())
                .or_else(|| list.iter().find(|n| !n.due_date.is_empty()).copied())
                .or_else(|| list.first().copied());

            if let Some(n) = nearest {
                m.nearest_due_date = if n.due_date.is_empty() {
                    None
                } else {
                    Some(n.due_date.clone())
                };
                m.nearest_node_title = Some(n.title.clone());
                m.nearest_node_code = Some(n.node_code.clone());
                m.nearest_certainty = Some(n.date_certainty.clone());
                if !n.window_label.trim().is_empty() {
                    m.nearest_window_label = Some(n.window_label.clone());
                }
                m.nearest_days_remaining = n.days_remaining;
            }
        } else {
            m.is_quiet_waiting = m.health_status.contains('⚪');
        }
    }

    let search_q = search.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    let filtered = matters
        .into_iter()
        .filter(|m| {
            if !include_archived && m.archived {
                return false;
            }
            if let Some(cg) = client_group {
                if !cg.is_empty() && m.client_group != cg {
                    return false;
                }
            }
            if let Some(ref q) = search_q {
                let hay = format!(
                    "{} {} {} {} {} {} {}",
                    m.matter_code, m.title, m.client_group, m.docket_no, m.patent_no, m.parties, m.stage_summary
                )
                .to_lowercase();
                if !hay.contains(q) {
                    return false;
                }
            }
            true
        })
        .collect();
    Ok(filtered)
}

pub fn list_events(conn: &Connection, matter_code: Option<&str>, limit: i64) -> Result<Vec<ProcessEvent>> {
    let mut stmt = conn.prepare(
        "SELECT e.id, e.matter_id, m.matter_code, e.node_id, e.event_date, e.category,
                e.title, e.detail, e.local_file_path, e.external_url, e.maiia_folder_path,
                e.myna_doc_id, e.source_channel, e.importance, e.created_at
         FROM process_events e
         JOIN matters m ON m.id = e.matter_id
         WHERE (?1 IS NULL OR ?1 = '' OR m.matter_code = ?1)
         ORDER BY e.event_date DESC, e.id DESC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![matter_code.unwrap_or(""), limit], |row| {
        Ok(ProcessEvent {
            id: row.get(0)?,
            matter_id: row.get(1)?,
            matter_code: row.get(2)?,
            node_id: row.get(3)?,
            event_date: row.get(4)?,
            category: row.get(5)?,
            title: row.get(6)?,
            detail: row.get(7)?,
            local_file_path: row.get(8)?,
            external_url: row.get(9)?,
            maiia_folder_path: row.get(10)?,
            myna_doc_id: row.get(11)?,
            source_channel: row.get(12)?,
            importance: row.get(13)?,
            created_at: row.get(14)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn list_files(conn: &Connection, matter_code: Option<&str>) -> Result<Vec<MatterFile>> {
    let mut stmt = conn.prepare(
        "SELECT f.id, f.matter_id, m.matter_code, m.client_group, f.event_id, f.node_id,
                f.category, f.original_name, f.stored_rel_path, f.external_path, f.storage_mode,
                f.mime_type, f.size_bytes, f.sha256, f.myna_doc_id, f.myna_folder_path,
                f.myna_sync_status, f.notes, f.created_at
         FROM matter_files f
         JOIN matters m ON m.id = f.matter_id
         WHERE (?1 IS NULL OR ?1 = '' OR m.matter_code = ?1)
         ORDER BY f.id DESC",
    )?;
    let rows = stmt.query_map(params![matter_code.unwrap_or("")], |row| {
        Ok(MatterFile {
            id: row.get(0)?,
            matter_id: row.get(1)?,
            matter_code: row.get(2)?,
            client_group: row.get(3)?,
            event_id: row.get(4)?,
            node_id: row.get(5)?,
            category: row.get(6)?,
            original_name: row.get(7)?,
            stored_rel_path: row.get(8)?,
            external_path: row.get(9)?,
            storage_mode: row.get(10)?,
            mime_type: row.get(11)?,
            size_bytes: row.get(12)?,
            sha256: row.get(13)?,
            myna_doc_id: row.get(14)?,
            myna_folder_path: row.get(15)?,
            myna_sync_status: row.get(16)?,
            notes: row.get(17)?,
            created_at: row.get(18)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_matter_detail(conn: &Connection, today: NaiveDate, matter_code: &str) -> Result<MatterDetail> {
    let matters = list_matters(conn, today, None, None, true)?;
    let matter = matters
        .into_iter()
        .find(|m| m.matter_code == matter_code || m.id.to_string() == matter_code)
        .ok_or_else(|| anyhow!("未找到案件: {matter_code}"))?;

    let nodes = list_nodes(conn, today, Some(&matter.matter_code), None, None, false, false, None)?;
    let events = list_events(conn, Some(&matter.matter_code), 100)?;
    let files = list_files(conn, Some(&matter.matter_code))?;

    let mut c_stmt = conn.prepare(
        "SELECT c.id, c.name, c.role, c.organization, c.contact_info, c.notes
         FROM contacts c
         JOIN contact_matters cm ON cm.contact_id = c.id
         WHERE cm.matter_id = ?1
         ORDER BY c.name ASC",
    )?;
    let contacts = c_stmt
        .query_map(params![matter.id], |row| {
            Ok(Contact {
                id: row.get(0)?,
                name: row.get(1)?,
                role: row.get(2)?,
                organization: row.get(3)?,
                contact_info: row.get(4)?,
                notes: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(MatterDetail {
        matter,
        nodes,
        events,
        files,
        contacts,
    })
}

pub fn get_dashboard(conn: &Connection, today: NaiveDate) -> Result<DashboardData> {
    let active_matters = list_matters(conn, today, None, None, false)?;
    let all_nodes = list_nodes(conn, today, None, None, None, false, false, None)?;
    let total_files_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM matter_files", [], |r| r.get(0))?;

    let open_nodes: Vec<NodeItem> = all_nodes
        .iter()
        .filter(|n| !is_node_closed(&n.status))
        .cloned()
        .collect();

    let near_14d_count = open_nodes
        .iter()
        .filter(|n| {
            !is_waiting_official(&n.status, &n.date_certainty)
                && matches!(n.days_remaining, Some(d) if (0..=14).contains(&d))
        })
        .count() as i64;
    let overdue_count = open_nodes
        .iter()
        .filter(|n| !is_waiting_official(&n.status, &n.date_certainty) && n.is_overdue)
        .count() as i64;
    let review_nodes: Vec<NodeItem> = open_nodes
        .iter()
        .filter(|n| n.needs_review)
        .cloned()
        .collect();

    let mut urgent_nodes: Vec<NodeItem> = open_nodes
        .iter()
        .filter(|n| {
            if is_waiting_official(&n.status, &n.date_certainty) {
                return false;
            }
            if is_wbs_l1(&n.wbs_level, &n.node_kind) && n.child_count > 0 {
                return false;
            }
            n.is_overdue
                || matches!(n.days_remaining, Some(d) if d <= 14)
                || (n.date_certainty == "正式日期"
                    && matches!(n.days_remaining, Some(d) if d <= 30))
        })
        .cloned()
        .collect();
    urgent_nodes.sort_by(|a, b| {
        a.days_remaining
            .unwrap_or(9999)
            .cmp(&b.days_remaining.unwrap_or(9999))
            .then_with(|| a.node_code.cmp(&b.node_code))
    });

    let mut group_map: BTreeMap<String, Vec<Matter>> = BTreeMap::new();
    for m in active_matters.clone() {
        group_map.entry(m.client_group.clone()).or_default().push(m);
    }

    let mut client_groups = Vec::new();
    for (cg, matters) in group_map {
        let open_node_count: i64 = matters.iter().map(|m| m.open_nodes_count).sum();
        let nearest = matters
            .iter()
            .filter_map(|m| {
                m.nearest_due_date
                    .as_ref()
                    .map(|d| (d.clone(), m.nearest_node_title.clone()))
            })
            .min_by(|a, b| a.0.cmp(&b.0));
        client_groups.push(ClientGroupSummary {
            client_group: cg,
            matter_count: matters.len() as i64,
            open_node_count,
            nearest_due_date: nearest.as_ref().map(|x| x.0.clone()),
            nearest_title: nearest.and_then(|x| x.1),
            matters,
        });
    }
    client_groups.sort_by(|a, b| {
        a.nearest_due_date
            .as_deref()
            .unwrap_or("9999-99-99")
            .cmp(b.nearest_due_date.as_deref().unwrap_or("9999-99-99"))
    });

    let recent_events = list_events(conn, None, 12)?;

    Ok(DashboardData {
        today: today.format("%Y-%m-%d").to_string(),
        kpis: DashboardKpis {
            active_matters_count: active_matters.len() as i64,
            total_nodes_count: all_nodes.len() as i64,
            open_nodes_count: open_nodes.len() as i64,
            near_14d_count,
            overdue_count,
            needs_review_count: review_nodes.len() as i64,
            total_files_count,
        },
        urgent_nodes,
        review_nodes,
        client_groups,
        recent_events,
    })
}

fn next_node_code(conn: &Connection, matter_id: i64, matter_code: &str) -> Result<String> {
    let mut stmt = conn.prepare("SELECT node_code FROM nodes WHERE matter_id = ?1")?;
    let existing: Vec<String> = stmt
        .query_map(params![matter_id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let prefix = format!("{matter_code}-");
    let mut max_num = 0i64;
    for code in existing {
        if let Some(rest) = code.strip_prefix(&prefix) {
            if let Ok(num) = rest.parse::<i64>() {
                max_num = max_num.max(num);
            }
        }
    }
    Ok(format!("{matter_code}-{:02}", max_num + 1))
}

pub fn get_node_by_code(conn: &Connection, today: NaiveDate, node_code: &str) -> Result<Option<NodeItem>> {
    let sql = format!("{SELECT_NODE_SQL} WHERE n.node_code = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query_map(params![node_code], |row| map_node_row(row, today))?;
    if let Some(r) = rows.next() {
        return Ok(Some(r?));
    }
    Ok(None)
}

pub fn create_node(conn: &Connection, today: NaiveDate, input: CreateNodeInput) -> Result<NodeItem> {
    let matter: (i64, String) = conn
        .query_row(
            "SELECT id, matter_code FROM matters WHERE matter_code = ?1 OR id = ?1",
            params![input.matter_code],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("未找到案件: {}", input.matter_code))?;

    let node_code = match input.node_code {
        Some(c) if !c.trim().is_empty() => c.trim().to_string(),
        _ => next_node_code(conn, matter.0, &matter.1)?,
    };

    let next_sort: i64 = conn.query_row(
        "SELECT COALESCE(MAX(sort_order), 0) + 10 FROM nodes WHERE matter_id = ?1",
        params![matter.0],
        |r| r.get(0),
    )?;

    let node_kind = input
        .node_kind
        .clone()
        .unwrap_or_else(|| "内部任务".into());
    let client_visible = input
        .client_visible
        .unwrap_or(node_kind.as_str() != "内部任务");
    let now = now_iso();
    let due_date = input.due_date.unwrap_or_default();
    let mut title = input.title.trim().to_string();
    if let Some(d) = parse_ymd_opt(&due_date) {
        if d.year() >= 2027 && !title.contains("[待核对]") && node_kind == "法定期限" {
            title = format!("{title} [待核对]");
        }
    }

    let clean_parent_id = input.parent_id.filter(|&v| v > 0);
    conn.execute(
        "INSERT INTO nodes (
            node_code, matter_id, parent_id, wbs_level, sort_order, title,
            node_kind, date_certainty, start_date, due_date, due_time, window_label,
            status, rag_status, assignee, progress_pct, progress_note, next_action,
            source_ref, fee_rmb, client_visible, internal_draft_start, internal_review_date,
            send_client_date, final_submit_note, feishu_record_id, created_at, updated_at,
            node_origin, review_status
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10, ?11, ?12,
            ?13, '🟢 正常', ?14, 0, ?15, ?16,
            ?17, 0, ?18, ?19, ?20, ?21, ?22, '', ?23, ?23, 'AI助手创建', ?24
        )",
        params![
            node_code,
            matter.0,
            clean_parent_id,
            input.wbs_level.unwrap_or_else(|| "独立节点".into()),
            next_sort,
            title,
            node_kind,
            input.date_certainty.unwrap_or_else(|| "预计窗口".into()),
            input.start_date.unwrap_or_default(),
            due_date,
            input.due_time.unwrap_or_default(),
            input.window_label.unwrap_or_default(),
            input.status.unwrap_or_else(|| "未开始".into()),
            input.assignee.unwrap_or_default(),
            input.progress_note.unwrap_or_default(),
            input.next_action.unwrap_or_default(),
            input.source_ref.unwrap_or_default(),
            if client_visible { 1 } else { 0 },
            input.internal_draft_start.unwrap_or_default(),
            input.internal_review_date.unwrap_or_default(),
            input.send_client_date.unwrap_or_default(),
            input.final_submit_note.unwrap_or_default(),
            now,
            input.review_status.unwrap_or_else(|| "🔍 待人工核对".into()),
        ],
    )?;

    conn.execute(
        "UPDATE matters SET updated_at = ?1 WHERE id = ?2",
        params![now, matter.0],
    )?;

    get_node_by_code(conn, today, &node_code)?
        .ok_or_else(|| anyhow!("创建节点后读取失败: {node_code}"))
}

pub fn create_nodes_batch(
    conn: &Connection,
    today: NaiveDate,
    input: CreateNodeBatchInput,
) -> Result<Vec<NodeItem>> {
    let mut codes: Vec<String> = input
        .matter_codes
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if codes.is_empty() && !input.template.matter_code.trim().is_empty() {
        codes.push(input.template.matter_code.trim().to_string());
    }
    if codes.is_empty() {
        anyhow::bail!("请至少选择一个目标案件");
    }

    let mut created = Vec::with_capacity(codes.len());
    for mc in codes {
        let mut item = input.template.clone();
        item.matter_code = mc;
        if created.len() > 0 {
            // Avoid colliding explicit node_code across multiple sibling cases
            item.node_code = None;
        }
        created.push(create_node(conn, today, item)?);
    }
    Ok(created)
}

pub fn update_node(
    conn: &Connection,
    today: NaiveDate,
    node_code: &str,
    patch: UpdateNodeInput,
) -> Result<NodeItem> {
    let existing = get_node_by_code(conn, today, node_code)?
        .ok_or_else(|| anyhow!("未找到节点: {node_code}"))?;

    let status = patch.status.unwrap_or(existing.status);
    let progress_pct = if is_node_closed(&status) {
        100
    } else {
        patch.progress_pct.unwrap_or(existing.progress_pct)
    };
    let parent_id = match patch.parent_id {
        Some(v) if v < 0 => None,
        Some(v) => Some(v),
        None => existing.parent_id,
    };
    let client_visible = patch.client_visible.unwrap_or(existing.client_visible);
    let now = now_iso();

    conn.execute(
        "UPDATE nodes SET
            title = ?1, node_kind = ?2, date_certainty = ?3, start_date = ?4,
            due_date = ?5, due_time = ?6, window_label = ?7, status = ?8,
            review_status = ?9, assignee = ?10, progress_pct = ?11,
            progress_note = ?12, next_action = ?13, source_ref = ?14,
            wbs_level = ?15, parent_id = ?16, client_visible = ?17,
            internal_draft_start = ?18, internal_review_date = ?19,
            send_client_date = ?20, final_submit_note = ?21,
            updated_at = ?22
         WHERE id = ?23",
        params![
            patch.title.unwrap_or(existing.title),
            patch.node_kind.unwrap_or(existing.node_kind),
            patch.date_certainty.unwrap_or(existing.date_certainty),
            patch.start_date.unwrap_or(existing.start_date),
            patch.due_date.unwrap_or(existing.due_date),
            patch.due_time.unwrap_or(existing.due_time),
            patch.window_label.unwrap_or(existing.window_label),
            status,
            patch.review_status.unwrap_or(existing.review_status),
            patch.assignee.unwrap_or(existing.assignee),
            progress_pct,
            patch.progress_note.unwrap_or(existing.progress_note),
            patch.next_action.unwrap_or(existing.next_action),
            patch.source_ref.unwrap_or(existing.source_ref),
            patch.wbs_level.unwrap_or(existing.wbs_level),
            parent_id,
            if client_visible { 1 } else { 0 },
            patch.internal_draft_start.unwrap_or(existing.internal_draft_start),
            patch.internal_review_date.unwrap_or(existing.internal_review_date),
            patch.send_client_date.unwrap_or(existing.send_client_date),
            patch.final_submit_note.unwrap_or(existing.final_submit_note),
            now,
            existing.id,
        ],
    )?;

    conn.execute(
        "UPDATE matters SET updated_at = ?1 WHERE id = ?2",
        params![now, existing.matter_id],
    )?;

    get_node_by_code(conn, today, node_code)?
        .ok_or_else(|| anyhow!("更新后读取节点失败: {node_code}"))
}

pub fn batch_update_nodes(
    conn: &Connection,
    today: NaiveDate,
    input: BatchUpdateNodesInput,
) -> Result<Vec<NodeItem>> {
    let mut updated = Vec::with_capacity(input.node_codes.len());
    for code in &input.node_codes {
        let patch = UpdateNodeInput {
            status: input.status.clone(),
            review_status: input.review_status.clone(),
            due_date: input.due_date.clone(),
            client_visible: input.client_visible,
            ..Default::default()
        };
        updated.push(update_node(conn, today, code, patch)?);
    }
    Ok(updated)
}

pub fn complete_nodes(
    conn: &Connection,
    today: NaiveDate,
    node_codes: &[String],
    note: Option<&str>,
) -> Result<Vec<NodeItem>> {
    let now = now_iso();
    let mut updated = Vec::new();
    for code in node_codes {
        let existing = get_node_by_code(conn, today, code)?
            .ok_or_else(|| anyhow!("未找到节点: {code}"))?;
        let new_note = match note {
            Some(n) if !n.trim().is_empty() => {
                if existing.progress_note.trim().is_empty() {
                    n.trim().to_string()
                } else {
                    format!("{} | {}", existing.progress_note.trim(), n.trim())
                }
            }
            _ => existing.progress_note,
        };
        conn.execute(
            "UPDATE nodes
             SET status = '已完成', progress_pct = 100, review_status = '✅ 已核对',
                 progress_note = ?1, updated_at = ?2
             WHERE id = ?3",
            params![new_note, now, existing.id],
        )?;
        conn.execute(
            "UPDATE matters SET updated_at = ?1 WHERE id = ?2",
            params![now, existing.matter_id],
        )?;
        if let Some(n) = get_node_by_code(conn, today, code)? {
            updated.push(n);
        }
    }
    Ok(updated)
}

pub fn delete_nodes_local(conn: &Connection, node_codes: &[String]) -> Result<Vec<(String, String)>> {
    let mut deleted = Vec::new();
    for code in node_codes {
        if let Some((id, feishu_id)) = conn
            .query_row(
                "SELECT id, feishu_record_id FROM nodes WHERE node_code = ?1",
                params![code],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        {
            conn.execute("DELETE FROM nodes WHERE id = ?1", params![id])?;
            deleted.push((code.clone(), feishu_id));
        }
    }
    Ok(deleted)
}

pub fn update_matter(
    conn: &Connection,
    today: NaiveDate,
    matter_code: &str,
    patch: UpdateMatterInput,
) -> Result<Matter> {
    let detail = get_matter_detail(conn, today, matter_code)?;
    let m = detail.matter;
    let client_visible = patch.client_visible.unwrap_or(m.client_visible);
    let now = now_iso();
    conn.execute(
        "UPDATE matters SET
            title = ?1, case_type = ?2, stage_summary = ?3, health_status = ?4,
            next_steps_summary = ?5, lead_owners = ?6, docket_no = ?7,
            patent_no = ?8, forum = ?9, parties = ?10, client_visible = ?11,
            updated_at = ?12
         WHERE id = ?13",
        params![
            patch.title.unwrap_or(m.title),
            patch.case_type.unwrap_or(m.case_type),
            patch.stage_summary.unwrap_or(m.stage_summary),
            patch.health_status.unwrap_or(m.health_status),
            patch.next_steps_summary.unwrap_or(m.next_steps_summary),
            patch.lead_owners.unwrap_or(m.lead_owners),
            patch.docket_no.unwrap_or(m.docket_no),
            patch.patent_no.unwrap_or(m.patent_no),
            patch.forum.unwrap_or(m.forum),
            patch.parties.unwrap_or(m.parties),
            if client_visible { 1 } else { 0 },
            now,
            m.id,
        ],
    )?;
    Ok(get_matter_detail(conn, today, &m.matter_code)?.matter)
}

pub fn get_event_by_id(conn: &Connection, event_id: i64) -> Result<ProcessEvent> {
    conn.query_row(
        "SELECT e.id, e.matter_id, m.matter_code, e.node_id, e.event_date, e.category,
                e.title, e.detail, e.local_file_path, e.external_url, e.maiia_folder_path,
                e.myna_doc_id, e.source_channel, e.importance, e.created_at
         FROM process_events e
         JOIN matters m ON m.id = e.matter_id
         WHERE e.id = ?1",
        params![event_id],
        |row| {
            Ok(ProcessEvent {
                id: row.get(0)?,
                matter_id: row.get(1)?,
                matter_code: row.get(2)?,
                node_id: row.get(3)?,
                event_date: row.get(4)?,
                category: row.get(5)?,
                title: row.get(6)?,
                detail: row.get(7)?,
                local_file_path: row.get(8)?,
                external_url: row.get(9)?,
                maiia_folder_path: row.get(10)?,
                myna_doc_id: row.get(11)?,
                source_channel: row.get(12)?,
                importance: row.get(13)?,
                created_at: row.get(14)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| anyhow!("未找到过程动态 #{event_id}"))
}

pub fn create_event(conn: &Connection, today: NaiveDate, input: CreateEventInput) -> Result<ProcessEvent> {
    let matter_id: i64 = conn
        .query_row(
            "SELECT id FROM matters WHERE matter_code = ?1 OR id = ?1",
            params![input.matter_code],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow!("未找到案件: {}", input.matter_code))?;

    let title = input.title.trim();
    if title.is_empty() {
        return Err(anyhow!("事件标题不能为空"));
    }

    let now = now_iso();
    let event_date = input
        .event_date
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| today.format("%Y-%m-%d").to_string());

    conn.execute(
        "INSERT INTO process_events (
            matter_id, node_id, event_date, category, title, detail,
            local_file_path, external_url, maiia_folder_path, myna_doc_id,
            created_at, file_id, source_channel, importance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '', '', '', ?8, NULL, ?9, ?10)",
        params![
            matter_id,
            input.node_id,
            event_date,
            input.category.unwrap_or_else(|| "沟通记录".into()),
            title,
            input.detail.unwrap_or_default(),
            input.local_file_path.unwrap_or_default().trim(),
            now,
            input.source_channel.unwrap_or_else(|| "casy-next".into()),
            input.importance.unwrap_or_else(|| "normal".into()),
        ],
    )?;
    conn.execute(
        "UPDATE matters SET updated_at = ?1 WHERE id = ?2",
        params![now, matter_id],
    )?;

    let last_id = conn.last_insert_rowid();
    get_event_by_id(conn, last_id)
}

pub fn update_event(conn: &Connection, event_id: i64, patch: UpdateEventInput) -> Result<ProcessEvent> {
    let existing = get_event_by_id(conn, event_id)?;
    let matter_id: i64 = if let Some(mc) = patch.matter_code.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        conn.query_row(
            "SELECT id FROM matters WHERE matter_code = ?1",
            params![mc],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow!("未找到案件: {mc}"))?
    } else {
        existing.matter_id
    };

    let event_date = patch
        .event_date
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(existing.event_date);
    let category = patch
        .category
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(existing.category);
    let title = patch
        .title
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(existing.title);
    let detail = patch.detail.unwrap_or(existing.detail);
    let importance = match patch.importance.as_deref() {
        Some("key") => "key".to_string(),
        Some("normal") => "normal".to_string(),
        _ => existing.importance,
    };
    let local_file_path = patch
        .local_file_path
        .map(|s| s.trim().to_string())
        .unwrap_or(existing.local_file_path);

    let now = now_iso();
    conn.execute(
        "UPDATE process_events
         SET matter_id = ?1, event_date = ?2, category = ?3, title = ?4,
             detail = ?5, importance = ?6, local_file_path = ?7
         WHERE id = ?8",
        params![
            matter_id,
            event_date,
            category,
            title,
            detail,
            importance,
            local_file_path,
            event_id
        ],
    )?;
    conn.execute(
        "UPDATE matters SET updated_at = ?1 WHERE id = ?2",
        params![now, matter_id],
    )?;
    get_event_by_id(conn, event_id)
}

pub fn promote_event_to_node(
    conn: &Connection,
    today: NaiveDate,
    event_id: i64,
    due_date: Option<String>,
    node_kind: Option<String>,
) -> Result<NodeItem> {
    let row = conn
        .query_row(
            "SELECT e.id, m.matter_code, e.node_id, e.event_date, e.category, e.title, e.detail
             FROM process_events e
             JOIN matters m ON m.id = e.matter_id
             WHERE e.id = ?1",
            params![event_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| anyhow!("未找到过程动态 #{event_id}"))?;

    if let Some(existing_nid) = row.2 {
        let still_exists: Option<String> = conn
            .query_row(
                "SELECT node_code FROM nodes WHERE id = ?1",
                params![existing_nid],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(code) = still_exists {
            return Err(anyhow!("该过程动态已升格为排期节点 {code}"));
        }
    }

    let created = create_node(
        conn,
        today,
        CreateNodeInput {
            matter_code: row.1,
            title: row.5,
            node_kind: node_kind.or_else(|| Some("内部任务".into())),
            date_certainty: Some(if due_date.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
                "内部目标".into()
            } else {
                "预计窗口".into()
            }),
            start_date: Some(row.3),
            due_date,
            status: Some("未开始".into()),
            next_action: if row.6.trim().is_empty() { None } else { Some(row.6) },
            source_ref: Some(format!("过程动态 #{event_id} ({})", row.4)),
            review_status: Some("🔍 待人工核对".into()),
            ..Default::default()
        },
    )?;

    conn.execute(
        "UPDATE process_events SET node_id = ?1 WHERE id = ?2",
        params![created.id, event_id],
    )?;
    Ok(created)
}

pub fn update_event_importance(conn: &Connection, event_id: i64, importance: &str) -> Result<()> {
    let norm = if importance == "key" { "key" } else { "normal" };
    let changed = conn.execute(
        "UPDATE process_events SET importance = ?1 WHERE id = ?2",
        params![norm, event_id],
    )?;
    if changed == 0 {
        return Err(anyhow!("未找到过程动态 #{event_id}"));
    }
    Ok(())
}

pub fn delete_event(conn: &Connection, event_id: i64) -> Result<()> {
    conn.execute("DELETE FROM process_events WHERE id = ?1", params![event_id])?;
    Ok(())
}

pub fn list_contacts(conn: &Connection, matter_code: Option<&str>) -> Result<Vec<ContactRecord>> {
    let filter_mc = matter_code.map(str::trim).filter(|s| !s.is_empty());
    let mut stmt = conn.prepare(
        "SELECT id, name, role, organization, contact_info, notes
         FROM contacts
         ORDER BY name ASC, id ASC",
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
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut link_stmt = conn.prepare(
        "SELECT cm.contact_id, m.matter_code
         FROM contact_matters cm
         JOIN matters m ON m.id = cm.matter_id
         ORDER BY m.matter_code ASC",
    )?;
    let mut links_map: HashMap<i64, Vec<String>> = HashMap::new();
    for pair in link_stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (cid, mc) = pair?;
        links_map.entry(cid).or_default().push(mc);
    }

    let mut out = Vec::new();
    for (id, name, role, organization, contact_info, notes) in rows {
        let matter_codes = links_map.remove(&id).unwrap_or_default();
        if let Some(mc) = filter_mc {
            if !matter_codes.iter().any(|x| x == mc) {
                continue;
            }
        }
        out.push(ContactRecord {
            id,
            name,
            role,
            organization,
            contact_info,
            notes,
            matter_codes,
        });
    }
    Ok(out)
}

pub fn upsert_contact(conn: &Connection, input: UpsertContactInput) -> Result<ContactRecord> {
    let clean_name = input.name.trim().to_string();
    if clean_name.is_empty() {
        return Err(anyhow!("关系人姓名不能为空"));
    }
    let clean_role = if input.role.trim().is_empty() {
        "客户对接人".to_string()
    } else {
        input.role.trim().to_string()
    };
    let now = now_iso();
    let tx = conn.unchecked_transaction()?;
    let contact_id = if let Some(cid) = input.id {
        let changed = tx.execute(
            "UPDATE contacts
             SET name = ?1, role = ?2, organization = ?3, contact_info = ?4, notes = ?5, updated_at = ?6
             WHERE id = ?7",
            params![
                clean_name,
                clean_role,
                input.organization.trim(),
                input.contact_info.trim(),
                input.notes.trim(),
                now,
                cid
            ],
        )?;
        if changed == 0 {
            return Err(anyhow!("未找到关系人 #{cid}"));
        }
        cid
    } else {
        tx.execute(
            "INSERT INTO contacts (name, role, organization, contact_info, notes, feishu_record_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, ?6)",
            params![
                clean_name,
                clean_role,
                input.organization.trim(),
                input.contact_info.trim(),
                input.notes.trim(),
                now
            ],
        )?;
        tx.last_insert_rowid()
    };

    tx.execute(
        "DELETE FROM contact_matters WHERE contact_id = ?1",
        params![contact_id],
    )?;
    for mc in &input.matter_codes {
        let clean_mc = mc.trim();
        if clean_mc.is_empty() {
            continue;
        }
        if let Some(mid) = tx
            .query_row(
                "SELECT id FROM matters WHERE matter_code = ?1",
                params![clean_mc],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            tx.execute(
                "INSERT OR IGNORE INTO contact_matters (contact_id, matter_id) VALUES (?1, ?2)",
                params![contact_id, mid],
            )?;
        }
    }
    tx.commit()?;

    list_contacts(conn, None)?
        .into_iter()
        .find(|c| c.id == contact_id)
        .ok_or_else(|| anyhow!("保存关系人后读取失败"))
}

pub fn delete_contact(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM contact_matters WHERE contact_id = ?1", params![id])?;
    conn.execute("DELETE FROM contacts WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn list_workflows(conn: &Connection) -> Result<Vec<WorkflowTemplate>> {
    let mut stmt = conn.prepare(
        "SELECT id, code, name, category, description, anchor_label, default_parent_title, steps_json
         FROM workflow_templates
         ORDER BY id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(WorkflowTemplate {
            id: row.get(0)?,
            code: row.get(1)?,
            name: row.get(2)?,
            category: row.get(3)?,
            description: row.get(4)?,
            anchor_label: row.get(5)?,
            default_parent_title: row.get(6)?,
            steps_json: row.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn resolve_workflow_step_dates(
    steps: &[WorkflowStepSpec],
    anchor: NaiveDate,
    anchor_date_str: &str,
) -> Result<Vec<(WorkflowPreviewStep, Option<NaiveDate>, Option<NaiveDate>)>> {
    let cal = HolidayCalendar::builtin();
    let mut step_due_dates: HashMap<String, (NaiveDate, bool, String)> = HashMap::new();

    for s in steps {
        match s.date_mode.as_str() {
            "offset_workdays" => {
                let off = s.offset_value.unwrap_or(0);
                let d = cal.add_workdays(anchor, off);
                let verified = cal.covers_year(d.year());
                let note = if off == 0 {
                    "起算日当工作日 (T+0)".to_string()
                } else {
                    format!("起算日起 +{off} 个工作日")
                };
                step_due_dates.insert(s.key.clone(), (d, verified, note));
            }
            "offset_days" => {
                let off = s.offset_value.unwrap_or(0);
                let d = anchor + chrono::Duration::days(off as i64);
                let verified = cal.covers_year(d.year());
                step_due_dates.insert(
                    s.key.clone(),
                    (d, verified, format!("起算日起 +{off} 个自然日")),
                );
            }
            "statutory_rule" => {
                if let Some(ref rid) = s.deadline_rule_id {
                    let res = calculate_deadline(rid, anchor_date_str, None)?;
                    if let Some(d) = parse_ymd_opt(&res.final_due_date) {
                        let ext_hint = if res.extended_reasons.is_empty() {
                            res.rule_label.clone()
                        } else {
                            format!(
                                "{} · 遇节假日顺延({})",
                                res.rule_label,
                                res.extended_reasons.join(" / ")
                            )
                        };
                        step_due_dates.insert(s.key.clone(), (d, res.holiday_verified, ext_hint));
                    }
                }
            }
            _ => {}
        }
    }

    let mut out = Vec::with_capacity(steps.len());
    for s in steps {
        let (due_opt, verified, base_note) = match s.date_mode.as_str() {
            "offset_workdays" | "offset_days" | "statutory_rule" => step_due_dates
                .get(&s.key)
                .map(|(d, v, note)| (Some(*d), *v, note.clone()))
                .unwrap_or((None, true, "待配置计算依据".into())),
            "before_step_workdays" => {
                let ref_key = s.ref_step_key.as_deref().unwrap_or("");
                if let Some((ref_d, ref_ver, _)) = step_due_dates.get(ref_key) {
                    let off = s.offset_value.unwrap_or(0).abs();
                    let d = cal.add_workdays(*ref_d, -off);
                    let ver = *ref_ver && cal.covers_year(d.year());
                    (
                        Some(d),
                        ver,
                        format!("参照步骤「{ref_key}」倒排 -{off} 个工作日"),
                    )
                } else {
                    (None, true, format!("等待前置步骤「{ref_key}」日期确定"))
                }
            }
            "waiting_notice" => (None, true, "等待官方通知/待排期窗口".into()),
            _ => (None, true, "固定/手工节点".into()),
        };

        let start_opt = due_opt.map(|d| {
            let dur = s.duration_workdays.unwrap_or(0);
            if dur > 0 {
                cal.add_workdays(d, -dur)
            } else {
                d
            }
        });
        let due_str = due_opt
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        let start_str = start_opt
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        let mut date_certainty = s
            .date_certainty
            .clone()
            .filter(|x| !x.trim().is_empty())
            .unwrap_or_else(|| {
                if s.date_mode == "waiting_notice" {
                    "待通知".into()
                } else {
                    "内部目标".into()
                }
            });
        let mut default_status = s
            .default_status
            .clone()
            .filter(|x| !x.trim().is_empty())
            .unwrap_or_else(|| {
                if s.date_mode == "waiting_notice" {
                    "待通知".into()
                } else {
                    "未开始".into()
                }
            });
        let mut title = s.title.clone();
        let mut derivation_note = base_note;
        if !verified {
            date_certainty = "期限待核".into();
            if !is_node_closed(&default_status) {
                default_status = "待核验".into();
            }
            if !title.contains("[待核对]") {
                title = format!("[待核对] {title}");
            }
            derivation_note = format!("{derivation_note} · [待核对] 目标年份尚未导入国务院节假日日历");
        }

        out.push((
            WorkflowPreviewStep {
                key: s.key.clone(),
                title,
                node_kind: s
                    .node_kind
                    .clone()
                    .filter(|x| !x.trim().is_empty())
                    .unwrap_or_else(|| "WBS工作项".into()),
                date_certainty,
                default_status,
                start_date: start_str,
                due_date: due_str,
                derivation_note,
                holiday_verified: verified,
                next_action: s.next_action.clone().unwrap_or_default(),
            },
            start_opt,
            due_opt,
        ));
    }
    Ok(out)
}

pub fn preview_workflow(
    conn: &Connection,
    template_code: &str,
    anchor_date_str: &str,
) -> Result<WorkflowPreviewResult> {
    let wf = list_workflows(conn)?
        .into_iter()
        .find(|w| w.code == template_code)
        .ok_or_else(|| anyhow!("未找到程序模板: {template_code}"))?;
    let anchor = NaiveDate::parse_from_str(anchor_date_str.trim(), "%Y-%m-%d")
        .map_err(|e| anyhow!("锚点日期格式应为 YYYY-MM-DD: {e}"))?;
    let steps: Vec<WorkflowStepSpec> = serde_json::from_str(&wf.steps_json)?;
    let resolved = resolve_workflow_step_dates(&steps, anchor, anchor_date_str)?;
    let preview_steps: Vec<WorkflowPreviewStep> = resolved.into_iter().map(|(p, _, _)| p).collect();
    let has_unverified_year = preview_steps.iter().any(|s| !s.holiday_verified);
    let parent_title = if wf.default_parent_title.trim().is_empty() {
        wf.name.clone()
    } else {
        wf.default_parent_title.clone()
    };
    Ok(WorkflowPreviewResult {
        template_code: wf.code,
        template_name: wf.name,
        parent_title,
        anchor_date: anchor.format("%Y-%m-%d").to_string(),
        steps: preview_steps,
        has_unverified_year,
    })
}

pub fn upsert_workflow_template(
    conn: &Connection,
    input: UpsertWorkflowInput,
) -> Result<WorkflowTemplate> {
    let clean_name = input.name.trim().to_string();
    if clean_name.is_empty() {
        return Err(anyhow!("程序模板名称不能为空"));
    }
    let clean_steps: Vec<WorkflowStepSpec> = input
        .steps
        .into_iter()
        .enumerate()
        .filter(|(_, s)| !s.title.trim().is_empty())
        .map(|(idx, mut s)| {
            if s.key.trim().is_empty() {
                s.key = format!("s{}", idx + 1);
            }
            s.title = s.title.trim().to_string();
            s
        })
        .collect();
    if clean_steps.is_empty() {
        return Err(anyhow!("程序模板至少需要保留 1 个有效步骤"));
    }
    let steps_json = serde_json::to_string(&clean_steps)?;
    let now = now_iso();
    let cat = if input.category.trim().is_empty() {
        "通用程序".to_string()
    } else {
        input.category.trim().to_string()
    };
    let anchor_lbl = if input.anchor_label.trim().is_empty() {
        "程序起算日".to_string()
    } else {
        input.anchor_label.trim().to_string()
    };
    let parent_title = if input.default_parent_title.trim().is_empty() {
        clean_name.clone()
    } else {
        input.default_parent_title.trim().to_string()
    };

    let target_id = if let Some(tid) = input.id {
        let changed = conn.execute(
            "UPDATE workflow_templates
             SET name = ?1, category = ?2, description = ?3, anchor_label = ?4,
                 default_parent_title = ?5, steps_json = ?6, updated_at = ?7
             WHERE id = ?8",
            params![
                clean_name,
                cat,
                input.description.trim(),
                anchor_lbl,
                parent_title,
                steps_json,
                now,
                tid
            ],
        )?;
        if changed == 0 {
            return Err(anyhow!("未找到程序模板 #{tid}"));
        }
        tid
    } else {
        let code = input
            .code
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "wf_custom_{}",
                    uuid::Uuid::new_v4().to_string().replace('-', "")[..8].to_string()
                )
            });
        conn.execute(
            "INSERT INTO workflow_templates
             (code, name, category, description, anchor_label, default_parent_title, is_builtin, steps_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?8)",
            params![
                code,
                clean_name,
                cat,
                input.description.trim(),
                anchor_lbl,
                parent_title,
                steps_json,
                now
            ],
        )?;
        conn.last_insert_rowid()
    };

    list_workflows(conn)?
        .into_iter()
        .find(|w| w.id == target_id)
        .ok_or_else(|| anyhow!("保存程序模板后读取失败"))
}

pub fn delete_workflow_template(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM workflow_templates WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn reset_builtin_workflows(conn: &Connection) -> Result<Vec<WorkflowTemplate>> {
    let now = now_iso();
    for (code, name, cat, desc, anchor_label, parent_title, steps_val) in builtin_workflows_spec() {
        let steps_str = serde_json::to_string(&steps_val)?;
        conn.execute(
            "INSERT INTO workflow_templates
             (code, name, category, description, anchor_label, default_parent_title, is_builtin, steps_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?8, ?9)
             ON CONFLICT(code) DO UPDATE SET
               name = excluded.name,
               category = excluded.category,
               description = excluded.description,
               anchor_label = excluded.anchor_label,
               default_parent_title = excluded.default_parent_title,
               is_builtin = 1,
               steps_json = excluded.steps_json,
               updated_at = excluded.updated_at",
            params![code, name, cat, desc, anchor_label, parent_title, steps_str, now, now],
        )?;
    }
    list_workflows(conn)
}

pub fn apply_workflow_selected(
    conn: &Connection,
    today: NaiveDate,
    template_code: &str,
    matter_code: &str,
    anchor_date_str: &str,
    selected_keys: Option<&[String]>,
) -> Result<Vec<NodeItem>> {
    let wf = list_workflows(conn)?
        .into_iter()
        .find(|w| w.code == template_code)
        .ok_or_else(|| anyhow!("未找到程序模板: {template_code}"))?;

    let anchor = NaiveDate::parse_from_str(anchor_date_str.trim(), "%Y-%m-%d")
        .map_err(|e| anyhow!("锚点日期格式应为 YYYY-MM-DD: {e}"))?;
    let steps: Vec<WorkflowStepSpec> = serde_json::from_str(&wf.steps_json)?;
    let resolved = resolve_workflow_step_dates(&steps, anchor, anchor_date_str)?;
    let key_filter: Option<HashSet<&str>> = selected_keys.map(|keys| keys.iter().map(|k| k.as_str()).collect());

    let parent_title = if wf.default_parent_title.trim().is_empty() {
        wf.name.clone()
    } else {
        wf.default_parent_title.clone()
    };
    let parent = create_node(
        conn,
        today,
        CreateNodeInput {
            matter_code: matter_code.to_string(),
            title: parent_title,
            node_kind: Some("工作包/阶段(WP)".into()),
            date_certainty: Some("预计窗口".into()),
            start_date: Some(anchor.format("%Y-%m-%d").to_string()),
            status: Some("进行中".into()),
            review_status: Some("🔍 待人工核对".into()),
            wbs_level: Some("L1-阶段(Phase)".into()),
            source_ref: Some(format!("程序模板: {}", wf.code)),
            ..Default::default()
        },
    )?;

    let mut created = vec![parent.clone()];
    for (p, _, _) in resolved {
        if let Some(ref set) = key_filter {
            if !set.contains(p.key.as_str()) {
                continue;
            }
        }
        let child = create_node(
            conn,
            today,
            CreateNodeInput {
                matter_code: matter_code.to_string(),
                parent_id: Some(parent.id),
                wbs_level: Some("L2-模块(Module)".into()),
                title: p.title,
                node_kind: Some(p.node_kind),
                date_certainty: Some(p.date_certainty),
                start_date: if p.start_date.is_empty() { None } else { Some(p.start_date) },
                due_date: if p.due_date.is_empty() { None } else { Some(p.due_date) },
                status: Some(p.default_status),
                next_action: if p.next_action.is_empty() { None } else { Some(p.next_action) },
                source_ref: Some(format!("程序模板: {}", wf.code)),
                review_status: Some(if p.holiday_verified {
                    "🔍 待人工核对".into()
                } else {
                    "⚠️ 期限待核".into()
                }),
                ..Default::default()
            },
        )?;
        created.push(child);
    }

    if let Some(max_due) = created[1..]
        .iter()
        .filter(|c| !c.due_date.trim().is_empty())
        .map(|c| c.due_date.clone())
        .max()
    {
        if let Ok(updated_parent) = update_node(
            conn,
            today,
            &parent.node_code,
            UpdateNodeInput {
                due_date: Some(max_due),
                ..Default::default()
            },
        ) {
            created[0] = updated_parent;
        }
    }

    Ok(created)
}

pub fn apply_workflow(
    conn: &Connection,
    today: NaiveDate,
    template_code: &str,
    matter_code: &str,
    anchor_date_str: &str,
) -> Result<Vec<NodeItem>> {
    apply_workflow_selected(conn, today, template_code, matter_code, anchor_date_str, None)
}

use chrono::Datelike;

#[cfg(test)]
pub mod tests {
    use super::*;
    use tempfile::NamedTempFile;

    pub fn init_schema_for_conn(conn: &Connection) {
        ensure_pepin_schema(conn).unwrap();

        conn.execute(
            "INSERT INTO matters (matter_code, client_group, case_type, title, created_at, updated_at)
             VALUES ('T-01', '测试客户', '专利无效', '测试专利无效案', '2026-12-01', '2026-12-01')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn test_open_conn_bootstraps_clean_machine_empty_db() {
        let tmp_dir = tempfile::TempDir::new().unwrap();
        let nested_db = tmp_dir.path().join("clean_mac").join("data").join("pepin.db");
        let conn = open_conn(&nested_db).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();

        let dash = get_dashboard(&conn, today).unwrap();
        assert_eq!(dash.kpis.active_matters_count, 0);
        assert_eq!(dash.kpis.open_nodes_count, 0);

        let matters = list_matters(&conn, today, None, None, false).unwrap();
        assert!(matters.is_empty());

        let wb_path = tmp_dir.path().join("wb.db");
        let wb = crate::workbench_db::open_workbench_conn(&wb_path).unwrap();
        let rhythm = crate::workbench_db::get_today_rhythm(&wb, &conn, today).unwrap();
        assert!(rhythm.pinned_node_codes.is_empty());
    }

    pub fn setup_test_db() -> (NamedTempFile, Connection) {
        let tmp = NamedTempFile::new().unwrap();
        let conn = open_conn(tmp.path()).unwrap();
        init_schema_for_conn(&conn);
        (tmp, conn)
    }

    #[test]
    fn test_needs_review_strict_and_complete_nodes() {
        let (_tmp, conn) = setup_test_db();
        let today = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();

        let n1 = create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "T-01".into(),
                title: "已核对客户确认项".into(),
                due_date: Some("2026-12-05".into()),
                status: Some("待客户确认".into()),
                review_status: Some("✅ 已核对".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(n1.node_code, "T-01-01");
        assert!(!n1.needs_review);

        let n2 = create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "T-01".into(),
                title: "待核对绝限".into(),
                due_date: Some("2026-12-10".into()),
                status: Some("待核验".into()),
                review_status: Some("⚠️ 期限待核".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(n2.node_code, "T-01-02");
        assert!(n2.needs_review);

        let dash = get_dashboard(&conn, today).unwrap();
        assert_eq!(dash.kpis.open_nodes_count, 2);
        assert_eq!(dash.kpis.needs_review_count, 1);

        let done = complete_nodes(&conn, today, &["T-01-02".into()], Some("已核验完成")).unwrap();
        assert_eq!(done[0].status, "已完成");
        assert_eq!(done[0].review_status, "✅ 已核对");
        let dash2 = get_dashboard(&conn, today).unwrap();
        assert_eq!(dash2.kpis.needs_review_count, 0);
        assert_eq!(dash2.kpis.open_nodes_count, 1);
    }

    #[test]
    fn test_live_pepin_db_readonly_smoke() {
        let cfg = crate::config::AppConfig::load();
        let p = &cfg.db_path;
        if !p.exists() {
            return;
        }
        let wal_exists = Path::new(&format!("{}-wal", p.display())).exists();
        let conn = if wal_exists {
            Connection::open_with_flags(
                p,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .unwrap()
        } else {
            let uri = format!("file:{}?mode=ro&immutable=1", p.display());
            Connection::open_with_flags(
                uri,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_URI
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .unwrap()
        };
        let dash = get_dashboard(&conn, today_date()).unwrap();
        assert!(dash.kpis.active_matters_count >= 18);
        assert_eq!(dash.kpis.needs_review_count, 2);
        let matters = list_matters(&conn, today_date(), None, None, false).unwrap();
        let active_cnt = matters.iter().filter(|m| !m.is_quiet_waiting).count();
        let waiting_cnt = matters.iter().filter(|m| m.is_quiet_waiting).count();
        assert!(active_cnt >= 9 && waiting_cnt >= 9);
        assert!(!cfg.mimo_api_key.trim().is_empty());
    }

    #[test]
    fn test_batch_create_update_and_quiet_waiting_ledger() {
        let (_tmp, conn) = setup_test_db();
        let today = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        conn.execute(
            "INSERT INTO matters (matter_code, client_group, case_type, title, health_status, created_at, updated_at)
             VALUES ('T-02', '测试客户', '民事诉讼', '平行诉讼案二', '🟢 正常推进', '2026-12-01', '2026-12-01'),
                    ('T-WAIT', '测试客户', '行政诉讼', '静默等开庭案', '⚪ 待通知', '2026-12-01', '2026-12-01')",
            [],
        )
        .unwrap();

        let created = create_nodes_batch(
            &conn,
            today,
            CreateNodeBatchInput {
                matter_codes: vec!["T-01".into(), "T-02".into()],
                template: CreateNodeInput {
                    title: "第三次证据交换听证".into(),
                    node_kind: Some("开庭/口审".into()),
                    date_certainty: Some("正式日期".into()),
                    due_date: Some("2026-12-03".into()),
                    due_time: Some("09:30".into()),
                    internal_draft_start: Some("2026-12-01".into()),
                    internal_review_date: Some("2026-12-02".into()),
                    send_client_date: Some("2026-12-02".into()),
                    client_visible: Some(true),
                    ..Default::default()
                },
            },
        )
        .unwrap();
        assert_eq!(created.len(), 2);
        assert_eq!(created[0].matter_code, "T-01");
        assert_eq!(created[1].matter_code, "T-02");
        assert_eq!(created[0].internal_draft_start, "2026-12-01");
        assert!(created[0].client_visible);

        // Waiting placeholder node
        create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "T-WAIT".into(),
                title: "等待一审开庭通知".into(),
                node_kind: Some("开庭/口审".into()),
                date_certainty: Some("预计窗口".into()),
                due_date: Some("2027-03-26".into()),
                window_label: Some("预计 2027 年第一季度".into()),
                status: Some("待通知".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let matters = list_matters(&conn, today, None, None, false).unwrap();
        let wait_m = matters.iter().find(|m| m.matter_code == "T-WAIT").unwrap();
        let active_m = matters.iter().find(|m| m.matter_code == "T-01").unwrap();
        assert!(wait_m.is_quiet_waiting);
        assert_eq!(wait_m.real_open_nodes_count, 0);
        assert_eq!(wait_m.waiting_nodes_count, 1);
        assert!(!active_m.is_quiet_waiting);
        assert_eq!(active_m.real_open_nodes_count, 1);

        let batch_up = batch_update_nodes(
            &conn,
            today,
            BatchUpdateNodesInput {
                node_codes: vec![created[0].node_code.clone(), created[1].node_code.clone()],
                review_status: Some("✅ 已核对".into()),
                client_visible: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(batch_up.len(), 2);
        assert_eq!(batch_up[0].review_status, "✅ 已核对");
        assert!(!batch_up[1].client_visible);
    }

    #[test]
    fn test_comprehensive_task_planning_and_reporting_pipeline() {
        let tmp_dir = tempfile::TempDir::new().unwrap();
        let mut cfg = crate::config::AppConfig::load();
        cfg.sandbox_mode = true;
        cfg.casy_data_dir = tmp_dir.path().join("casy_data");
        cfg.pepin_root = cfg.casy_data_dir.join("pepin");
        cfg.db_path = cfg.casy_data_dir.join("data").join("pepin.db");
        cfg.workbench_db_path = cfg.casy_data_dir.join("casy_workbench.db");
        cfg.reports_dir = cfg.casy_data_dir.join("reports");
        cfg.sessions_dir = cfg.casy_data_dir.join("sessions");

        let conn = open_conn(&cfg.db_path).unwrap();
        let wb = crate::workbench_db::open_workbench_conn(&cfg.workbench_db_path).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();

        // 1. Clean DB auto-seeds 4 built-in WBS legal workflow templates
        let workflows = list_workflows(&conn).unwrap();
        assert_eq!(workflows.len(), 4);

        // 2. All 23 statutory deadline rules compute cleanly (2026 holiday aware & 2027+ flagged)
        let rules = crate::deadlines::list_statutory_rules();
        assert!(rules.len() >= 22);
        for r in &rules {
            let calc = calculate_deadline(&r.id, "2026-12-03", Some(30)).unwrap();
            assert!(!calc.final_due_date.is_empty());
        }
        let d2027 = calculate_deadline("patent_invalid_admin_sue_3m", "2026-11-15", None).unwrap();
        assert!(!d2027.holiday_verified);
        assert!(d2027.warning.is_some());

        // 3. Case intake seeds initial phase + starter node + WBS directory
        let rules_cfg = crate::pocket::load_pocket_rules(&cfg);
        let intake = crate::procedures::create_case_intake(
            &conn,
            &wb,
            &rules_cfg,
            crate::procedures::CaseIntakeDraft {
                matter_code: "XL-901".into(),
                client_group: "星澜光电".into(),
                procedure_track: "patent_invalidation".into(),
                title: "星澜光电专利无效答辩全流程测试案".into(),
                docket_no: "4W199999".into(),
                patent_no: "ZL202110880012.3".into(),
                forum: "国家知识产权局".into(),
                anchor_date: "2026-12-03".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(intake.matter.matter_code, "XL-901");

        // 4. Applying workflow creates L1 parent with rolled-up due_date + L2 children
        let wf_nodes = apply_workflow(
            &conn,
            today,
            "wf_patent_invalid_defense",
            "XL-901",
            "2026-12-03",
        )
        .unwrap();
        assert_eq!(wf_nodes.len(), 4);
        assert!(!wf_nodes[0].due_date.is_empty());

        // 5. Completing 1 child updates L1 rollup progress > 0, and quiet-waiting node never pollutes alerts
        let child_code = wf_nodes[1].node_code.clone();
        complete_nodes(&conn, today, &[child_code], Some("初稿复核完成")).unwrap();
        let all_xl901 = list_nodes(&conn, today, Some("XL-901"), None, None, false, false, None).unwrap();
        let parent_node = all_xl901.iter().find(|n| n.node_code == wf_nodes[0].node_code).unwrap();
        assert!(parent_node.progress_pct > 0);
        assert_eq!(parent_node.child_count, 3);

        // Create a quiet-waiting node that happens to fall within 7 days — must NOT trigger near_14d/urgent!
        let _wait = create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "XL-901".into(),
                title: "等合议组通知开庭窗口".into(),
                date_certainty: Some("待通知".into()),
                due_date: Some("2026-12-06".into()),
                status: Some("待通知".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let dash = get_dashboard(&conn, today).unwrap();
        assert!(!dash.urgent_nodes.iter().any(|n| n.status == "待通知"));

        // 6. Top-3 pins, focus session, quick todo & Universal OmniComposer preview
        let target_pin = wf_nodes[2].node_code.clone();
        crate::workbench_db::toggle_daily_pin(&wb, &conn, "2026-12-03", &target_pin).unwrap();
        crate::workbench_db::record_focus_session(
            &wb,
            &conn,
            today,
            crate::workbench_db::RecordFocusInput {
                matter_code: "XL-901".into(),
                node_code: target_pin.clone(),
                title: "审阅无效答辩稿".into(),
                minutes: 25,
                date_ymd: None,
            },
        )
        .unwrap();
        let rhythm = crate::workbench_db::get_today_rhythm(&wb, &conn, today).unwrap();
        assert!(rhythm.pinned_node_codes.contains(&target_pin));
        assert_eq!(rhythm.focus_minutes_today, 25);

        let omni_prev = crate::pocket::preview_universal_input(
            &conn,
            Some(&wb),
            "12月18日上午9点 半小时后提交XL-901答辩稿",
            Some("XL-901"),
        )
        .unwrap();
        assert_eq!(omni_prev.matter_code, "XL-901");

        // 7. Playbook recommender + WBS Excel & client-safe/partner HTML report exports
        let playbooks = crate::recommender::load_playbooks(&cfg).unwrap();
        assert!(!playbooks.is_empty());
        let rec_bundle = crate::recommender::analyze_with_connections(
            &conn,
            Some(&wb),
            &playbooks,
            &crate::recommender::RecommendationRequest {
                mode: "matter_flow".into(),
                matter_code: Some("XL-901".into()),
                extract_text: Some(false),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert!(!rec_bundle.items.is_empty());

        let (xlsx_path, xlsx_bytes) =
            crate::bridges::export_wbs_xlsx_pure_rust(&cfg, "all", Some("XL-901")).unwrap();
        assert!(Path::new(&xlsx_path).exists() && xlsx_bytes > 500);

        let pro_html = crate::reports::export_professional_report(
            &cfg,
            &crate::reports::ProfessionalReportRequest {
                scope: "matter".into(),
                client_group: None,
                matter_code: Some("XL-901".into()),
                template: Some("executive-ledger".into()),
                audience: Some("client-safe".into()),
                reference_date: Some("2026-12-03".into()),
                custom_title: None,
                executive_note: None,
                ..Default::default()
            },
            "html",
        )
        .unwrap();
        assert!(Path::new(&pro_html.path).exists() && pro_html.bytes > 500);

        let daily = crate::reports::export_report_to_disk(
            &cfg,
            "daily",
            "html",
            "executive",
            "2026-12-03",
            None,
        )
        .unwrap();
        assert!(Path::new(&daily.path).exists());

        // 8. Verify agent tools JSON exposes all 23 statutory deadline rules dynamically
        let tools_json = crate::agent::tools::tool_definitions_json();
        let dl_tool = tools_json
            .iter()
            .find(|v| v["function"]["name"] == "deadline_calc")
            .unwrap();
        let enum_len = dl_tool["function"]["parameters"]["properties"]["rule_id"]["enum"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(enum_len, rules.len());
    }

    #[test]
    fn test_workflow_preview_studio_event_promote_and_contacts() {
        let (_tmp, conn) = setup_test_db();
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();

        // 1. Preview built-in workflow in 2027 unverified range -> [待核对] guard
        let prev = preview_workflow(&conn, "wf_admin_litigation_1st", "2026-12-06").unwrap();
        assert_eq!(prev.steps.len(), 2);
        assert!(prev.has_unverified_year);
        assert!(prev.steps[1].title.contains("[待核对]"));

        // 2. Custom template create + update + apply selected + reset built-in preserves custom
        let custom = upsert_workflow_template(
            &conn,
            UpsertWorkflowInput {
                name: "自定义核查工作包".into(),
                category: "通用程序".into(),
                anchor_label: "收到日".into(),
                default_parent_title: "核查阶段".into(),
                description: "测试自定义模板".into(),
                steps: vec![WorkflowStepSpec {
                    key: "s1".into(),
                    title: "第一核查步".into(),
                    date_mode: "offset_workdays".into(),
                    offset_value: Some(2),
                    duration_workdays: Some(1),
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
        let all_wf = reset_builtin_workflows(&conn).unwrap();
        assert!(all_wf.iter().any(|w| w.code == custom.code));
        assert_eq!(all_wf.iter().filter(|w| w.code.starts_with("wf_")).count(), 5);

        // 3. Process event promotion (once only)
        let ev = create_event(
            &conn,
            today,
            CreateEventInput {
                matter_code: "T-01".into(),
                title: "与合议庭沟通口审时间".into(),
                detail: Some("需提交委托书补充件".into()),
                local_file_path: Some("/tmp/mock-service.pdf".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ev.local_file_path, "/tmp/mock-service.pdf");
        let updated_ev = update_event(
            &conn,
            ev.id,
            UpdateEventInput {
                event_date: Some("2026-12-05".into()),
                category: Some("送达/官文".into()),
                title: Some("收到合议庭口审时间通知".into()),
                detail: Some("已确认需补交授权委托书".into()),
                importance: Some("key".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(updated_ev.event_date, "2026-12-05");
        assert_eq!(updated_ev.category, "送达/官文");
        assert_eq!(updated_ev.importance, "key");
        assert_eq!(updated_ev.title, "收到合议庭口审时间通知");
        let promoted = promote_event_to_node(&conn, today, ev.id, Some("2026-12-18".into()), None).unwrap();
        assert_eq!(promoted.matter_code, "T-01");
        assert!(promote_event_to_node(&conn, today, ev.id, None, None).is_err());

        // 4. Contacts CRUD + matter linking
        let c = upsert_contact(
            &conn,
            UpsertContactInput {
                name: "林助理".into(),
                role: "合议庭/法官".into(),
                organization: "示例知产法院".into(),
                contact_info: "010-88889999".into(),
                notes: "周二周四接听".into(),
                matter_codes: vec!["T-01".into()],
                ..Default::default()
            },
        )
        .unwrap();
        let contacts = list_contacts(&conn, Some("T-01")).unwrap();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].id, c.id);
        delete_contact(&conn, c.id).unwrap();
        assert!(list_contacts(&conn, Some("T-01")).unwrap().is_empty());
    }
}
