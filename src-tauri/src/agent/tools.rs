use crate::bridges;
use crate::config::AppConfig;
use crate::db;
use crate::deadlines;
use crate::models::{
    CreateEventInput, CreateNodeBatchInput, CreateNodeInput, UpdateMatterInput, UpdateNodeInput,
};
use crate::reports;
use crate::workbench_db;
use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::OnceLock;

/// Strips internal machine/tool artifacts (SHA256 digests, storageMode/mynaSyncStatus flags,
/// doubled filename dates, temporary inbox paths, and Maiia/Myna offline diagnostics) from
/// lawyer-facing notes, event details, and report fields while preserving real legal substance.
pub fn sanitize_human_legal_note(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    static RE_DUP_DATE: OnceLock<Regex> = OnceLock::new();
    static RE_META_PAREN: OnceLock<Regex> = OnceLock::new();
    static RE_META_TOKEN: OnceLock<Regex> = OnceLock::new();
    static RE_INBOX_PATH: OnceLock<Regex> = OnceLock::new();
    static RE_BRIDGE_FAIL: OnceLock<Regex> = OnceLock::new();
    static RE_TOOL_CALC: OnceLock<Regex> = OnceLock::new();
    static RE_EMPTY_PAREN: OnceLock<Regex> = OnceLock::new();
    static RE_MULTI_PUNCT: OnceLock<Regex> = OnceLock::new();
    static RE_MULTI_SPACE: OnceLock<Regex> = OnceLock::new();

    let re_dup = RE_DUP_DATE.get_or_init(|| {
        Regex::new(r"(20\d{6})[_-](20\d{2}-\d{2}-\d{2})").expect("valid dup-date regex")
    });
    let re_meta_paren = RE_META_PAREN.get_or_init(|| {
        Regex::new(r"(?i)\s*[（(][^）)]*(?:sha256|storagemode\s*=|mynasyncstatus\s*=|docdate\s*[\d-])[^）)]*[）)]")
            .expect("valid meta-paren regex")
    });
    let re_meta_token = RE_META_TOKEN.get_or_init(|| {
        Regex::new(r"(?i)(?:,\s*|，\s*|\s)*(?:SHA256\s+[0-9a-fA-F.…]{4,}|storageMode\s*=\s*[a-zA-Z0-9_]+|mynaSyncStatus\s*=\s*[a-zA-Z0-9_]+|docDate\s*\d{2,4}[-/]\d{2}(?:[-/]\d{2})?)")
            .expect("valid meta-token regex")
    });
    let re_inbox = RE_INBOX_PATH.get_or_init(|| {
        Regex::new(r"(?:[，,;；\s]*)(?:暂存|现存放|存放于|存放在)?\s*00_待归案收件箱[^\s，,。；;）)]*")
            .expect("valid inbox regex")
    });
    let re_bridge = RE_BRIDGE_FAIL.get_or_init(|| {
        Regex::new(r"(?i)(?:[；;。，,\s]*|[（(])(?:Maiia|Myna)[^。；;）)]*(?:不可用|无记录|未响应|暂未响应|令牌失效|token\s*失效|无法交叉核验|未能交叉核验|无法检索|暂不可用)[^。；;）)]*[）)]?[。；;]?")
            .expect("valid bridge regex")
    });
    let re_calc = RE_TOOL_CALC.get_or_init(|| {
        Regex::new(r"(?i)经?\s*deadline_calc\s*复核\s*[:：]?")
            .expect("valid calc regex")
    });
    let re_empty_paren = RE_EMPTY_PAREN.get_or_init(|| {
        Regex::new(r"\s*[（(][\s，,；;。、]*[）)]").expect("valid empty-paren regex")
    });
    let re_punct = RE_MULTI_PUNCT.get_or_init(|| {
        Regex::new(r"([，,；;。])\s*[，,；;。]+").expect("valid multi-punct regex")
    });
    let re_space = RE_MULTI_SPACE.get_or_init(|| Regex::new(r"[ \t]{2,}").expect("valid space regex"));

    let s = re_dup.replace_all(trimmed, |caps: &regex::Captures| {
        if caps[1] == caps[2].replace('-', "") {
            caps[2].to_string()
        } else {
            caps[0].to_string()
        }
    });
    let s = re_meta_paren.replace_all(&s, "");
    let s = re_meta_token.replace_all(&s, "");
    let s = re_inbox.replace_all(&s, "");
    let s = re_bridge.replace_all(&s, "。");
    let s = re_calc.replace_all(&s, "期限复核：");
    let s = re_empty_paren.replace_all(&s, "");
    let s = re_space.replace_all(&s, " ");
    let s = re_punct.replace_all(&s, "$1");

    s.lines()
        .map(|ln| ln.trim().trim_matches(|c| c == '；' || c == ';').trim())
        .filter(|ln| !ln.is_empty() && !matches!(*ln, "。" | "，" | ","))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("。。", "。")
        .replace("，，", "，")
        .trim()
        .to_string()
}

