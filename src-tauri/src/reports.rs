use crate::config::{
    resolve_python_bin, AppConfig, EMBEDDED_FONT_CINZEL, EMBEDDED_FONT_GARAMOND,
    EMBEDDED_FONT_JAKARTA, EMBEDDED_FONT_JETBRAINS, EMBEDDED_FONT_PLAYFAIR,
    EMBEDDED_PAPER_FIBER_WARM, EMBEDDED_WAX_SEAL_GOLD, EMBEDDED_WAX_SEAL_OXBLOOD,
};
use crate::db::{is_node_closed, is_waiting_official, is_wbs_l1, list_events, list_matters, list_nodes, open_conn};
use crate::models::{Matter, NodeItem};
use anyhow::Result;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::{Datelike, Duration, NaiveDate};
use reqwest::Client;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration as StdDuration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Achievement {
    pub kind: String,
    pub count: i64,
    pub label: String,
    pub highlights: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyBrief {
    pub date: String,
    pub yesterday_completed_count: i64,
    #[serde(default)]
    pub focus_minutes: i64,
    #[serde(default)]
    pub journal_note: String,
    #[serde(default)]
    pub mood: String,
    pub achievements: Vec<Achievement>,
    pub hard_schedule: Vec<NodeItem>,
    pub near_7d: Vec<NodeItem>,
    pub waiting_alerts: Vec<NodeItem>,
    pub encouragement: String,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientBreakdown {
    pub client_group: String,
    pub open_count: i64,
    pub done_week_count: i64,
    pub events_week_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeeklySummary {
    pub week_start: String,
    pub week_end: String,
    pub completed_count: i64,
    pub overdue_count: i64,
    pub needs_review_count: i64,
    pub achievements: Vec<Achievement>,
    pub client_breakdown: Vec<ClientBreakdown>,
    pub next_14d_nodes: Vec<NodeItem>,
    pub encouragement: String,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub path: String,
    pub format: String,
    pub bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReportCustomBlock {
    pub id: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub placement: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MatterReportOverride {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub stage_summary: Option<String>,
    #[serde(default)]
    pub next_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NodeReportOverride {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub date_text: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub next_action: Option<String>,
    #[serde(default)]
    pub basis: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProfessionalReportRequest {
    /// "all" | "client" | "matter"
    pub scope: String,
    pub client_group: Option<String>,
    pub matter_code: Option<String>,
    /// "executive-ledger" | "pem-onepager"
    pub template: Option<String>,
    /// "client-safe" | "partner-full"
    pub audience: Option<String>,
    pub reference_date: Option<String>,
    pub custom_title: Option<String>,
    pub executive_note: Option<String>,
    /// Explicit checked matter codes from Confirmation Panel (filters strictly when non-empty)
    #[serde(default)]
    pub matter_codes: Option<Vec<String>>,
    /// Explicit checked node codes from Confirmation Panel (filters strictly when non-empty)
    #[serde(default)]
    pub node_codes: Option<Vec<String>>,
    #[serde(default)]
    pub statuses: Option<Vec<String>>,
    #[serde(default)]
    pub include_closed: Option<bool>,
    #[serde(default)]
    pub date_from: Option<String>,
    #[serde(default)]
    pub date_to: Option<String>,
    #[serde(default)]
    pub hidden_blocks: Option<Vec<String>>,
    #[serde(default)]
    pub block_order: Option<Vec<String>>,
    #[serde(default)]
    pub block_titles: Option<HashMap<String, String>>,
    #[serde(default)]
    pub custom_blocks: Option<Vec<ReportCustomBlock>>,
    #[serde(default)]
    pub matter_overrides: Option<HashMap<String, MatterReportOverride>>,
    #[serde(default)]
    pub node_overrides: Option<HashMap<String, NodeReportOverride>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBriefItem {
    pub code: String,
    pub matter_code: String,
    pub client_group: String,
    pub matter_title: String,
    pub title: String,
    pub status: String,
    pub node_kind: String,
    pub date_certainty: String,
    pub due_date: String,
    pub window_label: String,
    pub next_action: String,
    pub days_remaining: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBriefTodoItem {
    pub id: i64,
    pub title: String,
    pub matter_code: String,
    pub client_group: String,
    pub due_date: String,
    pub done: bool,
    pub completed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBriefSection {
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub items: Vec<PersonalBriefItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBriefStat {
    pub label: String,
    pub value: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBriefPayload {
    pub kind: String, // "morning" | "evening" | "todo" | "weekly"
    pub date: String,
    pub week_start: String,
    pub week_end: String,
    pub headline: String,
    pub subtitle: String,
    pub stats: Vec<PersonalBriefStat>,
    pub journal_note: String,
    pub mood: String,
    pub achievements: Vec<Achievement>,
    pub sections: Vec<PersonalBriefSection>,
    pub todos_open: Vec<PersonalBriefTodoItem>,
    pub todos_done_today: Vec<PersonalBriefTodoItem>,
    pub tomorrow_preview: Vec<PersonalBriefItem>,
    pub completed_today: Vec<PersonalBriefItem>,
    pub reflection_quote: String,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfessionalReportPreview {
    pub title: String,
    pub html: String,
    pub matter_count: usize,
    pub node_count: usize,
    pub filtered_internal_count: usize,
}

fn top_highlights(rows: Vec<String>) -> Vec<String> {
    let total = rows.len();
    let mut out: Vec<String> = rows.into_iter().take(3).collect();
    if total > out.len() {
        out.push(format!("等 {total} 项"));
    }
    out
}

fn embedded_report_fonts_css() -> String {
    let playfair = B64.encode(EMBEDDED_FONT_PLAYFAIR);
    let cinzel = B64.encode(EMBEDDED_FONT_CINZEL);
    let garamond = B64.encode(EMBEDDED_FONT_GARAMOND);
    let jakarta = B64.encode(EMBEDDED_FONT_JAKARTA);
    let jetbrains = B64.encode(EMBEDDED_FONT_JETBRAINS);
    format!(
        r#"
@font-face {{
  font-family: 'Playfair Display';
  font-style: normal;
  font-weight: 700;
  font-display: swap;
  src: url('data:font/woff2;base64,{playfair}') format('woff2');
}}
@font-face {{
  font-family: 'Cinzel';
  font-style: normal;
  font-weight: 700;
  font-display: swap;
  src: url('data:font/woff2;base64,{cinzel}') format('woff2');
}}
@font-face {{
  font-family: 'EB Garamond';
  font-style: normal;
  font-weight: 600;
  font-display: swap;
  src: url('data:font/woff2;base64,{garamond}') format('woff2');
}}
@font-face {{
  font-family: 'Plus Jakarta Sans';
  font-style: normal;
  font-weight: 700;
  font-display: swap;
  src: url('data:font/woff2;base64,{jakarta}') format('woff2');
}}
@font-face {{
  font-family: 'JetBrains Mono';
  font-style: normal;
  font-weight: 400;
  font-display: swap;
  src: url('data:font/woff2;base64,{jetbrains}') format('woff2');
}}
:root {{
  --font-report-editorial: 'Playfair Display', 'LXGW Neo ZhiSong Plus', 'LXGW Neo ZhiSong', 'Source Han Serif CN', 'Source Han Serif SC', 'Noto Serif CJK SC', 'Noto Serif SC', 'Songti SC', 'STSong', Georgia, serif;
  --font-report-engraved: 'Cinzel', 'Playfair Display', 'Source Han Serif CN', 'Source Han Serif SC', 'Noto Serif CJK SC', 'Noto Serif SC', 'Songti SC', serif;
  --font-report-memo: 'EB Garamond', 'Source Han Serif CN', 'Source Han Serif SC', 'Noto Serif CJK SC', 'Noto Serif SC', 'Songti SC', Georgia, serif;
  --font-report-swiss: 'Plus Jakarta Sans', 'LXGW Neo XiHei Plus', 'LXGW Neo XiHei', 'Source Han Sans CN', 'Source Han Sans SC', 'Noto Sans CJK SC', 'Noto Sans SC', 'PingFang SC', -apple-system, sans-serif;
  --font-report-mono: 'JetBrains Mono', 'Source Han Mono', 'SF Mono', Menlo, Consolas, ui-monospace, monospace;
}}
"#
    )
}

fn normalize_parallel_title(title: &str) -> String {
    title
        .trim()
        .replace('（', "(")
        .replace('）', ")")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_leading_track_label(text: &str) -> Option<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"(\d+号|[（(][一二三四五六七八九十]+[）)])").expect("valid track regex")
    });
    re.find(text).map(|m| m.as_str().to_string())
}

fn format_merged_matter_title_from_pairs(pairs: &[(&str, &str)]) -> String {
    if pairs.len() <= 1 {
        return pairs.first().map(|(_, t)| (*t).to_string()).unwrap_or_default();
    }
    let tracks: Vec<String> = pairs
        .iter()
        .filter_map(|(_, t)| extract_leading_track_label(t))
        .collect();
    if tracks.len() == pairs.len() {
        let unique: HashSet<&str> = tracks.iter().map(String::as_str).collect();
        if unique.len() == tracks.len() {
            let first_title = pairs[0].1.trim();
            let rest = first_title.replace(&tracks[0], "");
            let rest_core = rest.split(" vs ").next().unwrap_or("").trim();
            let joined = tracks.join(" / ");
            let core = if rest_core.is_empty() {
                joined
            } else {
                format!("{joined}{rest_core}")
            };
            return format!("{core}（{}案）", pairs.len());
        }
    }
    let codes: Vec<&str> = pairs.iter().map(|(c, _)| *c).collect();
    format!("{}（{}案）", codes.join(" / "), pairs.len())
}

pub fn merge_parallel_brief_items(items: Vec<PersonalBriefItem>) -> Vec<PersonalBriefItem> {
    struct Bucket {
        items: Vec<PersonalBriefItem>,
        codes: Vec<String>,
    }
    let mut buckets: Vec<Bucket> = Vec::new();
    let mut index_by_key: HashMap<String, usize> = HashMap::new();

    for item in items {
        let cg = item.client_group.trim();
        let norm_title = normalize_parallel_title(&item.title);
        let dt = if item.due_date.trim().is_empty() {
            item.window_label.trim()
        } else {
            item.due_date.trim()
        };
        let key = if !cg.is_empty() && !norm_title.is_empty() && !item.matter_code.trim().is_empty() {
            format!("{cg}||{norm_title}||{dt}||{}", item.status.trim())
        } else {
            format!("single:{}:{}", item.code, buckets.len())
        };

        if let Some(&idx) = index_by_key.get(&key) {
            if !buckets[idx].codes.contains(&item.matter_code) {
                buckets[idx].codes.push(item.matter_code.clone());
                buckets[idx].items.push(item);
                continue;
            }
        }
        index_by_key.insert(key, buckets.len());
        let codes = if item.matter_code.trim().is_empty() {
            vec![]
        } else {
            vec![item.matter_code.clone()]
        };
        buckets.push(Bucket {
            items: vec![item],
            codes,
        });
    }

    buckets
        .into_iter()
        .map(|b| {
            if b.items.len() <= 1 {
                return b.items.into_iter().next().unwrap();
            }
            let pairs: Vec<(&str, &str)> = b
                .items
                .iter()
                .map(|it| (it.matter_code.as_str(), it.matter_title.as_str()))
                .collect();
            let merged_title = format_merged_matter_title_from_pairs(&pairs);
            let best_next = b
                .items
                .iter()
                .map(|it| it.next_action.as_str())
                .max_by_key(|s| s.len())
                .unwrap_or("")
                .to_string();
            let mut primary = b.items.into_iter().next().unwrap();
            primary.matter_code = b.codes.join(" / ");
            primary.matter_title = merged_title;
            primary.next_action = best_next;
            primary
        })
        .collect()
}

fn pick_encouragement(day_seed: u32, quiet: bool) -> String {
    if quiet {
        let msgs = [
            "今日无已完成待办，建议优先复核近期法定期限与在途文书。",
            "案卷推进平稳，可借今日梳理技术比对与待归档材料。",
            "按期推进在办事项，优先核准临期法定期限与外部跟进。",
        ];
        return msgs[(day_seed as usize) % msgs.len()].to_string();
    }
    let msgs = [
        "已完成节点与在途排期均已同步更新，请注意核对近期法定截止日。",
        "昨日推进事项已记入台账，请继续留意未来 7 日关键程序窗口。",
        "各项期限与客户反馈事项已按优先级梳理完毕，便于今日统筹推进。",
    ];
    msgs[(day_seed as usize) % msgs.len()].to_string()
}

pub fn generate_daily_brief(conn: &Connection, target_date: NaiveDate) -> Result<DailyBrief> {
    let yesterday = target_date - Duration::days(1);
    let yesterday_prefix = yesterday.format("%Y-%m-%d").to_string();
    let today_str = target_date.format("%Y-%m-%d").to_string();
    let plus_7d = (target_date + Duration::days(7)).format("%Y-%m-%d").to_string();

    // 1. Yesterday completed nodes
    let mut stmt_done = conn.prepare(
        "SELECT m.matter_code || ' · ' || n.title
         FROM nodes n JOIN matters m ON m.id = n.matter_id
         WHERE n.status = '已完成' AND substr(n.updated_at, 1, 10) = ?1
         ORDER BY n.updated_at DESC",
    )?;
    let done_titles: Vec<String> = stmt_done
        .query_map(params![yesterday_prefix], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // 2. Yesterday process events
    let mut stmt_ev = conn.prepare(
        "SELECT m.matter_code || ' [' || e.category || '] ' || e.title
         FROM process_events e JOIN matters m ON m.id = e.matter_id
         WHERE e.event_date = ?1
         ORDER BY e.id DESC",
    )?;
    let ev_titles: Vec<String> = stmt_ev
        .query_map(params![yesterday_prefix], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // 3. Yesterday archived files
    let mut stmt_files = conn.prepare(
        "SELECT m.matter_code || ' · ' || f.original_name
         FROM matter_files f JOIN matters m ON m.id = f.matter_id
         WHERE substr(f.created_at, 1, 10) = ?1
         ORDER BY f.id DESC",
    )?;
    let file_titles: Vec<String> = stmt_files
        .query_map(params![yesterday_prefix], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // 4. Distinct matters progressed yesterday
    let mut stmt_matters = conn.prepare(
        "SELECT DISTINCT m.matter_code || ' ' || m.title
         FROM matters m
         WHERE m.archived = 0 AND (
             substr(m.updated_at, 1, 10) = ?1
             OR EXISTS (SELECT 1 FROM process_events e WHERE e.matter_id = m.id AND e.event_date = ?1)
         )
         ORDER BY m.matter_code ASC",
    )?;
    let matter_titles: Vec<String> = stmt_matters
        .query_map(params![yesterday_prefix], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut achievements = Vec::new();
    if !done_titles.is_empty() {
        achievements.push(Achievement {
            kind: "node_done".into(),
            count: done_titles.len() as i64,
            label: format!("昨日办结了 {} 个重要节点", done_titles.len()),
            highlights: top_highlights(done_titles.clone()),
        });
    }
    if !ev_titles.is_empty() {
        achievements.push(Achievement {
            kind: "event".into(),
            count: ev_titles.len() as i64,
            label: format!("昨日沉淀了 {} 条过程动态", ev_titles.len()),
            highlights: top_highlights(ev_titles),
        });
    }
    if !file_titles.is_empty() {
        achievements.push(Achievement {
            kind: "file".into(),
            count: file_titles.len() as i64,
            label: format!("昨日归档了 {} 份卷宗文件", file_titles.len()),
            highlights: top_highlights(file_titles),
        });
    }
    if !matter_titles.is_empty() {
        achievements.push(Achievement {
            kind: "matter".into(),
            count: matter_titles.len() as i64,
            label: format!("推进了 {} 件在办案件", matter_titles.len()),
            highlights: top_highlights(matter_titles),
        });
    }

    let open_nodes = crate::db::list_nodes(conn, target_date, None, None, None, true, false, None)?;
    let hard_schedule: Vec<NodeItem> = open_nodes
        .iter()
        .filter(|n| {
            n.due_date == today_str
                || (matches!(n.days_remaining, Some(d) if (0..=3).contains(&d))
                    && (n.node_kind == "开庭/口审" || n.node_kind == "法定期限"))
        })
        .cloned()
        .collect();

    let near_7d: Vec<NodeItem> = open_nodes
        .iter()
        .filter(|n| !n.due_date.is_empty() && n.due_date <= plus_7d)
        .cloned()
        .collect();

    let waiting_alerts: Vec<NodeItem> = open_nodes
        .iter()
        .filter(|n| n.needs_review || n.status == "待客户确认" || n.status == "待通知")
        .take(10)
        .cloned()
        .collect();

    let encouragement = pick_encouragement(target_date.ordinal(), achievements.is_empty());

    let mut md = format!("# 每日办案晨报 · {today_str}\n\n");
    md.push_str("## 昨日推进与成果\n");
    if achievements.is_empty() {
        md.push_str(&format!("> 昨日 ({yesterday_prefix}) 无结项勾选，蓄力沉淀中。\n\n"));
    } else {
        for a in &achievements {
            md.push_str(&format!("- **{}**：{}\n", a.label, a.highlights.join("；")));
        }
        md.push('\n');
    }

    md.push_str("## 今日硬性日程与三日核心绝限\n");
    if hard_schedule.is_empty() {
        md.push_str("- 今日暂无硬性开庭或三日内法定期限，可专注深度文书起草。\n\n");
    } else {
        for n in &hard_schedule {
            md.push_str(&format!(
                "- `{}` **{}** · {}（{} | {}）\n",
                n.node_code, n.due_date, n.title, n.matter_code, n.date_certainty
            ));
        }
        md.push('\n');
    }

    md.push_str(&format!("## 未来 7 日待办（至 {plus_7d}）\n"));
    if near_7d.is_empty() {
        md.push_str("- 未来 7 日暂无到期事项。\n\n");
    } else {
        for n in &near_7d {
            md.push_str(&format!(
                "- `{}` {} | {} · {} [{}]\n",
                n.node_code, n.due_date, n.matter_code, n.title, n.status
            ));
        }
        md.push('\n');
    }

    if !waiting_alerts.is_empty() {
        md.push_str("## 待人工核对 / 客户确认提醒\n");
        for n in &waiting_alerts {
            md.push_str(&format!(
                "- `{}` {} · {}（{} / {}）\n",
                n.node_code, n.matter_code, n.title, n.status, n.review_status
            ));
        }
        md.push('\n');
    }

    md.push_str(&format!("---\n*{}*\n", encouragement));

    Ok(DailyBrief {
        date: today_str,
        yesterday_completed_count: done_titles.len() as i64,
        focus_minutes: 0,
        journal_note: String::new(),
        mood: String::new(),
        achievements,
        hard_schedule,
        near_7d,
        waiting_alerts,
        encouragement,
        markdown: md,
    })
}

pub fn generate_weekly_summary(conn: &Connection, anchor_date: NaiveDate) -> Result<WeeklySummary> {
    let days_from_mon = anchor_date.weekday().num_days_from_monday() as i64;
    let week_start_d = anchor_date - Duration::days(days_from_mon);
    let week_end_d = week_start_d + Duration::days(6);
    let week_start = week_start_d.format("%Y-%m-%d").to_string();
    let week_end = week_end_d.format("%Y-%m-%d").to_string();
    let next_14d_end = (week_end_d + Duration::days(14)).format("%Y-%m-%d").to_string();

    let mut stmt_done = conn.prepare(
        "SELECT m.matter_code || ' · ' || n.title, m.client_group
         FROM nodes n JOIN matters m ON m.id = n.matter_id
         WHERE n.status = '已完成'
           AND substr(n.updated_at, 1, 10) >= ?1
           AND substr(n.updated_at, 1, 10) <= ?2
         ORDER BY n.updated_at DESC",
    )?;
    let done_rows: Vec<(String, String)> = stmt_done
        .query_map(params![week_start, week_end], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut stmt_ev = conn.prepare(
        "SELECT m.matter_code || ' [' || e.category || '] ' || e.title, m.client_group
         FROM process_events e JOIN matters m ON m.id = e.matter_id
         WHERE e.event_date >= ?1 AND e.event_date <= ?2
         ORDER BY e.event_date DESC, e.id DESC",
    )?;
    let ev_rows: Vec<(String, String)> = stmt_ev
        .query_map(params![week_start, week_end], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut stmt_files = conn.prepare(
        "SELECT m.matter_code || ' · ' || f.original_name
         FROM matter_files f JOIN matters m ON m.id = f.matter_id
         WHERE substr(f.created_at, 1, 10) >= ?1
           AND substr(f.created_at, 1, 10) <= ?2
         ORDER BY f.id DESC",
    )?;
    let file_titles: Vec<String> = stmt_files
        .query_map(params![week_start, week_end], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let done_titles: Vec<String> = done_rows.iter().map(|x| x.0.clone()).collect();
    let ev_titles: Vec<String> = ev_rows.iter().map(|x| x.0.clone()).collect();

    let mut achievements = Vec::new();
    if !done_titles.is_empty() {
        achievements.push(Achievement {
            kind: "node_done".into(),
            count: done_titles.len() as i64,
            label: format!("本周共办结 {} 个节点", done_titles.len()),
            highlights: top_highlights(done_titles.clone()),
        });
    }
    if !ev_titles.is_empty() {
        achievements.push(Achievement {
            kind: "event".into(),
            count: ev_titles.len() as i64,
            label: format!("本周记录 {} 条过程沟通/文书动态", ev_titles.len()),
            highlights: top_highlights(ev_titles),
        });
    }
    if !file_titles.is_empty() {
        achievements.push(Achievement {
            kind: "file".into(),
            count: file_titles.len() as i64,
            label: format!("本周新增归档 {} 份卷宗材料", file_titles.len()),
            highlights: top_highlights(file_titles),
        });
    }

    let open_nodes = crate::db::list_nodes(conn, anchor_date, None, None, None, true, false, None)?;
    let overdue_count = open_nodes.iter().filter(|n| n.is_overdue).count() as i64;
    let needs_review_count = open_nodes.iter().filter(|n| n.needs_review).count() as i64;

    let next_14d_nodes: Vec<NodeItem> = open_nodes
        .iter()
        .filter(|n| !n.due_date.is_empty() && n.due_date <= next_14d_end)
        .cloned()
        .collect();

    let mut groups: HashSet<String> = open_nodes.iter().map(|n| n.client_group.clone()).collect();
    for (_, cg) in &done_rows {
        groups.insert(cg.clone());
    }
    for (_, cg) in &ev_rows {
        groups.insert(cg.clone());
    }

    let mut client_breakdown: Vec<ClientBreakdown> = groups
        .into_iter()
        .map(|cg| ClientBreakdown {
            open_count: open_nodes.iter().filter(|n| n.client_group == cg).count() as i64,
            done_week_count: done_rows.iter().filter(|x| x.1 == cg).count() as i64,
            events_week_count: ev_rows.iter().filter(|x| x.1 == cg).count() as i64,
            client_group: cg,
        })
        .collect();
    client_breakdown.sort_by(|a, b| b.open_count.cmp(&a.open_count));

    let encouragement = pick_encouragement(anchor_date.iso_week().week(), achievements.is_empty());

    let mut md = format!("# 周度办案复盘与下周展望 · {week_start} ~ {week_end}\n\n");
    md.push_str(&format!(
        "- 本周办结节点：**{}** 项｜当前逾期：**{}** 项｜待核对：**{}** 项\n\n",
        done_titles.len(),
        overdue_count,
        needs_review_count
    ));
    md.push_str("## 本周跨模块成果\n");
    if achievements.is_empty() {
        md.push_str("> 本周以深度研判、阅卷和客户沟通蓄力为主。\n\n");
    } else {
        for a in &achievements {
            md.push_str(&format!("- **{}**：{}\n", a.label, a.highlights.join("；")));
        }
        md.push('\n');
    }

    md.push_str("## 客户群分布\n");
    for cb in &client_breakdown {
        md.push_str(&format!(
            "- **{}**：待办 {}｜本周办结 {}｜动态 {} 条\n",
            cb.client_group, cb.open_count, cb.done_week_count, cb.events_week_count
        ));
    }
    md.push('\n');

    md.push_str(&format!("## 未来两周关键截点（至 {next_14d_end}）\n"));
    if next_14d_nodes.is_empty() {
        md.push_str("- 未来两周暂无即将到期的节点。\n\n");
    } else {
        for n in &next_14d_nodes {
            md.push_str(&format!(
                "- `{}` {} | {} · {}（{}）\n",
                n.node_code, n.due_date, n.matter_code, n.title, n.date_certainty
            ));
        }
        md.push('\n');
    }

    md.push_str(&format!("---\n*{}*\n", encouragement));

    Ok(WeeklySummary {
        week_start,
        week_end,
        completed_count: done_titles.len() as i64,
        overdue_count,
        needs_review_count,
        achievements,
        client_breakdown,
        next_14d_nodes,
        encouragement,
        markdown: md,
    })
}

fn weekday_cn(ymd: &str) -> &'static str {
    let trimmed = ymd.trim();
    if trimmed.len() < 10 {
        return "";
    }
    let Ok(d) = NaiveDate::parse_from_str(&trimmed[..10], "%Y-%m-%d") else {
        return "";
    };
    match d.weekday() {
        chrono::Weekday::Mon => "周一",
        chrono::Weekday::Tue => "周二",
        chrono::Weekday::Wed => "周三",
        chrono::Weekday::Thu => "周四",
        chrono::Weekday::Fri => "周五",
        chrono::Weekday::Sat => "周六",
        chrono::Weekday::Sun => "周日",
    }
}

fn compact_window_badge(window_label: &str) -> String {
    let w = window_label.trim();
    if w.is_empty() {
        return "待官方通知".into();
    }
    if w.contains("2027") && (w.contains("第一季度") || w.contains("Q1")) {
        return "预计 2027 Q1（待通知）".into();
    }
    let before_paren = w.split('（').next().unwrap_or(w).trim();
    let chars: Vec<char> = before_paren.chars().collect();
    if chars.len() > 22 {
        chars[..22].iter().collect::<String>() + "…"
    } else {
        before_paren.to_string()
    }
}

fn format_node_date_display(n: &NodeItem) -> String {
    if is_waiting_official(&n.status, &n.date_certainty) {
        return compact_window_badge(&n.window_label);
    }
    if n.due_date.trim().is_empty() {
        return compact_window_badge(&n.window_label);
    }
    let wd = weekday_cn(&n.due_date);
    let short = if n.due_date.len() >= 10 {
        &n.due_date[..10]
    } else {
        &n.due_date
    };
    let mut out = if wd.is_empty() {
        short.to_string()
    } else {
        format!("{short} {wd}")
    };
    if !n.due_time.trim().is_empty() {
        out.push(' ');
        out.push_str(n.due_time.trim());
    }
    out
}

fn clean_for_client(s: &str) -> String {
    s.replace("[待核对]", "")
        .replace("[待核验]", "")
        .replace("（内部承诺节点）", "")
        .replace("(内部承诺节点)", "")
        .trim()
        .to_string()
}

fn is_client_visible_node(n: &NodeItem, client_safe: bool) -> bool {
    if !client_safe {
        return true;
    }
    if n.node_kind == "内部任务" && !n.client_visible {
        return false;
    }
    true
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_briefing_html(
    kind: &str,
    style_id: &str,
    daily: Option<&DailyBrief>,
    weekly: Option<&WeeklySummary>,
    polished_narrative: Option<&str>,
) -> String {
    let paper_b64 = B64.encode(EMBEDDED_PAPER_FIBER_WARM);
    let oxblood_b64 = B64.encode(EMBEDDED_WAX_SEAL_OXBLOOD);
    let gold_b64 = B64.encode(EMBEDDED_WAX_SEAL_GOLD);

    let fonts_css = embedded_report_fonts_css();
    let normalized_style = match style_id {
        "scroll" => "xuan-scroll",
        "gazette" | "ft-gazette" => "ft-gazette",
        "partner-brief" | "executive" | "wax-sealed-parchment" => "partner-memo",
        "redline-brief" => "redline-brief",
        "swiss-grid" => "swiss-grid",
        "botanical" | "herbarium" => "botanical-note",
        "dossier" | "blueprint" => "dossier-archive",
        "receipt" | "keepsake-receipt" => "keepsake-receipt",
        "magic-prophet" => "prophet-broadsheet",
        "ledger" | "lunar-log" | "glassmorphism" | "night-observatory" => "night-observatory",
        "terminal" => "terminal-mono",
        other => other,
    };

    let is_dark = matches!(normalized_style, "night-observatory" | "terminal-mono");
    let use_gold_seal = normalized_style == "partner-memo";
    let use_seal = matches!(normalized_style, "xuan-scroll" | "partner-memo" | "prophet-broadsheet");

    let (page_bg, card_bg, text_ink, accent, border_col) = match normalized_style {
        "ft-gazette" => ("#f8e6d6", "#fff1e5", "#262a33", "#990f3d", "#d9c1ad"),
        "xuan-scroll" => ("#f3ead7", "#fcf7ea", "#2f261c", "#924536", "#d6c5a3"),
        "redline-brief" => ("#f5f4f0", "#fcfbf9", "#1c1c1a", "#c8161d", "#e3c5c2"),
        "swiss-grid" => ("#ededeb", "#f7f7f5", "#111111", "#e03c31", "#111111"),
        "dossier-archive" => ("#dfd3bc", "#e9dec8", "#24211d", "#8f2d22", "#bcae93"),
        "prophet-broadsheet" => ("#e1d2b3", "#eadec4", "#1e1915", "#6e4e1e", "#bca982"),
        "keepsake-receipt" => ("#eceae4", "#fcfbf8", "#1d1d1b", "#222220", "#c8c4b8"),
        "partner-memo" => ("#f4f1ea", "#faf8f3", "#14243e", "#9b6d20", "#d4c8aa"),
        "botanical-note" => ("#ebefe8", "#f7f9f4", "#273529", "#476649", "#c7d1c4"),
        "night-observatory" => ("#10151d", "#151c26", "#eae4d7", "#c89d54", "#2e394a"),
        "terminal-mono" => ("#0a0e14", "#0d1117", "#d1fae5", "#34d399", "#1f2e3a"),
        _ => ("#f3ead7", "#fcf7ea", "#2f261c", "#924536", "#d6c5a3"),
    };

    let bg_texture = if is_dark || normalized_style == "keepsake-receipt" {
        String::new()
    } else {
        format!(
            "background-image: url('data:image/png;base64,{paper_b64}'); background-size: 420px 420px; background-repeat: repeat;"
        )
    };

    let seal_html = if use_seal {
        let seal_data = if use_gold_seal { &gold_b64 } else { &oxblood_b64 };
        format!(
            r#"<img src="data:image/png;base64,{seal_data}" alt="Casy Wax Seal" style="width:92px;height:92px;object-fit:contain;filter:drop-shadow(0 6px 14px rgba(0,0,0,0.22));" />"#
        )
    } else if normalized_style == "botanical-note" {
        r#"<svg width="70" height="70" viewBox="0 0 64 64" fill="none" stroke="currentColor" stroke-width="1.4" style="opacity:0.7;"><path d="M12 52C22 44 36 28 50 12"/><path d="M24 38C18 32 18 22 28 18C32 28 30 35 24 38Z"/><path d="M35 27C41 25 49 28 50 36C41 38 35 34 35 27Z"/></svg>"#.into()
    } else if normalized_style == "night-observatory" {
        r#"<svg width="78" height="78" viewBox="0 0 64 64" fill="none" stroke="currentColor" stroke-width="1.3" style="opacity:0.85;"><path d="M40 14A18 18 0 1 0 52 44A14 14 0 1 1 40 14Z"/><circle cx="22" cy="18" r="1.5" fill="currentColor"/><circle cx="48" cy="20" r="1.2" fill="currentColor"/></svg>"#.into()
    } else {
        String::new()
    };

    let (doc_title, doc_sub, achievements, encouragement, journal_extra, body_html) = if kind == "weekly" {
        let w = weekly.expect("weekly data required");
        let mut ach_html = String::new();
        for a in &w.achievements {
            ach_html.push_str(&format!(
                "<div class='ach-card'><div class='ach-num'>{}</div><div class='ach-label'>{}</div><div class='ach-sub'>{}</div></div>",
                a.count,
                escape_html(&a.label),
                escape_html(&a.highlights.join(" · "))
            ));
        }
        if ach_html.is_empty() {
            ach_html = "<div class='quiet-note'>本周以深度研判与案卷沉淀为主，保持从容节奏。</div>".into();
        }
        let mut nodes_rows = String::new();
        for n in &w.next_14d_nodes {
            let dt = format_node_date_display(n);
            nodes_rows.push_str(&format!(
                "<tr><td class='mono'>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape_html(&dt),
                escape_html(&n.matter_code),
                escape_html(&n.title),
                escape_html(&n.date_certainty),
                escape_html(&n.status)
            ));
        }
        if nodes_rows.is_empty() {
            nodes_rows = "<tr><td colspan='5'>未来两周暂无到期节点</td></tr>".into();
        }
        let body = format!(
            "<h2>本周跨模块实绩</h2><div class='ach-grid'>{ach_html}</div>
             <h2>未来两周核心排期</h2>
             <table><thead><tr><th>日期</th><th>案号</th><th>事项</th><th>确定性</th><th>状态</th></tr></thead><tbody>{nodes_rows}</tbody></table>"
        );
        (
            format!("每周办案复盘 · {} ~ {}", w.week_start, w.week_end),
            format!("EDITION: {} · Casy 法律工作台", normalized_style.to_uppercase()),
            w.achievements.len(),
            w.encouragement.clone(),
            String::new(),
            body,
        )
    } else {
        let d = daily.expect("daily data required");
        let mut ach_html = String::new();
        if d.focus_minutes > 0 {
            ach_html.push_str(&format!(
                "<div class='ach-card'><div class='ach-num'>{}m</div><div class='ach-label'>深度沉浸专注</div><div class='ach-sub'>专注时间已记入 28 日足迹与办案动态</div></div>",
                d.focus_minutes
            ));
        }
        for a in &d.achievements {
            ach_html.push_str(&format!(
                "<div class='ach-card'><div class='ach-num'>{}</div><div class='ach-label'>{}</div><div class='ach-sub'>{}</div></div>",
                a.count,
                escape_html(&a.label),
                escape_html(&a.highlights.join(" · "))
            ));
        }
        if ach_html.is_empty() {
            ach_html = "<div class='quiet-note'>昨日集中于案卷审查与书面梳理，今日按期推进重点节点。</div>".into();
        }
        let mut sched_rows = String::new();
        for n in &d.near_7d {
            let dt = format_node_date_display(n);
            sched_rows.push_str(&format!(
                "<tr><td class='mono'>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape_html(&dt),
                escape_html(&n.matter_code),
                escape_html(&n.title),
                escape_html(&n.date_certainty),
                escape_html(&n.status)
            ));
        }
        if sched_rows.is_empty() {
            sched_rows = "<tr><td colspan='5'>未来 7 日暂无紧迫节点</td></tr>".into();
        }
        let j_html = if !d.journal_note.trim().is_empty() {
            format!(
                "<div class='narrative-box'><div class='narrative-kicker'>今日心境 ({})</div><p>{}</p></div>",
                escape_html(if d.mood.is_empty() { "从容" } else { &d.mood }),
                escape_html(&d.journal_note)
            )
        } else {
            String::new()
        };
        let body = format!(
            "<h2>跨模块实绩与专注时长</h2><div class='ach-grid'>{ach_html}</div>
             <h2>未来 7 日焦点日程</h2>
             <table><thead><tr><th>截止日</th><th>案号</th><th>事项</th><th>确定性</th><th>状态</th></tr></thead><tbody>{sched_rows}</tbody></table>"
        );
        (
            format!("每日办案晨报 · {}", d.date),
            format!("EDITION: {} · Casy 法律工作台", normalized_style.to_uppercase()),
            d.achievements.len(),
            d.encouragement.clone(),
            j_html,
            body,
        )
    };

    let polish_block = match polished_narrative {
        Some(text) if !text.trim().is_empty() => format!(
            "<div class='narrative-box'><div class='narrative-kicker'>工作札记与研判附注</div><p>{}</p></div>",
            escape_html(text.trim()).replace('\n', "<br/>")
        ),
        _ => String::new(),
    };

    let max_width = if normalized_style == "keepsake-receipt" { "440px" } else { "820px" };
    let border_style = if normalized_style == "keepsake-receipt" {
        format!("2px dashed {border_col}")
    } else if normalized_style == "ft-gazette" {
        format!("1px solid {border_col}; border-top: 4px solid {accent}")
    } else {
        format!("1px solid {border_col}")
    };

    let _ = achievements;

    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>{title}</title>
<style>
  {fonts_css}
  @page {{ size: A4; margin: 16mm; }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0; padding: 36px 20px;
    background: {page_bg}; {bg_texture}
    color: {text_ink};
    font-family: var(--font-report-swiss);
    line-height: 1.7;
    -webkit-print-color-adjust: exact;
    print-color-adjust: exact;
  }}
  .sheet {{
    max-width: {max_width}; margin: 0 auto;
    background: {card_bg};
    border: {border_style};
    border-radius: 14px;
    padding: 36px 40px;
    box-shadow: 0 18px 42px rgba(20, 14, 8, 0.14);
    position: relative;
  }}
  .header {{
    display: flex; justify-content: space-between; align-items: flex-start;
    border-bottom: 2px solid {accent}; padding-bottom: 18px; margin-bottom: 24px;
  }}
  .kicker {{ font-size: 11px; letter-spacing: 0.14em; text-transform: uppercase; opacity: 0.72; }}
  h1 {{ margin: 6px 0 4px; font-family: var(--font-report-editorial); font-size: 27px; font-weight: 700; color: {accent}; }}
  h2 {{ font-size: 14.5px; letter-spacing: 0.04em; color: {accent}; margin: 24px 0 12px; border-left: 3px solid {accent}; padding-left: 10px; }}
  .ach-grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(165px, 1fr)); gap: 12px; }}
  .ach-card {{ border: 1px solid {border_col}; border-radius: 10px; padding: 14px; }}
  .ach-num {{ font-size: 26px; font-weight: 700; color: {accent}; line-height: 1.1; }}
  .ach-label {{ font-size: 13px; font-weight: 600; margin-top: 6px; }}
  .ach-sub {{ font-size: 12px; opacity: 0.75; margin-top: 4px; }}
  .quiet-note {{ border: 1px dashed {border_col}; border-radius: 10px; padding: 14px 16px; opacity: 0.85; font-style: italic; }}
  table {{ width: 100%; border-collapse: collapse; font-size: 13px; }}
  th, td {{ text-align: left; padding: 9px 10px; border-bottom: 1px solid {border_col}; }}
  th {{ font-size: 11px; text-transform: uppercase; opacity: 0.75; }}
  .mono {{ font-family: var(--font-report-mono); white-space: nowrap; }}
  .narrative-box {{ margin-top: 20px; padding: 14px 16px; border-radius: 10px; border: 1px solid {accent}; opacity: 0.95; }}
  .narrative-kicker {{ font-size: 11px; font-weight: 700; letter-spacing: 0.08em; color: {accent}; margin-bottom: 6px; }}
  .footer-quote {{
    margin-top: 26px; padding-top: 16px; border-top: 1px solid {border_col};
    display: flex; justify-content: space-between; align-items: center; gap: 16px;
    font-family: 'Songti SC', 'Noto Serif SC', serif; font-size: 14px; opacity: 0.9;
  }}
</style>
</head>
<body>
  <div class="sheet">
    <div class="header">
      <div>
        <div class="kicker">{sub}</div>
        <h1>{title}</h1>
      </div>
      {seal_html}
    </div>
    {body_html}
    {journal_extra}
    {polish_block}
    <div class="footer-quote">
      <div>“{encouragement}”</div>
      <div class="mono" style="font-size:11px;opacity:0.65;">Casy v0.3 · SQLite 确定性核算</div>
    </div>
  </div>
</body>
</html>"#,
        title = escape_html(&doc_title),
        sub = escape_html(&doc_sub),
        page_bg = page_bg,
        bg_texture = bg_texture,
        text_ink = text_ink,
        card_bg = card_bg,
        border_col = border_col,
        border_style = border_style,
        max_width = max_width,
        accent = accent,
        seal_html = seal_html,
        body_html = body_html,
        journal_extra = journal_extra,
        polish_block = polish_block,
        encouragement = escape_html(&encouragement)
    )
}

pub fn save_report_png_to_disk(
    config: &AppConfig,
    filename: &str,
    base64_png: &str,
) -> Result<ExportResult> {
    fs::create_dir_all(&config.reports_dir)?;
    let cleaned = base64_png
        .strip_prefix("data:image/png;base64,")
        .unwrap_or(base64_png)
        .trim();
    let bytes = B64.decode(cleaned)?;
    let safe_name: String = filename
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    let final_name = if safe_name.ends_with(".png") {
        safe_name
    } else {
        format!("{safe_name}.png")
    };
    let out_path = config.reports_dir.join(final_name);
    fs::write(&out_path, &bytes)?;
    Ok(ExportResult {
        path: out_path.to_string_lossy().to_string(),
        format: "png".into(),
        bytes: bytes.len(),
    })
}

pub async fn polish_report_narrative(
    config: &AppConfig,
    markdown: &str,
    kind: &str,
    model: Option<&str>,
) -> Result<String> {
    if !config.is_ai_ready() {
        anyhow::bail!("尚未配置 AI 模型与 API Key（请打开 偏好设置 ⌘, → AI 模型与接口）");
    }
    let chosen_model = model
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| config.resolved_fast_model());
    let client = Client::builder()
        .no_proxy()
        .timeout(StdDuration::from_secs(30))
        .build()?;
    let prompt = format!(
        "你是一位沉稳温暖的律所资深搭档。请基于下面这份确定性生成的{}，用 3~4 句温柔、务实、有分寸的中文写一段「今日手记」：肯定真实推进、提醒最值得留神的一两件硬期限，严禁编造任何未出现在原文中的数字或案号。\n\n{}",
        if kind == "weekly" { "每周复盘" } else { "每日晨报" },
        markdown
    );
    let mut body = json!({
        "model": chosen_model,
        "messages": [
            {"role": "system", "content": "输出纯文本 3-4 句话，不使用 Markdown 标题，语气温润坚定。"},
            {"role": "user", "content": prompt}
        ],
        "temperature": 0.5,
        "max_tokens": 350
    });
    if chosen_model == "mimo-v2.6-flash" {
        body["thinking"] = json!({ "type": "disabled" });
    }
    let resp = config
        .post_chat_completions(&client)
        .json(&body)
        .send()
        .await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("AI 接口返回 {status}: {text}");
    }
    let val = crate::config::parse_json_response(resp).await?;
    let content = val["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(content)
}

fn chromium_binary_candidates() -> &'static [&'static str] {
    &[
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/opt/homebrew/bin/chromium",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/google-chrome",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    ]
}

fn file_uri_for_path(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    url::Url::from_file_path(&abs)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| format!("file://{}", abs.display()))
}

pub fn render_html_file_to_pdf(html_path: &Path, pdf_path: &Path, page_layout: &str) -> Result<()> {
    if let Some(parent) = pdf_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let py = resolve_python_bin();
    let script = r#"
import sys
from pathlib import Path
from playwright.sync_api import sync_playwright

html_path, pdf_path, layout = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
pdf_path.parent.mkdir(parents=True, exist_ok=True)
with sync_playwright() as p:
    browser = p.chromium.launch()
    try:
        vp = {"width": 1360, "height": 765} if layout == "1360x765" else {"width": 1180, "height": 860}
        page = browser.new_page(viewport=vp)
        page.goto(html_path.resolve().as_uri(), wait_until="domcontentloaded")
        try:
            page.evaluate("() => document.fonts ? Promise.race([document.fonts.ready, new Promise(r => setTimeout(r, 1500))]) : Promise.resolve()")
        except Exception:
            pass
        if layout == "1360x765":
            pdf_bytes = page.pdf(width="1360px", height="765px", print_background=True, margin={"top": "0px", "right": "0px", "bottom": "0px", "left": "0px"})
        elif layout == "A4-landscape":
            pdf_bytes = page.pdf(format="A4", landscape=True, print_background=True, margin={"top": "10mm", "right": "10mm", "bottom": "10mm", "left": "10mm"})
        elif layout == "receipt":
            pdf_bytes = page.pdf(width="148mm", height="260mm", print_background=True, margin={"top": "6mm", "right": "6mm", "bottom": "6mm", "left": "6mm"})
        else:
            pdf_bytes = page.pdf(format="A4", landscape=False, print_background=True, margin={"top": "11mm", "right": "11mm", "bottom": "11mm", "left": "11mm"})
    finally:
        browser.close()
pdf_path.write_bytes(pdf_bytes)
"#;
    let out = Command::new(&py)
        .arg("-c")
        .arg(script)
        .arg(html_path)
        .arg(pdf_path)
        .arg(page_layout)
        .output();

    let pw_ok = matches!(&out, Ok(o) if o.status.success())
        && fs::read(pdf_path)
            .map(|b| b.len() >= 8 && b.starts_with(b"%PDF-"))
            .unwrap_or(false);

    if pw_ok {
        return Ok(());
    }

    // Fallback: native Chromium-family headless browser (zero Python dependency)
    let file_uri = file_uri_for_path(html_path);
    for bin in chromium_binary_candidates() {
        if !Path::new(bin).exists() {
            continue;
        }
        let pdf_arg = format!("--print-to-pdf={}", pdf_path.display());
        let res = Command::new(bin)
            .args([
                "--headless",
                "--disable-gpu",
                "--no-sandbox",
                "--disable-dev-shm-usage",
                "--no-pdf-header-footer",
                &pdf_arg,
                &file_uri,
            ])
            .output();
        if let Ok(o) = res {
            if o.status.success() {
                if let Ok(head) = fs::read(pdf_path) {
                    if head.len() >= 8 && head.starts_with(b"%PDF-") {
                        return Ok(());
                    }
                }
            }
        }
    }

    match out {
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            let stdout = String::from_utf8_lossy(&o.stdout);
            anyhow::bail!("PDF 渲染失败: {}\n{}", stderr.trim(), stdout.trim());
        }
        Err(e) => anyhow::bail!("PDF 渲染失败（未找到 Playwright 或本地 Chromium 内核）: {e}"),
    }
}

pub fn render_html_file_to_png(html_path: &Path, png_path: &Path, viewport_width: u32) -> Result<()> {
    if let Some(parent) = png_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let width = viewport_width.clamp(480, 2400);
    let py = resolve_python_bin();
    let script = r#"
import sys
from pathlib import Path
from playwright.sync_api import sync_playwright

html_path, png_path, width = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
png_path.parent.mkdir(parents=True, exist_ok=True)
with sync_playwright() as p:
    browser = p.chromium.launch()
    try:
        page = browser.new_page(viewport={"width": width, "height": 900}, device_scale_factor=2)
        page.goto(html_path.resolve().as_uri(), wait_until="domcontentloaded")
        try:
            page.evaluate("() => document.fonts ? Promise.race([document.fonts.ready, new Promise(r => setTimeout(r, 1500))]) : Promise.resolve()")
        except Exception:
            pass
        page.wait_for_timeout(120)
        page.screenshot(path=str(png_path), full_page=True, type="png")
    finally:
        browser.close()
"#;
    let out = Command::new(&py)
        .arg("-c")
        .arg(script)
        .arg(html_path)
        .arg(png_path)
        .arg(width.to_string())
        .output();

    const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    let pw_ok = matches!(&out, Ok(o) if o.status.success())
        && fs::read(png_path)
            .map(|b| b.len() >= 16 && b.starts_with(PNG_MAGIC))
            .unwrap_or(false);

    if pw_ok {
        return Ok(());
    }

    // Fallback: native Chromium-family headless screenshot
    let file_uri = file_uri_for_path(html_path);
    for bin in chromium_binary_candidates() {
        if !Path::new(bin).exists() {
            continue;
        }
        let win_arg = format!("--window-size={},2400", width);
        let shot_arg = format!("--screenshot={}", png_path.display());
        let res = Command::new(bin)
            .args([
                "--headless",
                "--disable-gpu",
                "--no-sandbox",
                "--disable-dev-shm-usage",
                "--hide-scrollbars",
                "--force-device-scale-factor=2",
                &win_arg,
                &shot_arg,
                &file_uri,
            ])
            .output();
        if let Ok(o) = res {
            if o.status.success() {
                if let Ok(head) = fs::read(png_path) {
                    if head.len() >= 16 && head.starts_with(PNG_MAGIC) {
                        return Ok(());
                    }
                }
            }
        }
    }

    match out {
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            let stdout = String::from_utf8_lossy(&o.stdout);
            anyhow::bail!("PNG 渲染失败: {}\n{}", stderr.trim(), stdout.trim());
        }
        Err(e) => anyhow::bail!("PNG 渲染失败（未找到 Playwright 或本地 Chromium 内核）: {e}"),
    }
}

fn node_nature_badge(n: &NodeItem) -> (&'static str, &'static str) {
    if is_waiting_official(&n.status, &n.date_certainty) {
        return ("待官方排期", "badge-slate");
    }
    match n.node_kind.as_str() {
        "开庭/口审" => ("庭审/听证", "badge-red"),
        "法定期限" => ("法定绝限", "badge-red"),
        "待客户决策" | "待澄清事项" => ("待客户拍板", "badge-violet"),
        "工作包/阶段(WP)" => ("项目阶段包", "badge-navy"),
        _ if n.status == "待客户确认" => ("待客户拍板", "badge-violet"),
        _ => ("我方推进", "badge-teal"),
    }
}

fn try_render_pepin_pem_html(
    config: &AppConfig,
    matter_code: &str,
    client_group: &str,
    ref_date: &str,
    client_safe: bool,
) -> Option<String> {
    if config.sandbox_mode {
        return None;
    }
    let exporter = config.pepin_root.join("backend/pepin/exporters/pem_report.py");
    if !exporter.exists() {
        return None;
    }
    let py = resolve_python_bin();
    let script = r#"
import sys
from backend.pepin.db import PepinDB
from backend.pepin.exporters.pem_report import render_pem_html

db = PepinDB(sys.argv[1])
html = render_pem_html(db, matter_code=sys.argv[2], client_group=sys.argv[3], reference_date=sys.argv[4])
print(html)
"#;
    let out = Command::new(&py)
        .arg("-c")
        .arg(script)
        .arg(&config.db_path)
        .arg(matter_code)
        .arg(client_group)
        .arg(ref_date)
        .current_dir(&config.pepin_root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut html = String::from_utf8_lossy(&out.stdout).to_string();
    if html.trim().is_empty() || !html.contains("<html") {
        return None;
    }
    if client_safe {
        html = html
            .replace("[待核对]", "")
            .replace("[待核验]", "")
            .replace("🔍 待人工核对", "待确认")
            .replace("⚠️ 期限待核", "待确认");
    }
    Some(html)
}

pub fn build_professional_report_html(
    config: &AppConfig,
    req: &ProfessionalReportRequest,
) -> Result<ProfessionalReportPreview> {
    let conn = open_conn(&config.db_path)?;
    let target_date = req
        .reference_date
        .as_deref()
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .unwrap_or_else(crate::db::today_date);
    let ref_str = target_date.format("%Y-%m-%d").to_string();
    let audience = req.audience.as_deref().unwrap_or("client-safe");
    let client_safe = audience != "partner-full";
    let template = req.template.as_deref().unwrap_or("executive-ledger");

    let all_matters = list_matters(&conn, target_date, None, None, false)?;
    let explicit_matter_filter: Option<HashSet<String>> = req
        .matter_codes
        .as_ref()
        .map(|v| v.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<HashSet<_>>())
        .filter(|s| !s.is_empty());
    let explicit_node_filter: Option<HashSet<String>> = req
        .node_codes
        .as_ref()
        .map(|v| v.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<HashSet<_>>())
        .filter(|s| !s.is_empty());
    let status_filter_set: Option<HashSet<String>> = req
        .statuses
        .as_ref()
        .map(|v| v.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<HashSet<_>>())
        .filter(|s| !s.is_empty());
    let include_closed = req.include_closed.unwrap_or(false) || explicit_node_filter.is_some();
    let date_from_clean = req.date_from.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let date_to_clean = req.date_to.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let mut selected_matters: Vec<Matter> = match req.scope.as_str() {
        "client" => {
            let cg = req.client_group.as_deref().unwrap_or("").trim();
            if cg.is_empty() {
                all_matters
            } else {
                all_matters
                    .into_iter()
                    .filter(|m| m.client_group == cg)
                    .collect()
            }
        }
        "matter" => {
            let mc = req.matter_code.as_deref().unwrap_or("").trim();
            all_matters
                .into_iter()
                .filter(|m| m.matter_code == mc)
                .collect()
        }
        _ => all_matters,
    };
    if let Some(ref mset) = explicit_matter_filter {
        selected_matters.retain(|m| mset.contains(&m.matter_code));
    }

    if selected_matters.is_empty() {
        anyhow::bail!("所选范围下没有匹配的在办案件");
    }

    let matter_codes_set: HashSet<String> = selected_matters
        .iter()
        .map(|m| m.matter_code.clone())
        .collect();

    let all_nodes = list_nodes(&conn, target_date, None, None, None, false, false, None)?;
    let mut filtered_internal_count = 0usize;
    let mut scoped_open_nodes = Vec::new();
    let mut scoped_all_nodes = Vec::new();

    for n in all_nodes {
        if !matter_codes_set.contains(&n.matter_code) {
            continue;
        }
        if let Some(ref nset) = explicit_node_filter {
            if !nset.contains(&n.node_code) {
                continue;
            }
        }
        if let Some(ref sset) = status_filter_set {
            if !sset.contains(&n.status) {
                continue;
            }
        }
        if !include_closed && is_node_closed(&n.status) {
            continue;
        }
        if let Some(df) = date_from_clean {
            if n.due_date.trim().is_empty() || n.due_date.as_str() < df {
                continue;
            }
        }
        if let Some(dt) = date_to_clean {
            if n.due_date.trim().is_empty() || n.due_date.as_str() > dt {
                continue;
            }
        }
        if !is_client_visible_node(&n, client_safe) {
            filtered_internal_count += 1;
            continue;
        }
        if !is_node_closed(&n.status) || explicit_node_filter.is_some() {
            scoped_open_nodes.push(n.clone());
        }
        scoped_all_nodes.push(n);
    }

    let hidden_set: HashSet<&str> = req
        .hidden_blocks
        .as_ref()
        .map(|v| {
            v.iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let is_block_visible = |id: &str| !hidden_set.contains(id);
    let block_title = |id: &str, default_t: &str| -> String {
        req.block_titles
            .as_ref()
            .and_then(|m| m.get(id))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(default_t)
            .to_string()
    };
    let matter_override = |code: &str| -> Option<&MatterReportOverride> {
        req.matter_overrides.as_ref().and_then(|m| m.get(code))
    };
    let node_override = |code: &str| -> Option<&NodeReportOverride> {
        req.node_overrides.as_ref().and_then(|m| m.get(code))
    };

    let default_title = match req.scope.as_str() {
        "client" => format!(
            "{} · 在办案件进展与排期台账报告",
            req.client_group.as_deref().unwrap_or("专项客户")
        ),
        "matter" => {
            let m = &selected_matters[0];
            let m_title = matter_override(&m.matter_code)
                .and_then(|o| o.title.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&m.title);
            format!("{} · {}（项目进展报告）", m.matter_code, m_title)
        }
        _ => "全所在办知识产权案件工作台账报告".to_string(),
    };
    let report_title = req
        .custom_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&default_title)
        .to_string();

    // Option A: Delegate to deterministic PEM one-pager if selected for a single matter
    if template == "pem-onepager" && req.scope == "matter" {
        let m = &selected_matters[0];
        if let Some(pem_html) = try_render_pepin_pem_html(
            config,
            &m.matter_code,
            &m.client_group,
            &ref_str,
            client_safe,
        ) {
            return Ok(ProfessionalReportPreview {
                title: report_title,
                html: pem_html,
                matter_count: 1,
                node_count: scoped_open_nodes.len(),
                filtered_internal_count,
            });
        }
    }

    // Option B: Executive Ledger & Client Deliverable HTML
    let active_matters: Vec<&Matter> = selected_matters.iter().filter(|m| !m.is_quiet_waiting).collect();
    let waiting_matters: Vec<&Matter> = selected_matters.iter().filter(|m| m.is_quiet_waiting).collect();

    let urgent_action_nodes: Vec<&NodeItem> = scoped_open_nodes
        .iter()
        .filter(|n| {
            if explicit_node_filter.is_some() {
                return true;
            }
            if is_waiting_official(&n.status, &n.date_certainty) {
                return false;
            }
            if is_wbs_l1(&n.wbs_level, &n.node_kind) && n.child_count > 0 {
                return false;
            }
            n.is_overdue
                || matches!(n.days_remaining, Some(d) if d <= 30)
                || n.date_certainty == "正式日期"
        })
        .collect();

    let decisions_needed: Vec<&NodeItem> = scoped_open_nodes
        .iter()
        .filter(|n| {
            n.node_kind == "待客户决策"
                || n.node_kind == "待澄清事项"
                || n.status == "待客户确认"
        })
        .collect();

    let fonts_css = embedded_report_fonts_css();

    fn group_parallel_table_nodes<'a>(
        nodes: &[&'a NodeItem],
        node_overrides: Option<&HashMap<String, NodeReportOverride>>,
    ) -> Vec<(Vec<&'a NodeItem>, String)> {
        let mut groups: Vec<(Vec<&'a NodeItem>, Vec<String>)> = Vec::new();
        let mut idx_map: HashMap<String, usize> = HashMap::new();
        for &n in nodes {
            let has_ov = node_overrides.and_then(|m| m.get(&n.node_code)).is_some();
            let cg = n.client_group.trim();
            let norm_t = normalize_parallel_title(&n.title);
            let dt_key = if n.due_date.trim().is_empty() {
                n.window_label.trim()
            } else {
                n.due_date.trim()
            };
            let key = if !has_ov && !cg.is_empty() && !norm_t.is_empty() {
                format!("{cg}||{norm_t}||{dt_key}||{}", n.status.trim())
            } else {
                format!("single:{}:{}", n.node_code, groups.len())
            };
            if let Some(&idx) = idx_map.get(&key) {
                if !groups[idx].1.contains(&n.matter_code) {
                    groups[idx].1.push(n.matter_code.clone());
                    groups[idx].0.push(n);
                    continue;
                }
            }
            idx_map.insert(key, groups.len());
            groups.push((vec![n], vec![n.matter_code.clone()]));
        }
        groups
            .into_iter()
            .map(|(items, codes)| {
                let code_label = codes.join(" / ");
                (items, code_label)
            })
            .collect()
    }

    // Build rows
    let mut urgent_rows_html = String::new();
    for (grp, matter_codes_disp) in
        group_parallel_table_nodes(&urgent_action_nodes, req.node_overrides.as_ref())
    {
        let n = grp[0];
        let no = node_override(&n.node_code);
        let (nat_label, nat_cls) = node_nature_badge(n);
        let dt_disp = no
            .and_then(|o| o.date_text.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format_node_date_display(n));
        let rel = match n.days_remaining {
            Some(d) if d < 0 => format!("逾期 {} 天", -d),
            Some(0) => "今天".into(),
            Some(1) => "明天".into(),
            Some(2) => "后天".into(),
            Some(d) => format!("{} 天后", d),
            None => "待定".into(),
        };
        let raw_title = no
            .and_then(|o| o.title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                if client_safe {
                    clean_for_client(&n.title)
                } else {
                    n.title.clone()
                }
            });
        let basis = if let Some(b) = no
            .and_then(|o| o.basis.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            b.to_string()
        } else if client_safe {
            clean_for_client(if !n.window_label.trim().is_empty() {
                &n.window_label
            } else {
                &n.source_ref
            })
        } else {
            let mut parts = Vec::new();
            if !n.window_label.trim().is_empty() {
                parts.push(n.window_label.trim().to_string());
            }
            if !n.source_ref.trim().is_empty() {
                parts.push(n.source_ref.trim().to_string());
            }
            let clean_prog = crate::agent::tools::sanitize_human_legal_note(&n.progress_note);
            if !clean_prog.is_empty() {
                parts.push(format!("内注: {clean_prog}"));
            }
            parts.join(" · ")
        };
        let status_txt = no
            .and_then(|o| o.status.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&n.status);
        let status_cell = if client_safe {
            escape_html(status_txt)
        } else {
            format!(
                "{}{}",
                escape_html(status_txt),
                if n.needs_review {
                    format!(" <span class='tag-warn'>{}</span>", escape_html(&n.review_status))
                } else {
                    String::new()
                }
            )
        };
        let next_col = no
            .and_then(|o| o.next_action.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                let sanitized = crate::agent::tools::sanitize_human_legal_note(&n.next_action);
                if client_safe {
                    clean_for_client(&sanitized)
                } else {
                    sanitized
                }
            });
        let client_disp = if grp.len() > 1 {
            format!("{}（{}案并行）", n.client_group, grp.len())
        } else {
            n.client_group.clone()
        };
        urgent_rows_html.push_str(&format!(
            "<tr data-filter='active' data-search='{}'>
              <td class='mono nowrap'><strong>{}</strong><div class='sub'>{}</div></td>
              <td class='mono nowrap'><span class='case-pill'>{}</span><div class='sub'>{}</div></td>
              <td><span class='badge {nat_cls}'>{}</span></td>
              <td><strong>{}</strong>{}</td>
              <td>{}</td>
              <td>{}</td>
            </tr>",
            escape_html(&format!("{} {} {} {}", matter_codes_disp, n.client_group, raw_title, basis)),
            escape_html(&dt_disp),
            escape_html(&rel),
            escape_html(&matter_codes_disp),
            escape_html(&client_disp),
            escape_html(nat_label),
            escape_html(&raw_title),
            if basis.is_empty() {
                String::new()
            } else {
                format!("<div class='sub'>{}</div>", escape_html(&basis))
            },
            status_cell,
            escape_html(if next_col.is_empty() { "—" } else { &next_col }),
        ));
    }
    if urgent_rows_html.is_empty() {
        urgent_rows_html = "<tr><td colspan='6' class='empty-row'>近 30 日暂无需要紧急响应的期限或庭审事项</td></tr>".into();
    }

    let mut dec_rows_html = String::new();
    for (grp, matter_codes_disp) in
        group_parallel_table_nodes(&decisions_needed, req.node_overrides.as_ref())
    {
        let n = grp[0];
        let no = node_override(&n.node_code);
        let title_clean = no
            .and_then(|o| o.title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                if client_safe {
                    clean_for_client(&n.title)
                } else {
                    n.title.clone()
                }
            });
        let dt = no
            .and_then(|o| o.date_text.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format_node_date_display(n));
        let next_act = no
            .and_then(|o| o.next_action.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| clean_for_client(&crate::agent::tools::sanitize_human_legal_note(&n.next_action)));
        let status_txt = no
            .and_then(|o| o.status.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&n.status);
        dec_rows_html.push_str(&format!(
            "<tr>
              <td class='mono nowrap'><span class='case-pill'>{}</span></td>
              <td class='mono nowrap'>{}</td>
              <td><strong>{}</strong>{}</td>
              <td>{}</td>
            </tr>",
            escape_html(&matter_codes_disp),
            escape_html(&dt),
            escape_html(&title_clean),
            if !next_act.trim().is_empty() {
                format!("<div class='sub'>建议动作：{}</div>", escape_html(&next_act))
            } else {
                String::new()
            },
            escape_html(status_txt),
        ));
    }

    let build_matter_row = |m: &Matter, filter_tag: &str| -> String {
        let matter_open: Vec<&NodeItem> = scoped_open_nodes
            .iter()
            .filter(|n| n.matter_code == m.matter_code)
            .collect();
        let matter_actionable: Vec<&NodeItem> = matter_open
            .iter()
            .copied()
            .filter(|n| {
                !is_waiting_official(&n.status, &n.date_certainty)
                    && !(is_wbs_l1(&n.wbs_level, &n.node_kind) && n.child_count > 0)
            })
            .collect();
        let nearest = matter_actionable
            .iter()
            .copied()
            .find(|n| !n.due_date.trim().is_empty())
            .or_else(|| matter_actionable.first().copied())
            .or_else(|| matter_open.iter().copied().find(|n| !n.due_date.trim().is_empty()))
            .or_else(|| matter_open.first().copied());

        let mo = matter_override(&m.matter_code);
        let m_title = mo
            .and_then(|o| o.title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&m.title);

        let (next_date_txt, next_title) = if let Some(n) = nearest {
            let no = node_override(&n.node_code);
            let dt_txt = if let Some(dt_ov) = no
                .and_then(|o| o.date_text.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                dt_ov.to_string()
            } else if is_waiting_official(&n.status, &n.date_certainty) {
                compact_window_badge(&n.window_label)
            } else if !n.due_date.trim().is_empty() {
                let wd = weekday_cn(&n.due_date);
                let rel = match n.days_remaining {
                    Some(x) if x < 0 => format!("逾期{}d", -x),
                    Some(0) => "今天".into(),
                    Some(1) => "明天".into(),
                    Some(2) => "后天".into(),
                    Some(x) => format!("D-{x}"),
                    None => String::new(),
                };
                format!("{} {wd} · {rel}", n.due_date)
            } else {
                compact_window_badge(&n.window_label)
            };
            let title_str = no
                .and_then(|o| o.title.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    if client_safe {
                        clean_for_client(&n.title)
                    } else {
                        n.title.clone()
                    }
                });
            (dt_txt, title_str)
        } else {
            ("—".into(), "—".into())
        };
        let stage_text = mo
            .and_then(|o| o.stage_summary.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                let sanitized = crate::agent::tools::sanitize_human_legal_note(&m.stage_summary);
                if client_safe {
                    clean_for_client(&sanitized)
                } else {
                    sanitized
                }
            });
        let custom_next_line = mo
            .and_then(|o| o.next_note.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|txt| format!("<div class='sub' style='color:#0f4c5c;font-weight:500;'>{}</div>", escape_html(txt)))
            .unwrap_or_default();
        let sub_meta = [m.docket_no.as_str(), m.patent_no.as_str(), m.forum.as_str()]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        let wait_notes: Vec<String> = matter_open
            .iter()
            .filter(|n| is_waiting_official(&n.status, &n.date_certainty))
            .map(|n| format!("{} · {}", clean_for_client(&n.title), compact_window_badge(&n.window_label)))
            .collect();
        let wait_cnt = wait_notes.len();
        let wait_sub_line = if !m.is_quiet_waiting && wait_cnt > 0 {
            format!("<div class='sub'>+ 待排期：{}</div>", escape_html(&wait_notes.join("；")))
        } else {
            String::new()
        };
        let todo_label = if m.is_quiet_waiting {
            format!("{wait_cnt} 项待排期")
        } else {
            format!("{} 项进行中", matter_actionable.len())
        };
        format!(
            "<tr class='matter-row' data-filter='{filter_tag}' data-search='{}'>
              <td class='nowrap'>
                <div><span class='case-pill'>{}</span> <span class='sub-inline'>{}</span></div>
                <div class='sub'>{}</div>
              </td>
              <td>
                <div><strong>{}</strong></div>
                {}
              </td>
              <td>{}</td>
              <td>
                <div class='mono'><strong>{}</strong></div>
                <div class='sub'>{}</div>
                {custom_next_line}
                {wait_sub_line}
              </td>
              <td class='nowrap'>{}</td>
            </tr>",
            escape_html(&format!("{} {} {} {} {}", m.matter_code, m_title, m.client_group, stage_text, sub_meta)),
            escape_html(&m.matter_code),
            escape_html(&m.health_status),
            escape_html(&format!("{} · {}", m.client_group, m.case_type)),
            escape_html(m_title),
            if sub_meta.is_empty() {
                String::new()
            } else {
                format!("<div class='sub mono'>{}</div>", escape_html(&sub_meta))
            },
            escape_html(if stage_text.is_empty() { "—" } else { &stage_text }),
            escape_html(&next_date_txt),
            escape_html(&next_title),
            escape_html(&todo_label),
        )
    };

    let mut active_rows_html = String::new();
    for m in &active_matters {
        active_rows_html.push_str(&build_matter_row(m, "active"));
    }
    let mut waiting_rows_html = String::new();
    for m in &waiting_matters {
        waiting_rows_html.push_str(&build_matter_row(m, "waiting"));
    }

    // Single-matter full WBS + Events sections
    let mut single_wbs_section = String::new();
    let mut single_events_section = String::new();
    if req.scope == "matter" && selected_matters.len() == 1 {
        let target_m = &selected_matters[0];
        let mut wbs_rows = String::new();
        for n in &scoped_all_nodes {
            let no = node_override(&n.node_code);
            let closed = is_node_closed(&n.status);
            let indent = if n.parent_id.is_some() || n.wbs_level.starts_with("L2") {
                "padding-left: 26px;"
            } else {
                ""
            };
            let title_clean = no
                .and_then(|o| o.title.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    if client_safe {
                        clean_for_client(&n.title)
                    } else {
                        n.title.clone()
                    }
                });
            let dt = no
                .and_then(|o| o.date_text.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format_node_date_display(n));
            let basis_sub = no
                .and_then(|o| o.basis.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    if !n.window_label.trim().is_empty() {
                        clean_for_client(&n.window_label)
                    } else {
                        String::new()
                    }
                });
            let status_txt = no
                .and_then(|o| o.status.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&n.status);
            let (nat_label, nat_cls) = node_nature_badge(n);
            let mut internal_cols = String::new();
            if !client_safe {
                let mut stage_dates = Vec::new();
                if !n.internal_draft_start.is_empty() {
                    stage_dates.push(format!("初稿:{}", n.internal_draft_start));
                }
                if !n.internal_review_date.is_empty() {
                    stage_dates.push(format!("复核:{}", n.internal_review_date));
                }
                if !n.send_client_date.is_empty() {
                    stage_dates.push(format!("发客户:{}", n.send_client_date));
                }
                if !stage_dates.is_empty() {
                    internal_cols = format!("<div class='sub mono'>内控: {}</div>", escape_html(&stage_dates.join(" → ")));
                }
            }
            wbs_rows.push_str(&format!(
                "<tr class='{}'>
                  <td class='mono nowrap'>{}{}</td>
                  <td style='{indent}'><strong>{}</strong>{}{}</td>
                  <td><span class='badge {nat_cls}'>{}</span></td>
                  <td class='mono nowrap'>{}</td>
                  <td>{} ({}%)</td>
                </tr>",
                if closed { "row-muted" } else { "" },
                if indent.is_empty() { "" } else { "↳ " },
                escape_html(&n.node_code),
                escape_html(&title_clean),
                if !basis_sub.trim().is_empty() {
                    format!("<div class='sub'>{}</div>", escape_html(&basis_sub))
                } else {
                    String::new()
                },
                internal_cols,
                escape_html(nat_label),
                escape_html(&dt),
                escape_html(status_txt),
                n.progress_pct,
            ));
        }
        let wbs_heading = block_title("single_wbs", "全量 WBS 与排期节点（含阶段包进度）");
        single_wbs_section = format!(
            "<h2>{}</h2>
             <table><thead><tr><th>节点编号</th><th>工作包 / 具体节点</th><th>性质</th><th>日期/窗口</th><th>状态</th></tr></thead><tbody>{}</tbody></table>",
            escape_html(&wbs_heading),
            if wbs_rows.is_empty() {
                "<tr><td colspan='5' class='empty-row'>暂无排期节点</td></tr>".into()
            } else {
                wbs_rows
            }
        );

        let recent_ev = list_events(&conn, Some(&target_m.matter_code), 10)?;
        let mut ev_html = String::new();
        for ev in &recent_ev {
            let clean_ev_title = crate::agent::tools::sanitize_human_legal_note(&ev.title);
            let clean_ev_detail = crate::agent::tools::sanitize_human_legal_note(&ev.detail);
            ev_html.push_str(&format!(
                "<tr><td class='mono nowrap'>{}</td><td class='nowrap'><span class='badge badge-slate'>{}</span></td><td><strong>{}</strong>{}</td></tr>",
                escape_html(&ev.event_date),
                escape_html(&ev.category),
                escape_html(&clean_ev_title),
                if !clean_ev_detail.trim().is_empty() {
                    format!("<div class='sub'>{}</div>", escape_html(&clean_ev_detail))
                } else {
                    String::new()
                }
            ));
        }
        if !ev_html.is_empty() {
            let ev_heading_def = format!("近期核心工作动态（最近 {} 条）", recent_ev.len());
            let ev_heading = block_title("single_events", &ev_heading_def);
            single_events_section = format!(
                "<h2>{}</h2><table><thead><tr><th>日期</th><th>类别</th><th>动态详情</th></tr></thead><tbody>{ev_html}</tbody></table>",
                escape_html(&ev_heading)
            );
        }
    }

    let exec_note_heading = block_title("exec_note", "汇报摘要 / 核心建议");
    let exec_note_html = match req.executive_note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(note) => format!(
            "<div class='exec-note'><div class='exec-note-title'>{}</div><p>{}</p></div>",
            escape_html(&exec_note_heading),
            escape_html(note).replace('\n', "<br/>")
        ),
        None => String::new(),
    };

    let audience_badge = if client_safe {
        "<span class='aud-badge aud-client'>🛡️ 对外客户交付版（已脱敏内部倒排）</span>"
    } else {
        "<span class='aud-badge aud-partner'>🔍 内部合伙人全量版（含内部核对与倒排）</span>"
    };

    let kpi_block_html = format!(
        r#"<div class="kpi-strip">
      <div class="kpi-card"><div class="kpi-val">{m_count}</div><div class="kpi-lbl">纳入统计案件</div></div>
      <div class="kpi-card"><div class="kpi-val">{active_count}</div><div class="kpi-lbl">活跃推进中案件</div></div>
      <div class="kpi-card"><div class="kpi-val" style="color:#991b1b;">{urgent_count}</div><div class="kpi-lbl">近期/硬期限关注</div></div>
      <div class="kpi-card"><div class="kpi-val" style="color:#5b21b6;">{dec_count}</div><div class="kpi-lbl">待客户决策/澄清</div></div>
      <div class="kpi-card"><div class="kpi-val" style="color:#64748b;">{wait_count}</div><div class="kpi-lbl">静默待官方排期</div></div>
    </div>"#,
        m_count = selected_matters.len(),
        active_count = active_matters.len(),
        urgent_count = urgent_action_nodes.len(),
        dec_count = decisions_needed.len(),
        wait_count = waiting_matters.len(),
    );

    let toolbar_block_html = format!(
        r#"<div class="toolbar no-print">
      <div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">
        <button class="tbtn is-active" onclick="filterRows('all', this)">全部案件</button>
        <button class="tbtn" onclick="filterRows('active', this)">仅看活跃推进 ({active_count})</button>
        <button class="tbtn" onclick="filterRows('waiting', this)">仅看等待排期 ({wait_count})</button>
      </div>
      <div style="display:flex;gap:8px;align-items:center;">
        <input type="text" placeholder="实时筛选案号、标题、摘要..." oninput="searchRows(this.value)" />
        <button class="tbtn" onclick="window.print()">打印 / 另存 PDF</button>
      </div>
    </div>"#,
        active_count = active_matters.len(),
        wait_count = waiting_matters.len(),
    );

    let urgent_heading = block_title("urgent", "近期重点期限与官方程序清单（未来 30 天及确定日期）");
    let urgent_block_html = format!(
        "<h2>{}</h2>
    <table>
      <thead><tr><th>日期 / 倒计时</th><th>案号</th><th>性质</th><th>事项与程序依据</th><th>状态</th><th>下一步动作</th></tr></thead>
      <tbody>{}</tbody>
    </table>",
        escape_html(&urgent_heading),
        urgent_rows_html
    );

    let decisions_block_html = if decisions_needed.is_empty() {
        String::new()
    } else {
        let dec_def = format!("待客户决策与确认事项（{} 项）", decisions_needed.len());
        let dec_heading = block_title("decisions", &dec_def);
        format!(
            "<h2>{}</h2><table><thead><tr><th>案号</th><th>期望日期</th><th>决策 / 澄清事项</th><th>状态</th></tr></thead><tbody>{}</tbody></table>",
            escape_html(&dec_heading),
            dec_rows_html
        )
    };

    let active_heading_def = format!("活跃推进案件进展台账（{} 件）", active_matters.len());
    let active_heading = block_title("active_ledger", &active_heading_def);
    let active_body = if active_rows_html.is_empty() {
        "<tr><td colspan='5' class='empty-row'>当前筛选范围无活跃推进案件</td></tr>".into()
    } else {
        active_rows_html
    };
    let active_ledger_block_html = format!(
        "<h2>{}</h2>
    <table>
      <thead><tr><th>案号 / 状态</th><th>案件名称与案号/专利号</th><th>当前阶段综述</th><th>最近关键节点</th><th>在办数</th></tr></thead>
      <tbody>{}</tbody>
    </table>",
        escape_html(&active_heading),
        active_body
    );

    let waiting_block_html = if waiting_matters.is_empty() {
        String::new()
    } else {
        let wait_def = format!("静默监控：待法院 / 国知局安排开庭与口审案件（{} 件）", waiting_matters.len());
        let wait_heading = block_title("waiting", &wait_def);
        format!(
            "<h2>{}</h2><table><thead><tr><th>案号 / 状态</th><th>案件名称</th><th>当前程序阶段</th><th>预估排期窗口</th><th>待监控</th></tr></thead><tbody>{}</tbody></table>",
            escape_html(&wait_heading),
            waiting_rows_html
        )
    };

    let mut block_map: HashMap<String, String> = HashMap::new();
    if is_block_visible("kpi") {
        block_map.insert("kpi".into(), kpi_block_html);
    }
    if is_block_visible("exec_note") && !exec_note_html.is_empty() {
        block_map.insert("exec_note".into(), exec_note_html);
    }
    if is_block_visible("toolbar") {
        block_map.insert("toolbar".into(), toolbar_block_html);
    }
    if is_block_visible("urgent") {
        block_map.insert("urgent".into(), urgent_block_html);
    }
    if is_block_visible("decisions") && !decisions_block_html.is_empty() {
        block_map.insert("decisions".into(), decisions_block_html);
    }
    if is_block_visible("active_ledger") {
        block_map.insert("active_ledger".into(), active_ledger_block_html);
    }
    if is_block_visible("waiting") && !waiting_block_html.is_empty() {
        block_map.insert("waiting".into(), waiting_block_html);
    }
    if is_block_visible("single_wbs") && !single_wbs_section.is_empty() {
        block_map.insert("single_wbs".into(), single_wbs_section);
    }
    if is_block_visible("single_events") && !single_events_section.is_empty() {
        block_map.insert("single_events".into(), single_events_section);
    }

    let mut custom_keys = Vec::new();
    if let Some(customs) = &req.custom_blocks {
        for cb in customs {
            let key = if cb.id.starts_with("custom:") {
                cb.id.clone()
            } else {
                format!("custom:{}", cb.id)
            };
            if !is_block_visible(&key) {
                continue;
            }
            let t = block_title(&key, cb.title.trim());
            let b = cb.body.trim();
            if t.is_empty() && b.is_empty() {
                continue;
            }
            let h = format!(
                "<section class='custom-block'>{}{}</section>",
                if t.is_empty() {
                    String::new()
                } else {
                    format!("<h2>{}</h2>", escape_html(&t))
                },
                if b.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<div class='custom-block-body'>{}</div>",
                        escape_html(b).replace('\n', "<br/>")
                    )
                }
            );
            block_map.insert(key.clone(), h);
            custom_keys.push(key);
        }
    }

    let mut default_order: Vec<String> = vec![
        "kpi".into(),
        "exec_note".into(),
        "toolbar".into(),
    ];
    for ck in &custom_keys {
        default_order.push(ck.clone());
    }
    default_order.extend([
        "urgent".into(),
        "decisions".into(),
        "active_ledger".into(),
        "waiting".into(),
        "single_wbs".into(),
        "single_events".into(),
    ]);

    let mut seen_blocks = HashSet::new();
    let mut sections_html = String::new();
    if let Some(order) = &req.block_order {
        for raw_id in order {
            let key = raw_id.trim().to_string();
            if key.is_empty() || !seen_blocks.insert(key.clone()) {
                continue;
            }
            if let Some(fragment) = block_map.remove(&key) {
                sections_html.push_str(&fragment);
                sections_html.push('\n');
            }
        }
    }
    for key in default_order {
        if !seen_blocks.insert(key.clone()) {
            continue;
        }
        if let Some(fragment) = block_map.remove(&key) {
            sections_html.push_str(&fragment);
            sections_html.push('\n');
        }
    }

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>{title}</title>
<style>
  {fonts_css}
  @page {{ size: A4 landscape; margin: 10mm; }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0; padding: 24px 28px;
    background: #f5f7fa; color: #162a3a;
    font-family: var(--font-report-swiss);
    font-size: 12.5px; line-height: 1.5;
    -webkit-print-color-adjust: exact; print-color-adjust: exact;
  }}
  .container {{
    max-width: 1240px; margin: 0 auto; background: #ffffff;
    border: 1px solid #d9e2ec; border-radius: 12px;
    padding: 24px 28px; box-shadow: 0 10px 28px rgba(15, 43, 60, 0.06);
  }}
  .header {{
    display: flex; justify-content: space-between; align-items: flex-start; gap: 16px;
    border-bottom: 2.5px solid #163a52; padding-bottom: 14px; margin-bottom: 16px;
  }}
  .kicker {{ font-size: 11px; letter-spacing: 0.1em; color: #52687a; text-transform: uppercase; }}
  h1 {{ margin: 4px 0 6px; font-size: 22px; font-weight: 700; color: #0f2d40; }}
  h2 {{
    margin: 20px 0 10px; font-size: 14px; font-weight: 700; color: #0f2d40;
    border-left: 3.5px solid #933c2e; padding-left: 10px;
  }}
  .aud-badge {{
    display: inline-block; padding: 4px 10px; border-radius: 999px; font-size: 11.5px; font-weight: 600;
  }}
  .aud-client {{ background: #ecfdf5; color: #065f46; border: 1px solid #a7f3d0; }}
  .aud-partner {{ background: #fef3c7; color: #92400e; border: 1px solid #fcd34d; }}
  .kpi-strip {{ display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 10px; margin-bottom: 16px; }}
  .kpi-card {{ background: #f8fafc; border: 1px solid #e2e8f0; border-radius: 8px; padding: 10px 12px; }}
  .kpi-val {{ font-size: 20px; font-weight: 700; color: #0f2d40; font-variant-numeric: tabular-nums; }}
  .kpi-lbl {{ font-size: 11px; color: #5c7384; margin-top: 2px; }}
  .exec-note {{
    background: #fcfaf5; border: 1px solid #dfd3ba; border-left: 4px solid #933c2e;
    border-radius: 8px; padding: 11px 14px; margin-bottom: 16px;
  }}
  .exec-note-title {{ font-size: 11.5px; font-weight: 700; color: #933c2e; margin-bottom: 4px; }}
  .exec-note p {{ margin: 0; font-size: 12.5px; color: #2b241d; }}
  .toolbar {{
    display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: 10px;
    background: #f1f5f9; border: 1px solid #dce4ee; border-radius: 8px; padding: 8px 12px; margin-bottom: 14px;
  }}
  .toolbar input {{
    border: 1px solid #cbd5e1; border-radius: 6px; padding: 5px 9px; font-size: 12px; min-width: 220px;
  }}
  .tbtn {{
    border: 1px solid #cbd5e1; background: #fff; color: #1e293b; border-radius: 6px;
    padding: 5px 10px; font-size: 11.5px; font-weight: 600; cursor: pointer;
  }}
  .tbtn.is-active {{ background: #0f2d40; color: #fff; border-color: #0f2d40; }}
  table {{ width: 100%; border-collapse: collapse; margin-bottom: 10px; font-size: 12px; }}
  th {{
    background: #f1f5f9; color: #334155; text-align: left; font-size: 11px;
    font-weight: 700; padding: 8px 9px; border-bottom: 1.5px solid #cbd5e1;
  }}
  td {{ padding: 8px 9px; border-bottom: 1px solid #e2e8f0; vertical-align: top; }}
  tr:nth-child(even) td {{ background: #fbfdff; }}
  .mono {{ font-family: var(--font-report-mono); font-variant-numeric: tabular-nums; }}
  .nowrap {{ white-space: nowrap; }}
  .sub {{ font-size: 11px; color: #5c7384; margin-top: 2px; line-height: 1.4; }}
  .sub-inline {{ font-size: 11px; color: #475569; }}
  .case-pill {{
    display: inline-block; padding: 1px 6px; border-radius: 4px;
    background: #e6eef5; color: #0f2d40; font-weight: 700; font-family: var(--font-report-mono);
  }}
  .badge {{ display: inline-block; padding: 2px 7px; border-radius: 4px; font-size: 11px; font-weight: 600; white-space: nowrap; }}
  .badge-red {{ background: #fee2e2; color: #991b1b; }}
  .badge-violet {{ background: #ede9fe; color: #5b21b6; }}
  .badge-teal {{ background: #ccfbf1; color: #115e59; }}
  .badge-navy {{ background: #e2e8f0; color: #1e293b; }}
  .badge-slate {{ background: #f1f5f9; color: #475569; }}
  .tag-warn {{ background: #fef3c7; color: #92400e; padding: 1px 5px; border-radius: 4px; font-size: 10.5px; }}
  .row-muted {{ opacity: 0.6; }}
  .empty-row {{ text-align: center; color: #64748b; padding: 16px; }}
  .custom-block {{
    margin: 14px 0 16px; padding: 13px 16px;
    border: 1px solid #cbd5e1; border-left: 4px solid #b45309;
    background: #fffbeb; border-radius: 0 8px 8px 0;
  }}
  .custom-block h2 {{ margin-top: 0; border-bottom-color: #fde68a; }}
  .custom-block-body {{ font-size: 13px; color: #1e293b; line-height: 1.65; }}
  .footer {{
    margin-top: 18px; padding-top: 10px; border-top: 1px solid #e2e8f0;
    display: flex; justify-content: space-between; font-size: 11px; color: #64748b;
  }}
  @media print {{
    body {{ background: #fff; padding: 0; }}
    .container {{ box-shadow: none; border: 0; padding: 0; max-width: 100%; }}
    .no-print {{ display: none !important; }}
    tr {{ page-break-inside: avoid; }}
  }}
</style>
</head>
<body>
  <div class="container">
    <div class="header">
      <div>
        <div class="kicker">CASY LEGAL INTELLIGENCE · SCHEDULE &amp; PROGRESS REPORT</div>
        <h1>{title}</h1>
        <div class="sub">基准日期：{ref_str}（{ref_wd}） · 纳入案件 {m_count} 件 · 在办事项 {n_count} 项{redacted_note}</div>
      </div>
      <div style="text-align:right;">
        {audience_badge}
      </div>
    </div>

    {sections_html}

    <div class="footer">
      <div>由 Casy 法律工作台（Rust + Pepin SQLite 确定性引擎）生成</div>
      <div class="mono">Generated at {ref_str} · Casy v{pkg_ver}</div>
    </div>
  </div>
<script>
let currentMode = 'all';
let currentSearch = '';
function applyFilter() {{
  document.querySelectorAll('tr.matter-row').forEach(tr => {{
    const modeOk = currentMode === 'all' || tr.dataset.filter === currentMode;
    const textOk = !currentSearch || (tr.dataset.search || '').toLowerCase().includes(currentSearch);
    tr.style.display = (modeOk && textOk) ? '' : 'none';
  }});
}}
function filterRows(mode, btn) {{
  currentMode = mode;
  document.querySelectorAll('.toolbar .tbtn').forEach(b => b.classList.remove('is-active'));
  if (btn) btn.classList.add('is-active');
  applyFilter();
}}
function searchRows(val) {{
  currentSearch = (val || '').trim().toLowerCase();
  applyFilter();
}}
</script>
</body>
</html>"#,
        title = escape_html(&report_title),
        ref_str = escape_html(&ref_str),
        ref_wd = weekday_cn(&ref_str),
        m_count = selected_matters.len(),
        n_count = scoped_open_nodes.len(),
        redacted_note = if client_safe && filtered_internal_count > 0 {
            format!(" · 已自动隐去 {filtered_internal_count} 项内部节点")
        } else {
            String::new()
        },
        audience_badge = audience_badge,
        sections_html = sections_html,
        pkg_ver = env!("CARGO_PKG_VERSION"),
    );

    Ok(ProfessionalReportPreview {
        title: report_title,
        html,
        matter_count: selected_matters.len(),
        node_count: scoped_open_nodes.len(),
        filtered_internal_count,
    })
}

pub fn export_professional_report(
    config: &AppConfig,
    req: &ProfessionalReportRequest,
    format: &str,
) -> Result<ExportResult> {
    let preview = build_professional_report_html(config, req)?;
    fs::create_dir_all(&config.reports_dir)?;
    let date_tag = req
        .reference_date
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::db::today_date().format("%Y-%m-%d").to_string());
    let scope_tag = match req.scope.as_str() {
        "client" => req.client_group.as_deref().unwrap_or("client"),
        "matter" => req.matter_code.as_deref().unwrap_or("matter"),
        _ => "all-cases",
    };
    let aud_tag = req.audience.as_deref().unwrap_or("client-safe");
    let safe_scope: String = scope_tag
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let template = req.template.as_deref().unwrap_or("executive-ledger");

    if format == "pdf" {
        let tmp_html = config
            .reports_dir
            .join(format!(".tmp-pro-{}.html", uuid::Uuid::new_v4()));
        let pdf_name = format!("casy-report-{safe_scope}-{aud_tag}-{date_tag}.pdf");
        let out_pdf = config.reports_dir.join(pdf_name);
        fs::write(&tmp_html, preview.html.as_bytes())?;
        let layout = if template == "pem-onepager" && req.scope == "matter" {
            "1360x765"
        } else {
            "A4-landscape"
        };
        let render_res = render_html_file_to_pdf(&tmp_html, &out_pdf, layout);
        let _ = fs::remove_file(&tmp_html);
        render_res?;
        let bytes = fs::metadata(&out_pdf)?.len() as usize;
        Ok(ExportResult {
            path: out_pdf.to_string_lossy().to_string(),
            format: "pdf".into(),
            bytes,
        })
    } else if format == "png" {
        let tmp_html = config
            .reports_dir
            .join(format!(".tmp-pro-{}.html", uuid::Uuid::new_v4()));
        let png_name = format!("casy-report-{safe_scope}-{aud_tag}-{date_tag}.png");
        let out_png = config.reports_dir.join(png_name);
        let static_html = preview
            .html
            .replacen("</head>", "<style>.no-print{display:none!important;}</style></head>", 1);
        fs::write(&tmp_html, static_html.as_bytes())?;
        let vp_width = if template == "pem-onepager" && req.scope == "matter" {
            1360
        } else {
            1240
        };
        let render_res = render_html_file_to_png(&tmp_html, &out_png, vp_width);
        let _ = fs::remove_file(&tmp_html);
        render_res?;
        let bytes = fs::metadata(&out_png)?.len() as usize;
        Ok(ExportResult {
            path: out_png.to_string_lossy().to_string(),
            format: "png".into(),
            bytes,
        })
    } else {
        let html_name = format!("casy-report-{safe_scope}-{aud_tag}-{date_tag}.html");
        let out_html = config.reports_dir.join(html_name);
        fs::write(&out_html, preview.html.as_bytes())?;
        Ok(ExportResult {
            path: out_html.to_string_lossy().to_string(),
            format: "html".into(),
            bytes: preview.html.len(),
        })
    }
}

pub fn export_report_to_disk(
    config: &AppConfig,
    kind: &str,
    format: &str,
    style_id: &str,
    date_str: &str,
    polished_narrative: Option<&str>,
) -> Result<ExportResult> {
    let target_date = NaiveDate::parse_from_str(date_str.trim(), "%Y-%m-%d")?;
    let conn = open_conn(&config.db_path)?;
    fs::create_dir_all(&config.reports_dir)?;

    let (content, is_md) = if kind == "weekly" {
        let w = generate_weekly_summary(&conn, target_date)?;
        if format == "md" {
            let mut md = w.markdown.clone();
            if let Some(p) = polished_narrative {
                if !p.trim().is_empty() {
                    md.push_str(&format!("\n## 工作札记与研判附注\n{}\n", p.trim()));
                }
            }
            (md, true)
        } else {
            (
                render_briefing_html("weekly", style_id, None, Some(&w), polished_narrative),
                false,
            )
        }
    } else {
        let mut d = generate_daily_brief(&conn, target_date)?;
        if let Ok(wb) = crate::workbench_db::open_workbench_conn(&config.workbench_db_path) {
            if let Ok(rhythm) = crate::workbench_db::get_today_rhythm(&wb, &conn, target_date) {
                d.focus_minutes = rhythm.focus_minutes_today;
                if let Some(j) = rhythm.journal {
                    d.journal_note = j.note_text;
                    d.mood = j.mood;
                }
            }
        }
        if format == "md" {
            let mut md = d.markdown.clone();
            if let Some(p) = polished_narrative {
                if !p.trim().is_empty() {
                    md.push_str(&format!("\n## 工作札记与研判附注\n{}\n", p.trim()));
                }
            }
            (md, true)
        } else {
            (
                render_briefing_html("daily", style_id, Some(&d), None, polished_narrative),
                false,
            )
        }
    };

    if format == "pdf" && !is_md {
        let tmp_html = config
            .reports_dir
            .join(format!(".tmp-keepsake-{}.html", uuid::Uuid::new_v4()));
        let pdf_path = config
            .reports_dir
            .join(format!("casy-{kind}-{date_str}-{style_id}.pdf"));
        fs::write(&tmp_html, content.as_bytes())?;
        let layout = if style_id == "keepsake-receipt" || style_id == "receipt" {
            "receipt"
        } else {
            "A4"
        };
        let res = render_html_file_to_pdf(&tmp_html, &pdf_path, layout);
        let _ = fs::remove_file(&tmp_html);
        res?;
        let bytes = fs::metadata(&pdf_path)?.len() as usize;
        return Ok(ExportResult {
            path: pdf_path.to_string_lossy().to_string(),
            format: "pdf".into(),
            bytes,
        });
    }

    let ext = if is_md { "md" } else { "html" };
    let filename = format!("casy-{kind}-{date_str}-{style_id}.{ext}");
    let out_path = config.reports_dir.join(filename);
    fs::write(&out_path, content.as_bytes())?;
    Ok(ExportResult {
        path: out_path.to_string_lossy().to_string(),
        format: ext.to_string(),
        bytes: content.len(),
    })
}

fn node_to_brief_item(n: &NodeItem, matter_by_code: &std::collections::HashMap<String, &Matter>) -> PersonalBriefItem {
    let m = matter_by_code.get(&n.matter_code).copied();
    PersonalBriefItem {
        code: n.node_code.clone(),
        matter_code: n.matter_code.clone(),
        client_group: m.map(|x| x.client_group.clone()).unwrap_or_else(|| n.client_group.clone()),
        matter_title: m.map(|x| x.title.clone()).unwrap_or_else(|| n.matter_title.clone()),
        title: n.title.clone(),
        status: n.status.clone(),
        node_kind: n.node_kind.clone(),
        date_certainty: n.date_certainty.clone(),
        due_date: n.due_date.clone(),
        window_label: n.window_label.clone(),
        next_action: crate::agent::tools::sanitize_human_legal_note(&n.next_action),
        days_remaining: n.days_remaining,
    }
}

pub fn generate_personal_brief(
    config: &AppConfig,
    kind_raw: &str,
    target_date: NaiveDate,
) -> Result<PersonalBriefPayload> {
    let kind = match kind_raw.trim() {
        "evening" => "evening",
        "todo" => "todo",
        "weekly" => "weekly",
        _ => "morning",
    };
    let date_str = target_date.format("%Y-%m-%d").to_string();
    let tomorrow_str = (target_date + Duration::days(1)).format("%Y-%m-%d").to_string();
    let plus_3d_str = (target_date + Duration::days(3)).format("%Y-%m-%d").to_string();
    let plus_7d_str = (target_date + Duration::days(7)).format("%Y-%m-%d").to_string();
    let days_from_mon = target_date.weekday().num_days_from_monday() as i64;
    let week_start_d = target_date - Duration::days(days_from_mon);
    let week_end_d = week_start_d + Duration::days(6);
    let week_start = week_start_d.format("%Y-%m-%d").to_string();
    let week_end = week_end_d.format("%Y-%m-%d").to_string();

    let pepin = open_conn(&config.db_path)?;
    let matters = list_matters(&pepin, target_date, None, None, false)?;
    let matter_by_code: std::collections::HashMap<String, &Matter> = matters
        .iter()
        .map(|m| (m.matter_code.clone(), m))
        .collect();
    let all_nodes = list_nodes(&pepin, target_date, None, None, None, false, false, None)?;

    let wb_opt = crate::workbench_db::open_workbench_conn(&config.workbench_db_path).ok();
    let all_todos = wb_opt
        .as_ref()
        .and_then(|wb| crate::workbench_db::list_quick_todos(wb, true).ok())
        .unwrap_or_default();
    let map_todo = |t: &crate::workbench_db::QuickTodo| PersonalBriefTodoItem {
        id: t.id,
        title: t.title.clone(),
        matter_code: t.matter_code.clone(),
        client_group: matter_by_code
            .get(&t.matter_code)
            .map(|m| m.client_group.clone())
            .unwrap_or_default(),
        due_date: t.due_date.clone(),
        done: t.done,
        completed_at: t.completed_at.clone(),
    };
    let todos_open: Vec<PersonalBriefTodoItem> = all_todos
        .iter()
        .filter(|t| !t.done)
        .map(map_todo)
        .collect();
    let todos_done_today: Vec<PersonalBriefTodoItem> = all_todos
        .iter()
        .filter(|t| t.done && t.completed_at.starts_with(&date_str))
        .map(map_todo)
        .collect();

    let open_nodes: Vec<PersonalBriefItem> = all_nodes
        .iter()
        .filter(|n| !is_node_closed(&n.status) && !is_wbs_l1(&n.wbs_level, &n.node_kind))
        .map(|n| node_to_brief_item(n, &matter_by_code))
        .collect();
    let completed_today_raw: Vec<PersonalBriefItem> = all_nodes
        .iter()
        .filter(|n| {
            is_node_closed(&n.status)
                && (n.updated_at.starts_with(&date_str)
                    || n.final_submit_note.contains(&date_str[5..]))
        })
        .map(|n| node_to_brief_item(n, &matter_by_code))
        .collect();
    let completed_today = merge_parallel_brief_items(completed_today_raw);

    let journal_note = wb_opt
        .as_ref()
        .and_then(|wb| {
            crate::workbench_db::load_journal_note(wb, kind, &date_str)
                .ok()
                .flatten()
                .or_else(|| {
                    if kind == "morning" {
                        crate::workbench_db::load_journal_note(wb, "daily", &date_str)
                            .ok()
                            .flatten()
                    } else {
                        None
                    }
                })
        });
    let note_text = journal_note.as_ref().map(|j| j.note_text.clone()).unwrap_or_default();
    let mood = journal_note.as_ref().map(|j| j.mood.clone()).unwrap_or_else(|| "从容".into());

    let tomorrow_preview_raw: Vec<PersonalBriefItem> = open_nodes
        .iter()
        .filter(|n| {
            !n.due_date.is_empty()
                && ((n.due_date >= tomorrow_str && n.due_date <= plus_3d_str) || n.due_date == date_str)
        })
        .cloned()
        .collect();
    let tomorrow_preview = merge_parallel_brief_items(tomorrow_preview_raw);

    match kind {
        "evening" => {
            let today_events = list_events(&pepin, None, 40)
                .unwrap_or_default()
                .into_iter()
                .filter(|ev| ev.event_date == date_str)
                .collect::<Vec<_>>();
            let event_items: Vec<PersonalBriefItem> = today_events
                .iter()
                .map(|ev| {
                    let clean_ev_title = crate::agent::tools::sanitize_human_legal_note(&ev.title)
                        .trim_end_matches(&format!("({date_str})"))
                        .trim_end_matches(&format!("（{date_str}）"))
                        .trim()
                        .to_string();
                    PersonalBriefItem {
                        code: format!("EV-{}", ev.id),
                        matter_code: ev.matter_code.clone(),
                        client_group: matter_by_code
                            .get(&ev.matter_code)
                            .map(|m| m.client_group.clone())
                            .unwrap_or_default(),
                        matter_title: matter_by_code
                            .get(&ev.matter_code)
                            .map(|m| m.title.clone())
                            .unwrap_or_default(),
                        title: format!("[{}] {}", ev.category, clean_ev_title),
                        status: "已记录".into(),
                        node_kind: "工作动态".into(),
                        date_certainty: "实际日期".into(),
                        due_date: ev.event_date.clone(),
                        window_label: String::new(),
                        next_action: crate::agent::tools::sanitize_human_legal_note(&ev.detail),
                        days_remaining: Some(0),
                    }
                })
                .collect();
            let event_items = merge_parallel_brief_items(event_items);

            let daily = generate_daily_brief(&pepin, target_date)?;
            let mut achievements = Vec::new();
            if !completed_today.is_empty() {
                achievements.push(Achievement {
                    kind: "done_today".into(),
                    count: completed_today.len() as i64,
                    label: "今日办结节点".into(),
                    highlights: completed_today.iter().take(4).map(|x| x.title.clone()).collect(),
                });
            }
            if !todos_done_today.is_empty() {
                achievements.push(Achievement {
                    kind: "todo_today".into(),
                    count: todos_done_today.len() as i64,
                    label: "今日完成随手待办".into(),
                    highlights: todos_done_today.iter().take(4).map(|x| x.title.clone()).collect(),
                });
            }
            if !event_items.is_empty() {
                achievements.push(Achievement {
                    kind: "events_today".into(),
                    count: event_items.len() as i64,
                    label: "今日沟通与进展记录".into(),
                    highlights: event_items.iter().take(4).map(|x| x.title.clone()).collect(),
                });
            }

            let sections = vec![
                PersonalBriefSection {
                    key: "done_today".into(),
                    title: "今日已完成与推进成果".into(),
                    subtitle: "TODAY ACCOMPLISHED".into(),
                    items: completed_today.clone(),
                },
                PersonalBriefSection {
                    key: "events_today".into(),
                    title: "今日沟通动态与卷宗推进".into(),
                    subtitle: "COMMUNICATION & LOGS".into(),
                    items: event_items,
                },
                PersonalBriefSection {
                    key: "tomorrow_todos".into(),
                    title: "明日及近 3 日待办预告".into(),
                    subtitle: "TOMORROW AGENDA".into(),
                    items: tomorrow_preview.clone(),
                },
            ];

            let mut md = format!("# 晚间办案复盘 · {date_str}\n\n## 今日战果\n");
            for item in &completed_today {
                md.push_str(&format!("- [x] {} · {}\n", item.matter_code, item.title));
            }
            for td in &todos_done_today {
                md.push_str(&format!("- [x] [待办] {}\n", td.title));
            }
            md.push_str("\n## 明日及近 3 日重点待办\n");
            for item in &tomorrow_preview {
                md.push_str(&format!("- [ ] {} {} · {}\n", item.due_date, item.matter_code, item.title));
            }
            if !note_text.is_empty() {
                md.push_str(&format!("\n## 晚间复盘手记\n{note_text}\n"));
            }

            Ok(PersonalBriefPayload {
                kind: "evening".into(),
                date: date_str.clone(),
                week_start,
                week_end,
                headline: format!("晚间办案总结 · {date_str}"),
                subtitle: "EVENING REVIEW & TOMORROW HANDOFF".into(),
                stats: vec![
                    PersonalBriefStat { label: "今日办结节点".into(), value: completed_today.len().to_string(), note: "台账结项".into() },
                    PersonalBriefStat { label: "今日完成待办".into(), value: todos_done_today.len().to_string(), note: "清单已勾".into() },
                    PersonalBriefStat { label: "明日与近3日".into(), value: tomorrow_preview.len().to_string(), note: "近3日排期".into() },
                    PersonalBriefStat { label: "待完随手待办".into(), value: todos_open.len().to_string(), note: "个人待办池".into() },
                ],
                journal_note: note_text,
                mood,
                achievements,
                sections,
                todos_open,
                todos_done_today,
                tomorrow_preview,
                completed_today,
                reflection_quote: daily.encouragement,
                markdown: md,
            })
        }
        "todo" => {
            let urgent_now = merge_parallel_brief_items(
                open_nodes
                    .iter()
                    .filter(|n| !n.due_date.is_empty() && n.days_remaining.unwrap_or(99) <= 2)
                    .cloned()
                    .collect(),
            );
            let this_week = merge_parallel_brief_items(
                open_nodes
                    .iter()
                    .filter(|n| !n.due_date.is_empty() && matches!(n.days_remaining, Some(d) if d > 2 && d <= 7))
                    .cloned()
                    .collect(),
            );
            let client_gates = merge_parallel_brief_items(
                open_nodes
                    .iter()
                    .filter(|n| n.status == "待客户确认" || n.node_kind == "待客户决策" || n.node_kind == "待澄清事项")
                    .cloned()
                    .collect(),
            );

            let sections = vec![
                PersonalBriefSection {
                    key: "urgent_now".into(),
                    title: "今日与逾期必办动作".into(),
                    subtitle: "IMMEDIATE ACTIONS".into(),
                    items: urgent_now.clone(),
                },
                PersonalBriefSection {
                    key: "this_week".into(),
                    title: "未来 7 日推进待办".into(),
                    subtitle: "THIS WEEK PLAN".into(),
                    items: this_week.clone(),
                },
                PersonalBriefSection {
                    key: "client_gates".into(),
                    title: "待客户确认与外部跟进".into(),
                    subtitle: "CLIENT FOLLOW-UPS".into(),
                    items: client_gates.clone(),
                },
            ];

            let mut md = format!("# 办案待办行动专报 · {date_str}\n\n## 随手待办 ({} 项)\n", todos_open.len());
            for td in &todos_open {
                md.push_str(&format!("- [ ] {} {}\n", td.title, if td.due_date.is_empty() { String::new() } else { format!("(截止 {})", td.due_date) }));
            }
            md.push_str(&format!("\n## 紧迫案件节点 ({} 项)\n", urgent_now.len() + this_week.len()));
            for item in urgent_now.iter().chain(this_week.iter()) {
                md.push_str(&format!("- [ ] {} | {} · {}\n", item.due_date, item.matter_code, item.title));
            }

            Ok(PersonalBriefPayload {
                kind: "todo".into(),
                date: date_str.clone(),
                week_start,
                week_end,
                headline: format!("待办事项行动清单 · {date_str}"),
                subtitle: "ACTIONABLE TODO CHECKLIST".into(),
                stats: vec![
                    PersonalBriefStat { label: "随手待办未完".into(), value: todos_open.len().to_string(), note: "个人清单".into() },
                    PersonalBriefStat { label: "今明硬截点".into(), value: urgent_now.len().to_string(), note: "急需收口".into() },
                    PersonalBriefStat { label: "本周内排期".into(), value: this_week.len().to_string(), note: "7日窗口".into() },
                    PersonalBriefStat { label: "待客户催办".into(), value: client_gates.len().to_string(), note: "外部协同".into() },
                ],
                journal_note: note_text,
                mood,
                achievements: vec![],
                sections,
                todos_open,
                todos_done_today,
                tomorrow_preview,
                completed_today,
                reflection_quote: "按优先级逐项核销待办与法定期限。".into(),
                markdown: md,
            })
        }
        "weekly" => {
            let weekly = generate_weekly_summary(&pepin, target_date)?;
            let next_14d = merge_parallel_brief_items(
                weekly
                    .next_14d_nodes
                    .iter()
                    .map(|n| node_to_brief_item(n, &matter_by_code))
                    .collect(),
            );
            let active_top = merge_parallel_brief_items(
                open_nodes
                    .iter()
                    .filter(|n| n.date_certainty == "正式日期" || n.node_kind == "开庭/口审")
                    .take(16)
                    .cloned()
                    .collect(),
            );
            Ok(PersonalBriefPayload {
                kind: "weekly".into(),
                date: date_str,
                week_start: weekly.week_start.clone(),
                week_end: weekly.week_end.clone(),
                headline: format!("每周办案复盘 · {} ~ {}", weekly.week_start, weekly.week_end),
                subtitle: "WEEKLY REVIEW & FORECAST".into(),
                stats: vec![
                    PersonalBriefStat { label: "本周办结".into(), value: weekly.completed_count.to_string(), note: "已结节点".into() },
                    PersonalBriefStat { label: "未来14日排期".into(), value: weekly.next_14d_nodes.len().to_string(), note: "下两周重点".into() },
                    PersonalBriefStat { label: "在办案件".into(), value: matters.len().to_string(), note: "活跃组合".into() },
                    PersonalBriefStat { label: "需复核/逾期".into(), value: (weekly.overdue_count + weekly.needs_review_count).to_string(), note: "重点关照".into() },
                ],
                journal_note: note_text,
                mood,
                achievements: weekly.achievements,
                sections: vec![
                    PersonalBriefSection {
                        key: "next_14d".into(),
                        title: "未来两周核心日程与开庭期限".into(),
                        subtitle: "NEXT 14 DAYS".into(),
                        items: next_14d,
                    },
                    PersonalBriefSection {
                        key: "hard_dates".into(),
                        title: "正式法定日期总览".into(),
                        subtitle: "FORMAL DEADLINES".into(),
                        items: active_top,
                    },
                ],
                todos_open,
                todos_done_today,
                tomorrow_preview,
                completed_today,
                reflection_quote: weekly.encouragement,
                markdown: weekly.markdown,
            })
        }
        _ => {
            let daily = generate_daily_brief(&pepin, target_date)?;
            let hard_items = merge_parallel_brief_items(
                daily
                    .hard_schedule
                    .iter()
                    .map(|n| node_to_brief_item(n, &matter_by_code))
                    .collect(),
            );
            let near_7d_items = merge_parallel_brief_items(
                daily
                    .near_7d
                    .iter()
                    .map(|n| node_to_brief_item(n, &matter_by_code))
                    .collect(),
            );
            let client_items = merge_parallel_brief_items(
                open_nodes
                    .iter()
                    .filter(|n| n.status == "待客户确认" || n.node_kind == "待客户决策")
                    .cloned()
                    .collect(),
            );

            Ok(PersonalBriefPayload {
                kind: "morning".into(),
                date: daily.date.clone(),
                week_start,
                week_end,
                headline: format!("每日办案晨报 · {}", daily.date),
                subtitle: "MORNING PLANNING BRIEF".into(),
                stats: vec![
                    PersonalBriefStat { label: "今日硬截点".into(), value: hard_items.len().to_string(), note: "3日内法定/庭审".into() },
                    PersonalBriefStat { label: "近7日排期".into(), value: near_7d_items.len().to_string(), note: "本周焦点".into() },
                    PersonalBriefStat { label: "随手待办".into(), value: todos_open.len().to_string(), note: "今日清单".into() },
                    PersonalBriefStat { label: "在办案件".into(), value: matters.len().to_string(), note: "全案监测".into() },
                ],
                journal_note: note_text,
                mood,
                achievements: daily.achievements,
                sections: vec![
                    PersonalBriefSection {
                        key: "hard".into(),
                        title: "今日焦点与 3 日硬截点".into(),
                        subtitle: "HARD SCHEDULE".into(),
                        items: hard_items,
                    },
                    PersonalBriefSection {
                        key: "near7".into(),
                        title: format!("未来 7 日推进排期（至 {plus_7d_str}）"),
                        subtitle: "NEXT 7 DAYS".into(),
                        items: near_7d_items,
                    },
                    PersonalBriefSection {
                        key: "client".into(),
                        title: "待客户确认与反馈事项".into(),
                        subtitle: "CLIENT GATES".into(),
                        items: client_items,
                    },
                ],
                todos_open,
                todos_done_today,
                tomorrow_preview,
                completed_today,
                reflection_quote: daily.encouragement,
                markdown: daily.markdown,
            })
        }
    }
}

pub fn hydrate_keepsake_html(html: &str) -> String {
    let paper_b64 = B64.encode(EMBEDDED_PAPER_FIBER_WARM);
    let oxblood_b64 = B64.encode(EMBEDDED_WAX_SEAL_OXBLOOD);
    let gold_b64 = B64.encode(EMBEDDED_WAX_SEAL_GOLD);
    let playfair_b64 = B64.encode(EMBEDDED_FONT_PLAYFAIR);
    let cinzel_b64 = B64.encode(EMBEDDED_FONT_CINZEL);
    let garamond_b64 = B64.encode(EMBEDDED_FONT_GARAMOND);
    let jakarta_b64 = B64.encode(EMBEDDED_FONT_JAKARTA);
    let jetbrains_b64 = B64.encode(EMBEDDED_FONT_JETBRAINS);

    html.replace(
        "/assets/paper-fiber-warm.png",
        &format!("data:image/png;base64,{paper_b64}"),
    )
    .replace(
        "/assets/wax-seal-oxblood.png",
        &format!("data:image/png;base64,{oxblood_b64}"),
    )
    .replace(
        "/assets/wax-seal-antique-gold.png",
        &format!("data:image/png;base64,{gold_b64}"),
    )
    .replace(
        "/fonts/PlayfairDisplay-Bold.woff2",
        &format!("data:font/woff2;base64,{playfair_b64}"),
    )
    .replace(
        "/fonts/Cinzel-Bold.woff2",
        &format!("data:font/woff2;base64,{cinzel_b64}"),
    )
    .replace(
        "/fonts/EBGaramond-SemiBold.woff2",
        &format!("data:font/woff2;base64,{garamond_b64}"),
    )
    .replace(
        "/fonts/PlusJakartaSans-Bold.woff2",
        &format!("data:font/woff2;base64,{jakarta_b64}"),
    )
    .replace(
        "/fonts/JetBrainsMono-Regular.woff2",
        &format!("data:font/woff2;base64,{jetbrains_b64}"),
    )
}

fn sanitize_file_stem(file_stem: &str, fallback: &str) -> String {
    let raw: String = file_stem
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let trimmed = raw.trim_matches('-');
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    // Cap both character count (<= 100) and UTF-8 byte length (<= 180) so
    // `.tmp-{stem}-{uuid}.html` stays safely below macOS 255-byte NAME_MAX.
    let mut out = String::new();
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx >= 100 || out.len() + ch.len_utf8() > 180 {
            break;
        }
        out.push(ch);
    }
    let clean = out.trim_matches('-');
    if clean.is_empty() {
        fallback.to_string()
    } else {
        clean.to_string()
    }
}

pub fn export_html_snapshot_to_pdf(
    config: &AppConfig,
    file_stem: &str,
    html: &str,
    layout: Option<&str>,
) -> Result<ExportResult> {
    fs::create_dir_all(&config.reports_dir)?;
    let hydrated = hydrate_keepsake_html(html);
    let stem = sanitize_file_stem(file_stem, "casy-keepsake");
    let tmp_html = config
        .reports_dir
        .join(format!(".tmp-snap-{}.html", uuid::Uuid::new_v4()));
    let out_pdf = config.reports_dir.join(format!("{stem}.pdf"));
    fs::write(&tmp_html, hydrated.as_bytes())?;
    let render_res = render_html_file_to_pdf(&tmp_html, &out_pdf, layout.unwrap_or("A4"));
    let _ = fs::remove_file(&tmp_html);
    render_res?;
    let bytes = fs::metadata(&out_pdf)?.len() as usize;
    Ok(ExportResult {
        path: out_pdf.to_string_lossy().to_string(),
        format: "pdf".into(),
        bytes,
    })
}

pub fn export_html_snapshot_to_png(
    config: &AppConfig,
    file_stem: &str,
    html: &str,
    viewport_width: Option<u32>,
) -> Result<ExportResult> {
    fs::create_dir_all(&config.reports_dir)?;
    let hydrated = hydrate_keepsake_html(html);
    let stem = sanitize_file_stem(file_stem, "casy-keepsake");
    let tmp_html = config
        .reports_dir
        .join(format!(".tmp-snap-png-{}.html", uuid::Uuid::new_v4()));
    let out_png = config.reports_dir.join(format!("{stem}.png"));
    fs::write(&tmp_html, hydrated.as_bytes())?;
    let render_res = render_html_file_to_png(&tmp_html, &out_png, viewport_width.unwrap_or(920));
    let _ = fs::remove_file(&tmp_html);
    render_res?;
    let bytes = fs::metadata(&out_png)?.len() as usize;
    Ok(ExportResult {
        path: out_png.to_string_lossy().to_string(),
        format: "png".into(),
        bytes,
    })
}

pub fn export_html_snapshot_to_html(
    config: &AppConfig,
    file_stem: &str,
    html: &str,
) -> Result<ExportResult> {
    fs::create_dir_all(&config.reports_dir)?;
    let hydrated = hydrate_keepsake_html(html);
    let stem = sanitize_file_stem(file_stem, "casy-keepsake");
    let out_html = config.reports_dir.join(format!("{stem}.html"));
    let tmp_html = config
        .reports_dir
        .join(format!(".tmp-{stem}-{}.html", uuid::Uuid::new_v4()));
    fs::write(&tmp_html, hydrated.as_bytes())?;
    fs::rename(&tmp_html, &out_html)?;
    let bytes = fs::metadata(&out_html)?.len() as usize;
    Ok(ExportResult {
        path: out_html.to_string_lossy().to_string(),
        format: "html".into(),
        bytes,
    })
}

fn escape_html_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn export_matter_chronicle(
    config: &AppConfig,
    conn: &Connection,
    today: NaiveDate,
    matter_code: &str,
) -> Result<ExportResult> {
    fs::create_dir_all(&config.reports_dir)?;
    let detail = crate::db::get_matter_detail(conn, today, matter_code)?;
    let m = &detail.matter;

    let mut nodes_sorted = detail.nodes.clone();
    nodes_sorted.sort_by(|a, b| {
        let da = if a.due_date.is_empty() { "9999-99-99" } else { &a.due_date };
        let db = if b.due_date.is_empty() { "9999-99-99" } else { &b.due_date };
        da.cmp(db).then(a.sort_order.cmp(&b.sort_order))
    });

    let mut node_rows = String::new();
    for n in &nodes_sorted {
        let d_str = if n.due_date.is_empty() {
            if n.window_label.is_empty() { "待通知" } else { &n.window_label }
        } else {
            &n.due_date
        };
        node_rows.push_str(&format!(
            "<tr><td class='mono'>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape_html_text(&n.node_code),
            escape_html_text(d_str),
            escape_html_text(&n.node_kind),
            escape_html_text(&n.title),
            escape_html_text(&n.status),
            escape_html_text(&n.next_action),
        ));
    }

    let mut events_sorted = detail.events.clone();
    events_sorted.sort_by(|a, b| a.event_date.cmp(&b.event_date).then(a.id.cmp(&b.id)));
    let mut ev_rows = String::new();
    for ev in &events_sorted {
        let star = if ev.importance == "key" { "★ " } else { "" };
        let linked = ev
            .node_id
            .map(|nid| format!(" <span class='tag'>已转节点 #{nid}</span>"))
            .unwrap_or_default();
        ev_rows.push_str(&format!(
            "<div class='ev-row'><div class='ev-date mono'>{}</div><div class='ev-body'><div class='ev-head'><span class='tag'>{}</span> <strong>{}{}</strong>{}</div><div class='ev-detail'>{}</div></div></div>",
            escape_html_text(&ev.event_date),
            escape_html_text(&ev.category),
            star,
            escape_html_text(&ev.title),
            linked,
            escape_html_text(&ev.detail),
        ));
    }
    if ev_rows.is_empty() {
        ev_rows = "<div class='empty'>暂无过程动态记录</div>".to_string();
    }

    let mut contact_rows = String::new();
    for c in &detail.contacts {
        contact_rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td class='mono'>{}</td><td>{}</td></tr>",
            escape_html_text(&c.name),
            escape_html_text(&c.role),
            escape_html_text(&c.organization),
            escape_html_text(&c.contact_info),
            escape_html_text(&c.notes),
        ));
    }
    if contact_rows.is_empty() {
        contact_rows = "<tr><td colspan='5' class='empty'>暂无已关联关系人</td></tr>".to_string();
    }

    let date_tag = today.format("%Y-%m-%d").to_string();
    let html = format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="UTF-8"/><title>案件进展记录 · {code}</title>
<style>
  body{{font-family:-apple-system,'PingFang SC',sans-serif;background:#f7f4ec;color:#221c16;padding:30px;}}
  .sheet{{max-width:960px;margin:0 auto;background:#fffdf8;border:1px solid #dfd3ba;border-radius:12px;padding:28px 34px;box-shadow:0 8px 28px rgba(42,28,12,0.08);}}
  h1{{font-family:'Songti SC',serif;color:#933c2e;margin:0 0 6px;font-size:22px;}}
  h2{{font-size:14px;color:#0f2d40;border-bottom:1.5px solid #e2d6bc;padding-bottom:6px;margin:22px 0 10px;}}
  .meta{{font-size:12.5px;color:#5c5042;line-height:1.6;margin-bottom:12px;}}
  .stage{{background:#fcf7ea;border-left:4px solid #933c2e;padding:10px 14px;border-radius:6px;font-size:12.5px;margin-bottom:14px;}}
  table{{width:100%;border-collapse:collapse;font-size:12px;}}
  th,td{{border-bottom:1px solid #ebe2ce;padding:7px 8px;text-align:left;vertical-align:top;}}
  th{{background:#f4ecda;color:#4a3d2f;font-size:11px;}}
  .mono{{font-family:'SF Mono',ui-monospace,monospace;font-variant-numeric:tabular-nums;white-space:nowrap;}}
  .ev-row{{display:flex;gap:14px;padding:8px 0;border-bottom:1px dashed #e7ddc8;font-size:12.5px;}}
  .ev-date{{width:96px;flex-shrink:0;color:#70604b;font-weight:600;}}
  .ev-body{{flex:1;min-width:0;}}
  .ev-detail{{font-size:11.5px;color:#5c5042;margin-top:3px;white-space:pre-wrap;}}
  .tag{{display:inline-block;padding:1px 6px;border-radius:4px;background:#efe6d2;color:#704c2c;font-size:10.5px;font-weight:600;}}
  .empty{{color:#8a7860;font-size:12px;padding:10px 0;}}
  @media print{{body{{background:#fff;padding:0;}}.sheet{{border:0;box-shadow:none;padding:0;}}}}
</style></head><body><div class="sheet">
  <h1>《案件推进记录》· {code} · {title}</h1>
  <div class="meta">客户：{client} · 程序类型：{ctype} · 案号：{docket} · 专利/标的号：{patent} · 审理机构：{forum} · 当事人：{parties} · 导出日期：{date_tag}</div>
  <div class="stage"><strong>当前阶段摘要（{health}）：</strong>{stage}</div>
  <h2>一、排期节点与核心里程碑（共 {ncount} 项）</h2>
  <table><thead><tr><th>编码</th><th>日期/窗口</th><th>性质</th><th>事项</th><th>状态</th><th>下一步/备注</th></tr></thead><tbody>{node_rows}</tbody></table>
  <h2>二、过程动态流水（共 {ecount} 条）</h2>
  {ev_rows}
  <h2>三、案件关系人名录</h2>
  <table><thead><tr><th>姓名</th><th>角色</th><th>机构</th><th>联系方式</th><th>备注</th></tr></thead><tbody>{contact_rows}</tbody></table>
</div></body></html>"#,
        code = escape_html_text(&m.matter_code),
        title = escape_html_text(&m.title),
        client = escape_html_text(&m.client_group),
        ctype = escape_html_text(&m.case_type),
        docket = escape_html_text(if m.docket_no.is_empty() { "—" } else { &m.docket_no }),
        patent = escape_html_text(if m.patent_no.is_empty() { "—" } else { &m.patent_no }),
        forum = escape_html_text(if m.forum.is_empty() { "—" } else { &m.forum }),
        parties = escape_html_text(if m.parties.is_empty() { "—" } else { &m.parties }),
        health = escape_html_text(&m.health_status),
        stage = escape_html_text(if m.stage_summary.is_empty() { "推进中" } else { &m.stage_summary }),
        ncount = nodes_sorted.len(),
        ecount = events_sorted.len(),
    );

    let safe_code: String = m
        .matter_code
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let out_path = config
        .reports_dir
        .join(format!("chronicle-{safe_code}-{date_tag}.html"));
    fs::write(&out_path, html.as_bytes())?;
    Ok(ExportResult {
        path: out_path.to_string_lossy().to_string(),
        format: "html".into(),
        bytes: html.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use crate::models::CreateNodeInput;

    #[test]
    fn test_daily_brief_omits_zero_counts_and_renders_wax_seal_html() {
        let (_tmp, conn) = setup_test_db();
        // On 2026-12-02, yesterday (2026-12-01) touched 1 matter ('T-01'),
        // so only count > 0 achievements ("matter") should be included.
        let brief = generate_daily_brief(&conn, NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()).unwrap();
        assert_eq!(brief.achievements.len(), 1);
        assert_eq!(brief.achievements[0].kind, "matter");

        // On 2026-12-10 (quiet yesterday 2026-12-09), achievements should be empty
        // and encouragement should still offer warm support.
        let quiet = generate_daily_brief(&conn, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap()).unwrap();
        assert!(quiet.achievements.is_empty());
        assert!(!quiet.encouragement.is_empty());

        let html = render_briefing_html("daily", "scroll", Some(&quiet), None, Some("今天也请照顾好自己。"));
        assert!(html.contains("data:image/png;base64,"));
        assert!(html.contains("@page"));
        assert!(html.contains("今天也请照顾好自己。"));
    }

    #[test]
    fn test_professional_report_redaction_and_real_pdf_generation() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("pepin.db");
        let reports_dir = dir.path().join("reports");
        let conn = open_conn(&db_path).unwrap();
        crate::db::tests::init_schema_for_conn(&conn);

        let today = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        crate::db::create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "T-01".into(),
                title: "向法院提交正式答辩状".into(),
                node_kind: Some("法定期限".into()),
                date_certainty: Some("正式日期".into()),
                due_date: Some("2026-12-05".into()),
                due_time: Some("09:30".into()),
                client_visible: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        crate::db::create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "T-01".into(),
                title: "内部底稿复核（不对客户展示）".into(),
                node_kind: Some("内部任务".into()),
                date_certainty: Some("内部目标".into()),
                due_date: Some("2026-12-03".into()),
                client_visible: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        crate::db::create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "T-01".into(),
                title: "等待口审排期".into(),
                node_kind: Some("开庭/口审".into()),
                date_certainty: Some("预计窗口".into()),
                due_date: Some("2027-03-26".into()),
                window_label: Some("预计 2027 年第一季度".into()),
                status: Some("待通知".into()),
                client_visible: Some(true),
                ..Default::default()
            },
        )
        .unwrap();

        let mut cfg = AppConfig::load();
        cfg.db_path = db_path;
        cfg.reports_dir = reports_dir;

        let client_prev = build_professional_report_html(
            &cfg,
            &ProfessionalReportRequest {
                scope: "all".into(),
                audience: Some("client-safe".into()),
                reference_date: Some("2026-12-02".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(client_prev.filtered_internal_count, 1);
        assert!(client_prev.html.contains("向法院提交正式答辩状"));
        assert!(!client_prev.html.contains("内部底稿复核（不对客户展示）"));
        assert!(!client_prev.html.contains("2027-03-26"));
        assert!(client_prev.html.contains("2027 Q1"));

        let partner_prev = build_professional_report_html(
            &cfg,
            &ProfessionalReportRequest {
                scope: "all".into(),
                audience: Some("partner-full".into()),
                reference_date: Some("2026-12-02".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(partner_prev.filtered_internal_count, 0);
        assert!(partner_prev.html.contains("内部底稿复核（不对客户展示）"));

        let pdf_res = export_professional_report(
            &cfg,
            &ProfessionalReportRequest {
                scope: "all".into(),
                audience: Some("client-safe".into()),
                reference_date: Some("2026-12-02".into()),
                ..Default::default()
            },
            "pdf",
        )
        .unwrap();
        assert_eq!(pdf_res.format, "pdf");
        assert!(pdf_res.bytes > 5000);
        let pdf_head = fs::read(&pdf_res.path).unwrap();
        assert!(pdf_head.starts_with(b"%PDF-"));
    }

    #[test]
    fn test_filtered_professional_report_and_personal_brief_modes() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("pepin.db");
        let wb_path = dir.path().join("wb.db");
        let reports_dir = dir.path().join("reports");
        let conn = open_conn(&db_path).unwrap();
        crate::db::tests::init_schema_for_conn(&conn);
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();

        conn.execute(
            "INSERT INTO matters (matter_code, client_group, case_type, title, docket_no, patent_no, forum, parties, health_status, stage_summary, archived, created_at, updated_at)
             VALUES ('M-999', '星辰光能', '民事诉讼', '星辰二号维权案', '', '', '示例高院', '星辰 vs 丙方', '🟢 正常推进', '筹备起诉', 0, '2026-12-01', '2026-12-01')",
            [],
        )
        .unwrap();

        let n_keep = crate::db::create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "T-01".into(),
                title: "已勾选导出事项甲".into(),
                node_kind: Some("法定期限".into()),
                date_certainty: Some("正式日期".into()),
                due_date: Some("2026-12-10".into()),
                client_visible: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let _n_drop = crate::db::create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "M-999".into(),
                title: "未勾选排除事项乙".into(),
                node_kind: Some("法定期限".into()),
                date_certainty: Some("正式日期".into()),
                due_date: Some("2026-12-11".into()),
                client_visible: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let n_done = crate::db::create_node(
            &conn,
            today,
            CreateNodeInput {
                matter_code: "T-01".into(),
                title: "今日完成复核归档".into(),
                status: Some("已完成".into()),
                due_date: Some("2026-12-06".into()),
                ..Default::default()
            },
        )
        .unwrap();
        conn.execute(
            "UPDATE nodes SET updated_at = '2026-12-06T18:00:00+08:00' WHERE node_code = ?1",
            params![n_done.node_code],
        )
        .unwrap();

        let wb = crate::workbench_db::open_workbench_conn(&wb_path).unwrap();
        crate::workbench_db::create_quick_todo(&wb, "下午联系鉴定机构确认清单", "T-01", "2026-12-06").unwrap();
        crate::workbench_db::save_journal_note(&wb, "evening", "2026-12-06", "充实", "完成晚间总结复盘测试").unwrap();

        let mut cfg = AppConfig::load();
        cfg.db_path = db_path;
        cfg.workbench_db_path = wb_path;
        cfg.reports_dir = reports_dir;

        // Filtered professional report strictly includes only T-01 + n_keep
        let filtered = build_professional_report_html(
            &cfg,
            &ProfessionalReportRequest {
                scope: "all".into(),
                matter_codes: Some(vec!["T-01".into()]),
                node_codes: Some(vec![n_keep.node_code.clone()]),
                reference_date: Some("2026-12-06".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(filtered.matter_count, 1);
        assert!(filtered.html.contains("已勾选导出事项甲"));
        assert!(!filtered.html.contains("未勾选排除事项乙"));
        assert!(!filtered.html.contains("M-999"));
        assert!(!filtered.html.to_lowercase().contains(concat!("zhi", "lin")));

        // Block composer overrides, hidden blocks, ordering & custom block assertions
        let mut custom_titles = HashMap::new();
        custom_titles.insert("urgent".into(), "定制重点截止日期一览".into());
        let mut m_overrides = HashMap::new();
        m_overrides.insert(
            "T-01".into(),
            MatterReportOverride {
                stage_summary: Some("客户确认后的导出阶段摘要".into()),
                next_note: Some("客户侧明日反馈确认函".into()),
                ..Default::default()
            },
        );
        let mut n_overrides = HashMap::new();
        n_overrides.insert(
            n_keep.node_code.clone(),
            NodeReportOverride {
                title: Some("定制化交付节点标题甲".into()),
                ..Default::default()
            },
        );
        let customized = build_professional_report_html(
            &cfg,
            &ProfessionalReportRequest {
                scope: "all".into(),
                matter_codes: Some(vec!["T-01".into()]),
                node_codes: Some(vec![n_keep.node_code.clone()]),
                reference_date: Some("2026-12-06".into()),
                hidden_blocks: Some(vec!["kpi".into()]),
                block_order: Some(vec![
                    "custom:memo-1".into(),
                    "active_ledger".into(),
                    "urgent".into(),
                ]),
                block_titles: Some(custom_titles),
                custom_blocks: Some(vec![ReportCustomBlock {
                    id: "memo-1".into(),
                    title: "交付特别说明".into(),
                    body: "第一行说明\n第二行注意事项".into(),
                    placement: None,
                }]),
                matter_overrides: Some(m_overrides),
                node_overrides: Some(n_overrides),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!customized.html.contains("<div class=\"kpi-strip\">"));
        assert!(customized.html.contains("交付特别说明"));
        assert!(customized.html.contains("第一行说明<br/>第二行注意事项"));
        assert!(customized.html.contains("定制重点截止日期一览"));
        assert!(customized.html.contains("客户确认后的导出阶段摘要"));
        assert!(customized.html.contains("客户侧明日反馈确认函"));
        assert!(customized.html.contains("定制化交付节点标题甲"));
        let pos_custom = customized.html.find("交付特别说明").unwrap();
        let pos_ledger = customized.html.find("活跃推进案件进展台账").unwrap();
        let pos_urgent = customized.html.find("定制重点截止日期一览").unwrap();
        assert!(pos_custom < pos_ledger && pos_ledger < pos_urgent);

        // Export PNG check for both Professional Report & Keepsake HTML snapshot
        let pro_png = export_professional_report(
            &cfg,
            &ProfessionalReportRequest {
                scope: "all".into(),
                matter_codes: Some(vec!["T-01".into()]),
                node_codes: Some(vec![n_keep.node_code.clone()]),
                reference_date: Some("2026-12-06".into()),
                ..Default::default()
            },
            "png",
        )
        .unwrap();
        assert_eq!(pro_png.format, "png");
        assert!(pro_png.bytes > 5000);
        let png_head = fs::read(&pro_png.path).unwrap();
        assert!(png_head.starts_with(b"\x89PNG\r\n\x1a\n"));

        let snap_png = export_html_snapshot_to_png(
            &cfg,
            "keepsake-test-2026-12-06",
            "<!doctype html><html><body><div style='padding:24px;font-family:sans-serif;'>Casy Keepsake PNG Check</div></body></html>",
            Some(920),
        )
        .unwrap();
        assert_eq!(snap_png.format, "png");
        assert!(snap_png.bytes > 1000);
        let snap_head = fs::read(&snap_png.path).unwrap();
        assert!(snap_head.starts_with(b"\x89PNG\r\n\x1a\n"));

        // All 4 Personal Brief Modes return distinct tailored payloads
        let m_brief = generate_personal_brief(&cfg, "morning", today).unwrap();
        let e_brief = generate_personal_brief(&cfg, "evening", today).unwrap();
        let t_brief = generate_personal_brief(&cfg, "todo", today).unwrap();
        let w_brief = generate_personal_brief(&cfg, "weekly", today).unwrap();

        assert_eq!(m_brief.kind, "morning");
        assert_eq!(e_brief.kind, "evening");
        assert_eq!(t_brief.kind, "todo");
        assert_eq!(w_brief.kind, "weekly");
        assert!(e_brief.journal_note.contains("完成晚间总结复盘测试"));
        assert!(!e_brief.completed_today.is_empty());
        assert_eq!(t_brief.todos_open.len(), 1);
    }

    #[test]
    fn test_export_html_snapshot_to_html_hydrates_assets_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AppConfig::load();
        cfg.reports_dir = dir.path().join("reports");

        let raw_html = r#"<!doctype html><html><body style="background-image:url('/assets/paper-fiber-warm.png')"><img src="/assets/wax-seal-oxblood.png"/><img src="/assets/wax-seal-antique-gold.png"/></body></html>"#;
        let res = export_html_snapshot_to_html(&cfg, "keepsake/test:2026", raw_html).unwrap();
        assert_eq!(res.format, "html");
        assert!(res.bytes > raw_html.len());
        let written = fs::read_to_string(&res.path).unwrap();
        assert!(!written.contains("/assets/paper-fiber-warm.png"));
        assert!(!written.contains("/assets/wax-seal-oxblood.png"));
        assert!(!written.contains("/assets/wax-seal-antique-gold.png"));
        assert!(written.contains("data:image/png;base64,"));

        // Ensure no temporary file remains in reports_dir
        let leftover_tmp = fs::read_dir(&cfg.reports_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().starts_with(".tmp-"));
        assert!(!leftover_tmp);

        // Extremely long ASCII & CJK stems must not fail with ENAMETOOLONG
        let long_ascii = "a".repeat(220);
        let res_ascii = export_html_snapshot_to_html(&cfg, &long_ascii, raw_html).unwrap();
        assert!(std::path::Path::new(&res_ascii.path).exists());
        let fname_ascii = std::path::Path::new(&res_ascii.path)
            .file_name()
            .unwrap()
            .to_string_lossy();
        assert!(fname_ascii.len() <= 200);

        let long_cjk = "案".repeat(120);
        let res_cjk = export_html_snapshot_to_html(&cfg, &long_cjk, raw_html).unwrap();
        assert!(std::path::Path::new(&res_cjk.path).exists());
    }

    #[test]
    fn test_merge_parallel_brief_items_and_hydrate_fonts() {
        let make_item = |code: &str, mcode: &str, mtitle: &str, title: &str, next: &str| PersonalBriefItem {
            code: code.into(),
            matter_code: mcode.into(),
            client_group: "晨星材料".into(),
            matter_title: mtitle.into(),
            title: title.into(),
            status: "待客户确认".into(),
            node_kind: "待客户决策".into(),
            date_certainty: "内部目标".into(),
            due_date: "2026-12-08".into(),
            window_label: String::new(),
            next_action: next.into(),
            days_remaining: Some(1),
        };
        let merged = merge_parallel_brief_items(vec![
            make_item("P-404-01", "P-404", "晨星 · 5号专利侵权 vs 乙方", "元素检测方法技术咨询", "短备注"),
            make_item("P-405-01", "P-405", "晨星 · 6号专利侵权 vs 乙方", "元素检测方法技术咨询", "征询专家确认取样方法"),
            make_item("P-404-02", "P-404", "晨星 · 5号专利侵权 vs 乙方", "元素检测方法技术咨询", "同一案件第二个节点不误并"),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].matter_code, "P-404 / P-405");
        assert!(merged[0].matter_title.contains("5号 / 6号"));
        assert!(merged[0].matter_title.contains("2案"));
        assert_eq!(merged[0].next_action, "征询专家确认取样方法");
        assert_eq!(merged[1].matter_code, "P-404");

        let hydrated = hydrate_keepsake_html(
            "src: url('/fonts/PlayfairDisplay-Bold.woff2') format('woff2'); src: url('/fonts/JetBrainsMono-Regular.woff2');",
        );
        assert!(!hydrated.contains("/fonts/PlayfairDisplay-Bold.woff2"));
        assert!(!hydrated.contains("/fonts/JetBrainsMono-Regular.woff2"));
        assert!(hydrated.contains("data:font/woff2;base64,"));
    }
}