fn sanitize_string_field(obj: &mut serde_json::Map<String, Value>, key: &str) {
    if let Some(val) = obj.get(key).and_then(|v| v.as_str()).map(str::to_string) {
        obj.insert(key.to_string(), Value::String(sanitize_human_legal_note(&val)));
    }
}

pub fn sanitize_write_tool_args(name: &str, args: &Value) -> Value {
    let mut out = args.clone();
    match name {
        "pepin_add_node" | "pepin_update_node" => {
            if let Some(obj) = out.as_object_mut() {
                sanitize_string_field(obj, "next_action");
                sanitize_string_field(obj, "progress_note");
                sanitize_string_field(obj, "source_ref");
            }
        }
        "pepin_add_nodes_batch" => {
            if let Some(items) = out.get_mut("items").and_then(|v| v.as_array_mut()) {
                for item in items {
                    if let Some(obj) = item.as_object_mut() {
                        sanitize_string_field(obj, "next_action");
                        sanitize_string_field(obj, "source_ref");
                    }
                }
            }
        }
        "pepin_done_nodes" => {
            if let Some(obj) = out.as_object_mut() {
                sanitize_string_field(obj, "note");
            }
        }
        "pepin_update_matter" => {
            if let Some(obj) = out.as_object_mut() {
                sanitize_string_field(obj, "stage_summary");
                sanitize_string_field(obj, "next_steps_summary");
            }
        }
        "pepin_add_event" => {
            if let Some(obj) = out.as_object_mut() {
                sanitize_string_field(obj, "title");
                sanitize_string_field(obj, "detail");
            }
        }
        _ => {}
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RiskLevel {
    ReadOnly,
    WriteRequiresApproval,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalPreview {
    pub title: String,
    pub risk_badge: String,
    pub summary: String,
    pub before_snapshot: Option<Value>,
}

pub fn classify_tool(name: &str) -> RiskLevel {
    match name {
        "pepin_add_node"
        | "pepin_add_nodes_batch"
        | "pepin_update_node"
        | "pepin_done_nodes"
        | "pepin_delete_nodes"
        | "pepin_update_matter"
        | "pepin_add_event"
        | "workbench_manage_todos"
        | "feishu_sync_pull"
        | "feishu_sync_push" => RiskLevel::WriteRequiresApproval,
        _ => RiskLevel::ReadOnly,
    }
}

pub fn classify_tool_with_args(name: &str, args: &Value) -> RiskLevel {
    if name == "workbench_manage_todos" {
        let act = args["action"].as_str().unwrap_or("list");
        return if act == "list" {
            RiskLevel::ReadOnly
        } else {
            RiskLevel::WriteRequiresApproval
        };
    }
    classify_tool(name)
}

pub fn tool_definitions_json() -> Vec<Value> {
    tool_definitions_json_filtered(true, true)
}

pub fn tool_definitions_json_filtered(include_maiia: bool, include_myna: bool) -> Vec<Value> {
    let all_deadline_rule_ids: Vec<String> = deadlines::list_statutory_rules()
        .into_iter()
        .map(|r| r.id)
        .collect();
    let mut tools = vec![
        json!({
            "type": "function",
            "function": {
                "name": "pepin_brief",
                "description": "读取 Pepin 案件工作台的总体 KPI、近14天紧迫节点与待人工核对清单（只读）。",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_list_matters",
                "description": "列出所有在办案件或按客户群/关键词筛选（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "client_group": { "type": "string", "description": "可选：客户分组简称" },
                        "search": { "type": "string", "description": "可选：案号/标题/专利号关键词" }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_get_matter",
                "description": "查看某件案件的完整详情（含所有排期节点、过程事件与归档文件）（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "matter_code": { "type": "string", "description": "案件编码，例如 C-101、W-102" }
                    },
                    "required": ["matter_code"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_list_nodes",
                "description": "按条件检索排期节点（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "matter_code": { "type": "string" },
                        "only_open": { "type": "boolean" },
                        "only_needs_review": { "type": "boolean" },
                        "search": { "type": "string" }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "deadline_calc",
                "description": "确定性计算中国法定节假日顺延后的法律期限（2025-2026官方日历，2027+自动标[待核对]）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "rule_id": {
                            "type": "string",
                            "enum": all_deadline_rule_ids
                        },
                        "base_date": { "type": "string", "description": "起算日期 YYYY-MM-DD" },
                        "custom_amount": { "type": "integer", "description": "可选：自定义天数或月数" }
                    },
                    "required": ["rule_id", "base_date"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "maiia_digest",
                "description": "从本地 Maiia 邮件系统拉取最新往来邮件摘要（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "default": 15 },
                        "only_unacked": { "type": "boolean", "default": false }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "maiia_search",
                "description": "在 Maiia 邮件库中检索关键词（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "default": 15 }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "myna_search",
                "description": "在 Myna OCR 与本地资料库中混合检索文件与片段（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "default": 12 }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "dossier_search",
                "description": "检索本地卷宗库中的所有案卷文件、证据编号（如证据23）、公证书号、检测报告或跨案共享文件（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "matter_code": { "type": "string", "description": "可选：如 C-101, W-102" },
                        "query": { "type": "string", "description": "文件名/证据号/公证书/关键词" }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "report_daily",
                "description": "生成指定日期（默认今天）的确定性每日办案晨报统计（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "date": { "type": "string", "description": "可选 YYYY-MM-DD" }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "report_weekly",
                "description": "生成本周（或指定日期所在周）的确定性每周总结（只读）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "date": { "type": "string", "description": "可选 YYYY-MM-DD" }
                    }
                }
            }
        }),
        // ─── Write Tools (Require Explicit Lawyer Approval) ───
        json!({
            "type": "function",
            "function": {
                "name": "pepin_add_node",
                "description": "新增正式排期节点到 Pepin 数据库（写入操作，会弹出人工确认卡片）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "matter_code": { "type": "string" },
                        "title": { "type": "string" },
                        "node_kind": { "type": "string", "enum": ["法定期限", "开庭/口审", "内部任务", "待客户决策", "待澄清事项", "WBS工作项"] },
                        "date_certainty": { "type": "string", "enum": ["正式日期", "客户约定", "内部目标", "预计窗口", "期限待核", "待通知"] },
                        "due_date": { "type": "string", "description": "YYYY-MM-DD" },
                        "due_time": { "type": "string" },
                        "status": { "type": "string" },
                        "review_status": { "type": "string", "enum": ["✅ 已核对", "🔍 待人工核对", "⚠️ 期限待核"] },
                        "source_ref": { "type": "string" },
                        "next_action": { "type": "string", "description": "精炼办案动作说明（仅写法律实质动作，严禁写SHA256/storageMode/工具报错）" },
                        "assignee": { "type": "string" }
                    },
                    "required": ["matter_code", "title"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_add_nodes_batch",
                "description": "批量新增多条排期节点到一个或多个关联案件（适合把一封多事项邮件/会议纪要拆解为多个案件下的多条任务，原子写入，弹出确认卡片）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "items": {
                            "type": "array",
                            "description": "待创建的任务列表；每条任务可指定 1 个或多个 matter_codes",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "matter_codes": {
                                        "type": "array",
                                        "items": { "type": "string" },
                                        "description": "关联案件编码列表，例如 [\"M-404\", \"M-405\"]"
                                    },
                                    "title": { "type": "string" },
                                    "node_kind": { "type": "string", "enum": ["法定期限", "开庭/口审", "内部任务", "待客户决策", "待澄清事项", "WBS工作项"] },
                                    "date_certainty": { "type": "string", "enum": ["正式日期", "客户约定", "内部目标", "预计窗口", "期限待核", "待通知"] },
                                    "start_date": { "type": "string", "description": "YYYY-MM-DD" },
                                    "due_date": { "type": "string", "description": "YYYY-MM-DD" },
                                    "due_time": { "type": "string" },
                                    "window_label": { "type": "string" },
                                    "status": { "type": "string" },
                                    "next_action": { "type": "string" },
                                    "source_ref": { "type": "string" },
                                    "assignee": { "type": "string" },
                                    "client_visible": { "type": "boolean" }
                                },
                                "required": ["matter_codes", "title"]
                            }
                        }
                    },
                    "required": ["items"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "workbench_manage_todos",
                "description": "查询或管理首页今日随手待办（list 为只读，add/complete/delete 为写入确认）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["list", "add", "complete", "delete"] },
                        "include_done": { "type": "boolean" },
                        "title": { "type": "string" },
                        "matter_code": { "type": "string" },
                        "due_date": { "type": "string" },
                        "todo_id": { "type": "integer" }
                    },
                    "required": ["action"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_update_node",
                "description": "修改既有节点的日期、状态、核对状态或内容（写入操作，弹出修改前后对比）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "node_code": { "type": "string" },
                        "title": { "type": "string" },
                        "due_date": { "type": "string" },
                        "date_certainty": { "type": "string" },
                        "status": { "type": "string" },
                        "review_status": { "type": "string" },
                        "next_action": { "type": "string", "description": "精炼下一步办案动作（严禁包含调试参数或外部服务报错）" },
                        "source_ref": { "type": "string" },
                        "progress_note": { "type": "string", "description": "简明进展备注（80字内人读法律语言，禁止SHA256/系统路径/工具失败信息）" }
                    },
                    "required": ["node_code"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_done_nodes",
                "description": "将一个或多个节点标记为已完成 + 已核对（写入操作，需人工确认）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "node_codes": { "type": "array", "items": { "type": "string" } },
                        "note": { "type": "string" }
                    },
                    "required": ["node_codes"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_delete_nodes",
                "description": "删除一个或多个节点并同步删除飞书对应记录（高风险写入操作，需人工确认）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "node_codes": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["node_codes"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_update_matter",
                "description": "更新案件阶段综述、健康状态或下一步摘要（写入操作，需人工确认）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "matter_code": { "type": "string" },
                        "stage_summary": { "type": "string", "description": "简明案件阶段摘要（人读专业法律口径）" },
                        "health_status": { "type": "string" },
                        "next_steps_summary": { "type": "string" }
                    },
                    "required": ["matter_code"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pepin_add_event",
                "description": "记录一条低噪音过程动态（沟通记录/邮件往来/进度备注）到案件时间线（写入操作，需人工确认）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "matter_code": { "type": "string" },
                        "category": { "type": "string" },
                        "title": { "type": "string" },
                        "detail": { "type": "string", "description": "简洁人读动态正文（建议80字内，严禁写SHA256、storageMode、mynaSyncStatus或工具报错）" },
                        "event_date": { "type": "string" }
                    },
                    "required": ["matter_code", "title"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "feishu_sync_pull",
                "description": "从飞书多维表格拉取最新案件与排期节点写入本地 SQLite 台账（写入操作，需人工确认）。",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "feishu_sync_push",
                "description": "将本地 SQLite 台账推送同步至飞书多维表格（写入操作，需人工确认）。",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        }),
    ];
    tools.retain(|t| {
        let name = t["function"]["name"].as_str().unwrap_or("");
        if !include_maiia && name.starts_with("maiia_") {
            return false;
        }
        if !include_myna && name.starts_with("myna_") {
            return false;
        }
        true
    });
    tools
}

pub fn build_approval_preview(config: &AppConfig, name: &str, args: &Value) -> ApprovalPreview {
    let conn_opt = db::open_conn(&config.db_path).ok();
    let today = db::today_date();
    match name {
        "pepin_add_node" => {
            let mc = args["matter_code"].as_str().unwrap_or("?");
            let title = args["title"].as_str().unwrap_or("");
            let due = args["due_date"].as_str().unwrap_or("未定");
            ApprovalPreview {
                title: format!("新增排期节点 · {mc}"),
                risk_badge: "写入数据库".into(),
                summary: format!("将在案件 {mc} 下新增节点「{title}」，截止日 {due}"),
                before_snapshot: None,
            }
        }
        "pepin_add_nodes_batch" => {
            let items = args["items"].as_array();
            let count = items.map(|a| a.len()).unwrap_or(0);
            let total_rows: usize = items
                .map(|a| {
                    a.iter()
                        .map(|it| it["matter_codes"].as_array().map(|m| m.len()).unwrap_or(1).max(1))
                        .sum()
                })
                .unwrap_or(0);
            ApprovalPreview {
                title: format!("批量新建任务（{count} 项 / 共 {total_rows} 条记录）"),
                risk_badge: "批量写入".into(),
                summary: format!("将在对应案件下原子新增共 {total_rows} 条排期节点，请核对下表参数"),
                before_snapshot: None,
            }
        }
        "workbench_manage_todos" => {
            let act = args["action"].as_str().unwrap_or("add");
            let title = args["title"].as_str().unwrap_or("");
            let tid = args["todo_id"].as_i64().unwrap_or(0);
            let summary = match act {
                "complete" => format!("将随手待办 #{tid} 标为已完成"),
                "delete" => format!("删除随手待办 #{tid}"),
                _ => format!("新增今日随手待办「{title}」"),
            };
            ApprovalPreview {
                title: format!("待办清单写入 · {act}"),
                risk_badge: "待办写入".into(),
                summary,
                before_snapshot: None,
            }
        }
        "pepin_update_node" => {
            let nc = args["node_code"].as_str().unwrap_or("?");
            let before = conn_opt
                .as_ref()
                .and_then(|c| db::get_node_by_code(c, today, nc).ok().flatten())
                .map(|n| {
                    json!({
                        "title": n.title,
                        "dueDate": n.due_date,
                        "dateCertainty": n.date_certainty,
                        "status": n.status,
                        "reviewStatus": n.review_status,
                    })
                });
            ApprovalPreview {
                title: format!("更新节点 · {nc}"),
                risk_badge: "修改排期".into(),
                summary: format!("将按右侧变更字段更新节点 {nc}"),
                before_snapshot: before,
            }
        }
        "pepin_done_nodes" => {
            let codes: Vec<&str> = args["node_codes"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            ApprovalPreview {
                title: format!("批量标记办结（{} 项）", codes.len()),
                risk_badge: "状态变更".into(),
                summary: format!("将 {} 标记为「已完成 + ✅ 已核对」", codes.join(", ")),
                before_snapshot: None,
            }
        }
        "pepin_delete_nodes" => {
            let codes: Vec<&str> = args["node_codes"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            ApprovalPreview {
                title: format!("永久删除节点（{} 项）", codes.len()),
                risk_badge: "高风险删除".into(),
                summary: format!("将从本地数据库及飞书同步删除节点：{}", codes.join(", ")),
                before_snapshot: None,
            }
        }
        "pepin_update_matter" => {
            let mc = args["matter_code"].as_str().unwrap_or("?");
            ApprovalPreview {
                title: format!("更新案件阶段综述 · {mc}"),
                risk_badge: "写入数据库".into(),
                summary: format!("将更新案件 {mc} 的阶段综述或状态"),
                before_snapshot: None,
            }
        }
        "pepin_add_event" => {
            let mc = args["matter_code"].as_str().unwrap_or("?");
            let title = args["title"].as_str().unwrap_or("");
            ApprovalPreview {
                title: format!("记入过程动态 · {mc}"),
                risk_badge: "低噪记录".into(),
                summary: format!("在案件 {mc} 时间线记录「{title}」"),
                before_snapshot: None,
            }
        }
        "feishu_sync_pull" => ApprovalPreview {
            title: "从飞书多维表格拉取同步".into(),
            risk_badge: "外部拉取".into(),
            summary: "将从已配置的飞书多维表格拉取案件与排期节点写入本地 SQLite 台账（保留本地时间点与草拟计划字段）。".into(),
            before_snapshot: None,
        },
        "feishu_sync_push" => ApprovalPreview {
            title: "推送同步至飞书多维表格".into(),
            risk_badge: "外部同步".into(),
            summary: "将本地 SQLite 最新排期与案件台账推送到飞书多维表格（不影响只读历史表）。".into(),
            before_snapshot: None,
        },
        _ => ApprovalPreview {
            title: format!("执行工具 {name}"),
            risk_badge: "写入确认".into(),
            summary: "请求确认执行工具操作".into(),
            before_snapshot: None,
        },
    }
}

pub async fn execute_tool(config: &AppConfig, name: &str, args: &Value) -> Result<(Value, bool)> {
    let sanitized_args = sanitize_write_tool_args(name, args);
    let args = &sanitized_args;
    let today = db::today_date();
    match name {
        "pepin_brief" => {
            let conn = db::open_conn(&config.db_path)?;
            let dash = db::get_dashboard(&conn, today)?;
            Ok((serde_json::to_value(dash)?, false))
        }
        "pepin_list_matters" => {
            let conn = db::open_conn(&config.db_path)?;
            let list = db::list_matters(
                &conn,
                today,
                args["client_group"].as_str(),
                args["search"].as_str(),
                false,
            )?;
            Ok((serde_json::to_value(list)?, false))
        }
        "pepin_get_matter" => {
            let mc = args["matter_code"]
                .as_str()
                .ok_or_else(|| anyhow!("缺少 matter_code"))?;
            let conn = db::open_conn(&config.db_path)?;
            let detail = db::get_matter_detail(&conn, today, mc)?;
            Ok((serde_json::to_value(detail)?, false))
        }
        "pepin_list_nodes" => {
            let conn = db::open_conn(&config.db_path)?;
            let list = db::list_nodes(
                &conn,
                today,
                args["matter_code"].as_str(),
                None,
                None,
                args["only_open"].as_bool().unwrap_or(false),
                args["only_needs_review"].as_bool().unwrap_or(false),
                args["search"].as_str(),
            )?;
            Ok((serde_json::to_value(list)?, false))
        }
        "deadline_calc" => {
            let rule_id = args["rule_id"]
                .as_str()
                .ok_or_else(|| anyhow!("缺少 rule_id"))?;
            let base_date = args["base_date"]
                .as_str()
                .ok_or_else(|| anyhow!("缺少 base_date"))?;
            let custom = args["custom_amount"].as_u64().map(|v| v as u32);
            let res = deadlines::calculate_deadline(rule_id, base_date, custom)?;
            Ok((serde_json::to_value(res)?, false))
        }
        "maiia_digest" => {
            let limit = args["limit"].as_u64().unwrap_or(15) as u32;
            let unacked = args["only_unacked"].as_bool().unwrap_or(false);
            Ok((bridges::maiia_digest(config, limit, unacked).await?, false))
        }
        "maiia_search" => {
            let query = args["query"].as_str().unwrap_or("");
            let limit = args["limit"].as_u64().unwrap_or(15) as u32;
            Ok((bridges::maiia_search(config, query, limit).await?, false))
        }
        "myna_search" => {
            let query = args["query"].as_str().unwrap_or("");
            let limit = args["limit"].as_u64().unwrap_or(12) as u32;
            Ok((bridges::myna_search(config, query, limit).await?, false))
        }
        "dossier_search" => {
            let wb = crate::workbench_db::open_workbench_conn(&config.workbench_db_path)?;
            let list = crate::dossier::list_dossier_entries(
                &wb,
                args["matter_code"].as_str(),
                None,
                None,
                None,
                args["query"].as_str(),
                Some("evidence"),
            )?;
            let slice: Vec<_> = list.into_iter().take(40).collect();
            Ok((serde_json::to_value(slice)?, false))
        }
        "report_daily" => {
            let d = args["date"]
                .as_str()
                .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                .unwrap_or(today);
            let conn = db::open_conn(&config.db_path)?;
            let brief = reports::generate_daily_brief(&conn, d)?;
            Ok((serde_json::to_value(brief)?, false))
        }
        "report_weekly" => {
            let d = args["date"]
                .as_str()
                .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                .unwrap_or(today);
            let conn = db::open_conn(&config.db_path)?;
            let wk = reports::generate_weekly_summary(&conn, d)?;
            Ok((serde_json::to_value(wk)?, false))
        }
        "pepin_add_node" => {
            let conn = db::open_conn(&config.db_path)?;
            let input = CreateNodeInput {
                matter_code: args["matter_code"]
                    .as_str()
                    .ok_or_else(|| anyhow!("缺少 matter_code"))?
                    .to_string(),
                title: args["title"]
                    .as_str()
                    .ok_or_else(|| anyhow!("缺少 title"))?
                    .to_string(),
                node_code: args["node_code"].as_str().map(str::to_string),
                node_kind: args["node_kind"].as_str().map(str::to_string),
                date_certainty: args["date_certainty"].as_str().map(str::to_string),
                due_date: args["due_date"].as_str().map(str::to_string),
                due_time: args["due_time"].as_str().map(str::to_string),
                status: args["status"].as_str().map(str::to_string),
                review_status: args["review_status"].as_str().map(str::to_string),
                source_ref: args["source_ref"].as_str().map(str::to_string),
                next_action: args["next_action"].as_str().map(str::to_string),
                assignee: args["assignee"].as_str().map(str::to_string),
                ..Default::default()
            };
            let created = db::create_node(&conn, today, input)?;
            Ok((serde_json::to_value(created)?, true))
        }
        "pepin_add_nodes_batch" => {
            let items = args["items"]
                .as_array()
                .ok_or_else(|| anyhow!("缺少 items 数组"))?;
            if items.is_empty() {
                return Err(anyhow!("items 不能为空"));
            }
            let conn = db::open_conn(&config.db_path)?;
            let tx = conn.unchecked_transaction()?;
            let mut created_all = Vec::new();
            for item in items {
                let mut matter_codes: Vec<String> = item["matter_codes"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                if matter_codes.is_empty() {
                    if let Some(mc) = item["matter_code"].as_str() {
                        if !mc.trim().is_empty() {
                            matter_codes.push(mc.trim().to_string());
                        }
                    }
                }
                let title = item["title"]
                    .as_str()
                    .ok_or_else(|| anyhow!("批量项缺少 title"))?
                    .to_string();
                let batch_in = CreateNodeBatchInput {
                    matter_codes,
                    template: CreateNodeInput {
                        matter_code: String::new(),
                        title,
                        node_kind: item["node_kind"].as_str().map(str::to_string),
                        date_certainty: item["date_certainty"].as_str().map(str::to_string),
                        start_date: item["start_date"].as_str().map(str::to_string),
                        due_date: item["due_date"].as_str().map(str::to_string),
                        due_time: item["due_time"].as_str().map(str::to_string),
                        window_label: item["window_label"].as_str().map(str::to_string),
                        status: item["status"].as_str().map(str::to_string),
                        next_action: item["next_action"].as_str().map(str::to_string),
                        source_ref: item["source_ref"].as_str().map(str::to_string),
                        assignee: item["assignee"].as_str().map(str::to_string),
                        client_visible: item["client_visible"].as_bool(),
                        ..Default::default()
                    },
                };
                let batch_created = db::create_nodes_batch(&tx, today, batch_in)?;
                created_all.extend(batch_created);
            }
            tx.commit()?;
            Ok((serde_json::to_value(created_all)?, true))
        }
        "workbench_manage_todos" => {
            let wb = workbench_db::open_workbench_conn(&config.workbench_db_path)?;
            let action = args["action"].as_str().unwrap_or("list");
            match action {
                "list" => {
                    let include_done = args["include_done"].as_bool().unwrap_or(false);
                    let list = workbench_db::list_quick_todos(&wb, include_done)?;
                    Ok((serde_json::to_value(list)?, false))
                }
                "add" => {
                    let title = args["title"]
                        .as_str()
                        .ok_or_else(|| anyhow!("缺少待办标题 title"))?;
                    let mc = args["matter_code"].as_str().unwrap_or("");
                    let due = args["due_date"].as_str().unwrap_or("");
                    let todo = workbench_db::create_quick_todo(&wb, title, mc, due)?;
                    Ok((serde_json::to_value(todo)?, true))
                }
                "complete" => {
                    let id = args["todo_id"]
                        .as_i64()
                        .ok_or_else(|| anyhow!("缺少 todo_id"))?;
                    let todo = workbench_db::toggle_quick_todo(&wb, id, true)?;
                    Ok((serde_json::to_value(todo)?, true))
                }
                "delete" => {
                    let id = args["todo_id"]
                        .as_i64()
                        .ok_or_else(|| anyhow!("缺少 todo_id"))?;
                    let ok = workbench_db::delete_quick_todo(&wb, id)?;
                    Ok((json!({ "ok": ok, "deletedId": id }), true))
                }
                other => Err(anyhow!("未知 workbench_manage_todos action: {other}")),
            }
        }
        "pepin_update_node" => {
            let nc = args["node_code"]
                .as_str()
                .ok_or_else(|| anyhow!("缺少 node_code"))?;
            let conn = db::open_conn(&config.db_path)?;
            let patch = UpdateNodeInput {
                title: args["title"].as_str().map(str::to_string),
                due_date: args["due_date"].as_str().map(str::to_string),
                date_certainty: args["date_certainty"].as_str().map(str::to_string),
                status: args["status"].as_str().map(str::to_string),
                review_status: args["review_status"].as_str().map(str::to_string),
                next_action: args["next_action"].as_str().map(str::to_string),
                source_ref: args["source_ref"].as_str().map(str::to_string),
                progress_note: args["progress_note"].as_str().map(str::to_string),
                ..Default::default()
            };
            let updated = db::update_node(&conn, today, nc, patch)?;
            Ok((serde_json::to_value(updated)?, true))
        }
        "pepin_done_nodes" => {
            let codes: Vec<String> = args["node_codes"]
                .as_array()
                .ok_or_else(|| anyhow!("缺少 node_codes"))?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            let note = args["note"].as_str();
            let conn = db::open_conn(&config.db_path)?;
            let done = db::complete_nodes(&conn, today, &codes, note)?;
            Ok((serde_json::to_value(done)?, true))
        }
        "pepin_delete_nodes" => {
            let codes: Vec<String> = args["node_codes"]
                .as_array()
                .ok_or_else(|| anyhow!("缺少 node_codes"))?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            let res = bridges::delete_nodes_with_sync(config, &codes).await?;
            Ok((res, true))
        }
        "pepin_update_matter" => {
            let mc = args["matter_code"]
                .as_str()
                .ok_or_else(|| anyhow!("缺少 matter_code"))?;
            let conn = db::open_conn(&config.db_path)?;
            let patch = UpdateMatterInput {
                stage_summary: args["stage_summary"].as_str().map(str::to_string),
                health_status: args["health_status"].as_str().map(str::to_string),
                next_steps_summary: args["next_steps_summary"].as_str().map(str::to_string),
                ..Default::default()
            };
            let updated = db::update_matter(&conn, today, mc, patch)?;
            Ok((serde_json::to_value(updated)?, true))
        }
        "pepin_add_event" => {
            let mc = args["matter_code"]
                .as_str()
                .ok_or_else(|| anyhow!("缺少 matter_code"))?
                .to_string();
            let title = args["title"]
                .as_str()
                .ok_or_else(|| anyhow!("缺少 title"))?
                .to_string();
            let conn = db::open_conn(&config.db_path)?;
            let ev = db::create_event(
                &conn,
                today,
                CreateEventInput {
                    matter_code: mc,
                    event_date: args["event_date"].as_str().map(str::to_string),
                    category: args["category"].as_str().map(str::to_string),
                    title,
                    detail: args["detail"].as_str().map(str::to_string),
                    source_channel: Some("ai-agent".into()),
                    importance: Some("normal".into()),
                    ..Default::default()
                },
            )?;
            Ok((serde_json::to_value(ev)?, true))
        }
        "feishu_sync_pull" => Ok((bridges::run_feishu_sync_pull(config).await?, true)),
        "feishu_sync_push" => Ok((bridges::run_feishu_sync_push(config).await?, true)),
        _ => Err(anyhow!("未知工具: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_human_legal_note_removes_machine_artifacts() {
        let noisy = "2026-12-07 卷宗库入库《管辖权异议申请书》（（2026）京0491民初1号_管辖权异议申请书_20261207_2026-12-07.pdf，暂存00_待归案收件箱/01官方文书，docDate 12-07）。\n文件已记录（4.4MB, SHA256 3ca8abcd709d, docDate 2026-12-07, official），现存放 00_待归案收件箱/01 官方文书（storageMode=reference, mynaSyncStatus=local_only）。程序定位：属被告方在答辩期内提出的管辖权异议。Maiia 邮件库无记录、Myna OCR 令牌失效，无法交叉核验。排期处理：经 deadline_calc 复核：12/07 起算15日至 12/22（无顺延），建议更新 C-101-02 进度。";
        let clean = sanitize_human_legal_note(noisy);
        assert!(clean.contains("_2026-12-07.pdf"));
        assert!(!clean.contains("20261207_2026-12-07"));
        assert!(!clean.contains("SHA256"));
        assert!(!clean.contains("storageMode"));
        assert!(!clean.contains("mynaSyncStatus"));
        assert!(!clean.contains("00_待归案收件箱"));
        assert!(!clean.contains("docDate"));
        assert!(!clean.contains("Maiia"));
        assert!(!clean.contains("Myna"));
        assert!(!clean.contains("deadline_calc"));
        assert!(clean.contains("属被告方在答辩期内提出的管辖权异议"));
        assert!(clean.contains("期限复核：12/07 起算15日至 12/22（无顺延）"));
    }

    #[test]
    fn test_sanitize_write_tool_args_and_filtered_definitions() {
        let raw_args = json!({
            "matter_code": "M-101",
            "title": "归档《管辖权异议申请书》",
            "detail": "文件（SHA256 abcd1234, storageMode=reference）已归档；Myna 令牌失效无法检索；已纳入卷宗。"
        });
        let cleaned = sanitize_write_tool_args("pepin_add_event", &raw_args);
        let det = cleaned["detail"].as_str().unwrap();
        assert!(!det.contains("SHA256"));
        assert!(!det.contains("Myna"));
        assert!(det.contains("已归档"));
        assert!(det.contains("已纳入卷宗"));

        let no_bridges = tool_definitions_json_filtered(false, false);
        assert!(!no_bridges.iter().any(|t| t["function"]["name"] == "maiia_search"));
        assert!(!no_bridges.iter().any(|t| t["function"]["name"] == "myna_search"));
        assert!(no_bridges.iter().any(|t| t["function"]["name"] == "pepin_update_node"));
    }
}
