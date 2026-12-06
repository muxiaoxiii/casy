use crate::db::{create_event, now_iso};
use crate::models::CreateEventInput;
use anyhow::{anyhow, Context, Result};
use chrono::{Duration, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusSession {
    pub id: i64,
    pub date_ymd: String,
    pub matter_code: String,
    pub node_code: String,
    pub title: String,
    pub minutes: i64,
    pub completed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalNote {
    pub kind: String,
    pub date_key: String,
    pub mood: String,
    pub note_text: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayEffortCell {
    pub date: String,
    pub nodes_done: i64,
    pub focus_minutes: i64,
    pub events_count: i64,
    pub files_count: i64,
    pub score_level: i64, // 0..=4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickTodo {
    pub id: i64,
    pub title: String,
    pub matter_code: String,
    pub due_date: String,
    pub done: bool,
    pub created_at: String,
    pub completed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayRhythm {
    pub date_ymd: String,
    pub pinned_node_codes: Vec<String>,
    pub focus_minutes_today: i64,
    pub focus_sessions_today: Vec<FocusSession>,
    pub journal: Option<JournalNote>,
    pub footprint_28d: Vec<DayEffortCell>,
    pub quick_todos: Vec<QuickTodo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordFocusInput {
    pub matter_code: String,
    pub node_code: String,
    pub title: String,
    pub minutes: i64,
    pub date_ymd: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSavedView {
    pub id: i64,
    pub scope: String,
    pub name: String,
    pub state_json: String,
    pub pinned: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDependency {
    pub from_node_code: String,
    pub to_node_code: String,
    pub kind: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDossierLinkItem {
    pub node_code: String,
    pub dossier_entry_id: i64,
    pub role: String,
    pub note: String,
    pub created_at: String,
    pub original_name: String,
    pub full_path: String,
    pub ext: String,
    pub matter_code: String,
    pub evidence_no: String,
    pub stage_folder: String,
}

fn ensure_wb_column(conn: &Connection, table: &str, col: &str, col_def: &str) -> Result<()> {
    let pragma = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&pragma)?;
    let existing: HashSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    if !existing.contains(col) {
        let ddl = format!("ALTER TABLE {table} ADD COLUMN {col} {col_def}");
        conn.execute(&ddl, [])?;
    }
    Ok(())
}

pub fn open_workbench_conn(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let conn = Connection::open(path)
        .with_context(|| format!("无法打开工作台数据库: {}", path.display()))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;

         CREATE TABLE IF NOT EXISTS daily_pins (
             date_ymd TEXT NOT NULL,
             node_code TEXT NOT NULL,
             pinned_at TEXT NOT NULL,
             PRIMARY KEY (date_ymd, node_code)
         );

         CREATE TABLE IF NOT EXISTS focus_sessions (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             date_ymd TEXT NOT NULL,
             matter_code TEXT NOT NULL DEFAULT '',
             node_code TEXT NOT NULL DEFAULT '',
             title TEXT NOT NULL,
             minutes INTEGER NOT NULL,
             completed_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_focus_date ON focus_sessions(date_ymd DESC);

         CREATE TABLE IF NOT EXISTS journal_notes (
             kind TEXT NOT NULL,
             date_key TEXT NOT NULL,
             mood TEXT NOT NULL DEFAULT '从容',
             note_text TEXT NOT NULL DEFAULT '',
             updated_at TEXT NOT NULL,
             PRIMARY KEY (kind, date_key)
         );

         CREATE TABLE IF NOT EXISTS dossier_roots (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             label TEXT NOT NULL,
             root_path TEXT NOT NULL UNIQUE,
             kind TEXT NOT NULL DEFAULT 'registered',
             default_matter_code TEXT NOT NULL DEFAULT '',
             enabled INTEGER NOT NULL DEFAULT 1,
             last_scanned_at TEXT NOT NULL DEFAULT ''
         );

         CREATE TABLE IF NOT EXISTS dossier_entries (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             source_kind TEXT NOT NULL,
             pepin_file_id INTEGER,
             root_id INTEGER,
             full_path TEXT NOT NULL UNIQUE,
             parent_rel_dir TEXT NOT NULL DEFAULT '',
             original_name TEXT NOT NULL,
             ext TEXT NOT NULL DEFAULT '',
             size_bytes INTEGER NOT NULL DEFAULT 0,
             file_mtime TEXT NOT NULL DEFAULT '',
             sha256 TEXT NOT NULL DEFAULT '',
             matter_code TEXT NOT NULL DEFAULT '',
             secondary_matters TEXT NOT NULL DEFAULT '',
             stage_folder TEXT NOT NULL DEFAULT '03 证据材料',
             party_role TEXT NOT NULL DEFAULT '',
             evidence_no TEXT NOT NULL DEFAULT '',
             evidence_sort_num INTEGER NOT NULL DEFAULT 999999,
             doc_reference_no TEXT NOT NULL DEFAULT '',
             form_tags TEXT NOT NULL DEFAULT '',
             doc_date TEXT NOT NULL DEFAULT '',
             starred INTEGER NOT NULL DEFAULT 0,
             notes TEXT NOT NULL DEFAULT '',
             path_online INTEGER NOT NULL DEFAULT 1,
             updated_at TEXT NOT NULL,
             pin_label TEXT NOT NULL DEFAULT '',
             family_key TEXT NOT NULL DEFAULT '',
             version_label TEXT NOT NULL DEFAULT '',
             family_detached INTEGER NOT NULL DEFAULT 0,
             lang_variant TEXT NOT NULL DEFAULT '',
             audience_scope TEXT NOT NULL DEFAULT 'official',
             counterpart_key TEXT NOT NULL DEFAULT '',
             translation_status TEXT NOT NULL DEFAULT ''
         );
         CREATE INDEX IF NOT EXISTS idx_dossier_matter ON dossier_entries(matter_code, stage_folder, evidence_sort_num);
         CREATE INDEX IF NOT EXISTS idx_dossier_sha ON dossier_entries(sha256);

         CREATE TABLE IF NOT EXISTS organizer_rules (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL,
             watched_folder TEXT NOT NULL DEFAULT '',
             enabled INTEGER NOT NULL DEFAULT 1,
             match_mode TEXT NOT NULL DEFAULT 'all',
             conditions_json TEXT NOT NULL DEFAULT '[]',
             actions_json TEXT NOT NULL DEFAULT '{}',
             priority INTEGER NOT NULL DEFAULT 100,
             created_at TEXT NOT NULL,
             updated_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS dossier_sync_targets (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL,
             matter_code TEXT NOT NULL DEFAULT '',
             target_role TEXT NOT NULL DEFAULT 'firm_share',
             source_root_path TEXT NOT NULL DEFAULT '',
             target_root_path TEXT NOT NULL,
             filter_json TEXT NOT NULL DEFAULT '{}',
             preserve_stage_subdirs INTEGER NOT NULL DEFAULT 1,
             enabled INTEGER NOT NULL DEFAULT 1,
             last_synced_at TEXT NOT NULL DEFAULT '',
             created_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS organizer_operations (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             batch_id TEXT NOT NULL,
             op_kind TEXT NOT NULL,
             rule_name TEXT NOT NULL DEFAULT '',
             source_path TEXT NOT NULL,
             target_path TEXT NOT NULL,
             backup_path TEXT NOT NULL DEFAULT '',
             entry_id INTEGER,
             prev_name TEXT NOT NULL DEFAULT '',
             sha256 TEXT NOT NULL DEFAULT '',
             matter_code TEXT NOT NULL DEFAULT '',
             undone INTEGER NOT NULL DEFAULT 0,
             created_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_org_ops_batch ON organizer_operations(batch_id);

         CREATE TABLE IF NOT EXISTS dossier_collections (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL,
             kind TEXT NOT NULL DEFAULT 'submission',
             matter_code TEXT NOT NULL DEFAULT '',
             note TEXT NOT NULL DEFAULT '',
             created_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS dossier_collection_items (
             collection_id INTEGER NOT NULL,
             entry_id INTEGER NOT NULL,
             snapshot_name TEXT NOT NULL,
             snapshot_path TEXT NOT NULL,
             snapshot_sha256 TEXT NOT NULL DEFAULT '',
             party_role TEXT NOT NULL DEFAULT '',
             evidence_no TEXT NOT NULL DEFAULT '',
             sort_order INTEGER NOT NULL DEFAULT 0,
             added_at TEXT NOT NULL,
             PRIMARY KEY (collection_id, entry_id)
         );

         CREATE TABLE IF NOT EXISTS dossier_saved_views (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL,
             query_json TEXT NOT NULL,
             created_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS pocket_operations (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             batch_id TEXT NOT NULL,
             action_mode TEXT NOT NULL,
             original_path TEXT NOT NULL,
             final_path TEXT NOT NULL,
             sha256 TEXT NOT NULL DEFAULT '',
             matter_code TEXT NOT NULL DEFAULT '',
             stage_folder TEXT NOT NULL DEFAULT '',
             evidence_quote TEXT NOT NULL DEFAULT '',
             created_event_id INTEGER,
             undone INTEGER NOT NULL DEFAULT 0,
             created_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_pocket_batch ON pocket_operations(batch_id);

         CREATE TABLE IF NOT EXISTS quick_todos (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             title TEXT NOT NULL,
             matter_code TEXT NOT NULL DEFAULT '',
             due_date TEXT NOT NULL DEFAULT '',
             done INTEGER NOT NULL DEFAULT 0,
             created_at TEXT NOT NULL,
             completed_at TEXT NOT NULL DEFAULT ''
         );
         CREATE INDEX IF NOT EXISTS idx_quick_todos_done ON quick_todos(done, id DESC);

         CREATE TABLE IF NOT EXISTS matter_profiles (
             matter_code TEXT PRIMARY KEY,
             procedure_track TEXT NOT NULL DEFAULT 'civil_litigation',
             sub_track TEXT NOT NULL DEFAULT '',
             instance_level TEXT NOT NULL DEFAULT '一审',
             current_phase_key TEXT NOT NULL DEFAULT '',
             our_role TEXT NOT NULL DEFAULT '',
             our_entities TEXT NOT NULL DEFAULT '',
             opponent_entities TEXT NOT NULL DEFAULT '',
             third_party_entities TEXT NOT NULL DEFAULT '',
             is_foreign_related INTEGER NOT NULL DEFAULT 0,
             has_foreign_no_domicile INTEGER NOT NULL DEFAULT 0,
             poa_status TEXT NOT NULL DEFAULT '',
             patent_type TEXT NOT NULL DEFAULT '',
             patent_title TEXT NOT NULL DEFAULT '',
             priority_or_filing_date TEXT NOT NULL DEFAULT '',
             challenged_claims TEXT NOT NULL DEFAULT '',
             accused_product TEXT NOT NULL DEFAULT '',
             claim_amount_wan REAL NOT NULL DEFAULT 0,
             reasonable_expenses_wan REAL NOT NULL DEFAULT 0,
             decision_or_ruling_no TEXT NOT NULL DEFAULT '',
             decision_outcome TEXT NOT NULL DEFAULT '',
             stay_status TEXT NOT NULL DEFAULT '',
             presiding_judge TEXT NOT NULL DEFAULT '',
             panel_members TEXT NOT NULL DEFAULT '',
             clerk_name TEXT NOT NULL DEFAULT '',
             clerk_contact TEXT NOT NULL DEFAULT '',
             filing_date TEXT NOT NULL DEFAULT '',
             statutory_trial_limit_date TEXT NOT NULL DEFAULT '',
             updated_at TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS workspace_saved_views (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             scope TEXT NOT NULL,
             name TEXT NOT NULL,
             state_json TEXT NOT NULL,
             pinned INTEGER NOT NULL DEFAULT 0,
             created_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_saved_views_scope ON workspace_saved_views(scope, id ASC);

         CREATE TABLE IF NOT EXISTS node_dependencies (
             from_node_code TEXT NOT NULL,
             to_node_code TEXT NOT NULL,
             kind TEXT NOT NULL DEFAULT 'finish_to_start',
             created_at TEXT NOT NULL,
             PRIMARY KEY (from_node_code, to_node_code)
         );

         CREATE TABLE IF NOT EXISTS node_dossier_links (
             node_code TEXT NOT NULL,
             dossier_entry_id INTEGER NOT NULL,
             role TEXT NOT NULL DEFAULT 'source',
             note TEXT NOT NULL DEFAULT '',
             created_at TEXT NOT NULL,
             PRIMARY KEY (node_code, dossier_entry_id)
         );
         CREATE INDEX IF NOT EXISTS idx_node_dossier_node ON node_dossier_links(node_code);
         CREATE INDEX IF NOT EXISTS idx_node_dossier_entry ON node_dossier_links(dossier_entry_id);

         CREATE TABLE IF NOT EXISTS dossier_sync_changes (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             root_id INTEGER NOT NULL,
             sync_key TEXT NOT NULL DEFAULT '',
             rel_path TEXT NOT NULL,
             file_name TEXT NOT NULL,
             change_kind TEXT NOT NULL,
             matter_code TEXT NOT NULL DEFAULT '',
             size_bytes INTEGER NOT NULL DEFAULT 0,
             old_sha256 TEXT NOT NULL DEFAULT '',
             new_sha256 TEXT NOT NULL DEFAULT '',
             detail TEXT NOT NULL DEFAULT '',
             acknowledged INTEGER NOT NULL DEFAULT 0,
             detected_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_sync_changes_ack ON dossier_sync_changes(acknowledged, id DESC);
         CREATE INDEX IF NOT EXISTS idx_sync_changes_root ON dossier_sync_changes(root_id, rel_path);
        ",
    )?;

    for (col, def) in [
        ("sync_key", "TEXT NOT NULL DEFAULT ''"),
        ("cloud_provider", "TEXT NOT NULL DEFAULT ''"),
        ("last_sync_summary_json", "TEXT NOT NULL DEFAULT ''"),
    ] {
        ensure_wb_column(&conn, "dossier_roots", col, def)?;
    }

    for (col, def) in [
        ("evidence_content", "TEXT NOT NULL DEFAULT ''"),
        ("proof_purpose", "TEXT NOT NULL DEFAULT ''"),
        ("source_label", "TEXT NOT NULL DEFAULT '原件'"),
        ("page_count", "INTEGER NOT NULL DEFAULT 1"),
        ("page_range", "TEXT NOT NULL DEFAULT ''"),
    ] {
        ensure_wb_column(&conn, "dossier_collection_items", col, def)?;
    }

    ensure_wb_column(&conn, "pocket_operations", "created_event_id", "INTEGER")?;

    // Idempotent column migration for existing casy_workbench.db files
    {
        let mut info_stmt = conn.prepare("PRAGMA table_info(dossier_entries)")?;
        let existing_cols: HashSet<String> = info_stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .collect();
        for (col, ddl) in [
            (
                "pin_label",
                "ALTER TABLE dossier_entries ADD COLUMN pin_label TEXT NOT NULL DEFAULT ''",
            ),
            (
                "family_key",
                "ALTER TABLE dossier_entries ADD COLUMN family_key TEXT NOT NULL DEFAULT ''",
            ),
            (
                "version_label",
                "ALTER TABLE dossier_entries ADD COLUMN version_label TEXT NOT NULL DEFAULT ''",
            ),
            (
                "family_detached",
                "ALTER TABLE dossier_entries ADD COLUMN family_detached INTEGER NOT NULL DEFAULT 0",
            ),
            (
                "lang_variant",
                "ALTER TABLE dossier_entries ADD COLUMN lang_variant TEXT NOT NULL DEFAULT ''",
            ),
            (
                "audience_scope",
                "ALTER TABLE dossier_entries ADD COLUMN audience_scope TEXT NOT NULL DEFAULT 'official'",
            ),
            (
                "counterpart_key",
                "ALTER TABLE dossier_entries ADD COLUMN counterpart_key TEXT NOT NULL DEFAULT ''",
            ),
            (
                "translation_status",
                "ALTER TABLE dossier_entries ADD COLUMN translation_status TEXT NOT NULL DEFAULT ''",
            ),
        ] {
            if !existing_cols.contains(col) {
                conn.execute(ddl, [])?;
            }
        }
    }

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_dossier_root_dir ON dossier_entries(root_id, parent_rel_dir);
         CREATE INDEX IF NOT EXISTS idx_dossier_pin ON dossier_entries(pin_label);
         CREATE INDEX IF NOT EXISTS idx_dossier_starred ON dossier_entries(starred);
         CREATE INDEX IF NOT EXISTS idx_dossier_family ON dossier_entries(family_key);
         CREATE INDEX IF NOT EXISTS idx_dossier_online ON dossier_entries(path_online);
         CREATE INDEX IF NOT EXISTS idx_dossier_counterpart ON dossier_entries(counterpart_key);
         CREATE INDEX IF NOT EXISTS idx_dossier_lang ON dossier_entries(lang_variant, translation_status);",
    )?;

    let rules_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM organizer_rules", [], |r| r.get(0))
        .unwrap_or(0);
    if rules_count == 0 {
        let now = now_iso();
        let builtins = [
            (
                "官方受理与裁判文书自动归入01目录",
                "all",
                r#"[{"field":"name_regex","value":"传票|通知书|裁定书|判决书|决定书|受理"}]"#,
                r#"{"actionMode":"move","stageFolder":"01 官方文书","namingStyle":"legal_standard","audienceScope":"official"}"#,
                10i64,
            ),
            (
                "英文客户汇报与意见自动标EN客户版",
                "all",
                r#"[{"field":"name_regex","value":"(?i)(^|[_\\-\\s])(EN|English|Client|Report|Brief|Memo)([_\\-\\s\\.]|$)|英文"}]"#,
                r#"{"actionMode":"tag_only","langVariant":"EN","audienceScope":"client","stageFolder":"02 代理文书"}"#,
                20i64,
            ),
            (
                "已签章扫描定稿自动打标定稿提交",
                "all",
                r#"[{"field":"ext_in","value":"pdf"},{"field":"name_regex","value":"(?i)签章|已签署|Executed|Signed|提交定稿"}]"#,
                r#"{"actionMode":"tag_only","pinLabel":"定稿提交","audienceScope":"official"}"#,
                30i64,
            ),
        ];
        for (name, match_mode, cond_json, act_json, prio) in builtins {
            conn.execute(
                "INSERT INTO organizer_rules (
                    name, watched_folder, enabled, match_mode, conditions_json, actions_json,
                    priority, created_at, updated_at
                 ) VALUES (?1, '', 1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![name, match_mode, cond_json, act_json, prio, now],
            )?;
        }
    }

    Ok(conn)
}

pub fn list_daily_pins(wb: &Connection, date_ymd: &str) -> Result<Vec<String>> {
    let mut stmt = wb.prepare(
        "SELECT node_code FROM daily_pins WHERE date_ymd = ?1 ORDER BY pinned_at ASC",
    )?;
    let rows = stmt
        .query_map(params![date_ymd], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(rows)
}

pub fn toggle_daily_pin(
    wb: &Connection,
    pepin: &Connection,
    date_ymd: &str,
    node_code: &str,
) -> Result<Vec<String>> {
    let exists: Option<String> = wb
        .query_row(
            "SELECT node_code FROM daily_pins WHERE date_ymd = ?1 AND node_code = ?2",
            params![date_ymd, node_code],
            |r| r.get(0),
        )
        .optional()?;

    if exists.is_some() {
        wb.execute(
            "DELETE FROM daily_pins WHERE date_ymd = ?1 AND node_code = ?2",
            params![date_ymd, node_code],
        )?;
        return list_daily_pins(wb, date_ymd);
    }

    // Count only pinned items that are NOT already completed/cancelled
    let current = list_daily_pins(wb, date_ymd)?;
    let mut open_pin_count = 0usize;
    for code in &current {
        let st: Option<String> = pepin
            .query_row(
                "SELECT status FROM nodes WHERE node_code = ?1",
                params![code],
                |r| r.get(0),
            )
            .optional()?;
        let closed = matches!(st.as_deref(), Some("已完成") | Some("已取消"));
        if !closed {
            open_pin_count += 1;
        }
    }

    if open_pin_count >= 3 {
        return Err(anyhow!(
            "今日重点最多保留 3 件事（做完再加，不做堆积）"
        ));
    }

    wb.execute(
        "INSERT INTO daily_pins (date_ymd, node_code, pinned_at) VALUES (?1, ?2, ?3)",
        params![date_ymd, node_code, now_iso()],
    )?;
    list_daily_pins(wb, date_ymd)
}

pub fn auto_recommend_top3(
    wb: &Connection,
    pepin: &Connection,
    today: NaiveDate,
) -> Result<Vec<String>> {
    let date_ymd = today.format("%Y-%m-%d").to_string();
    let current = list_daily_pins(wb, &date_ymd)?;
    let open_nodes = crate::db::list_nodes(pepin, today, None, None, None, true, false, None)?;

    let mut open_pins: Vec<String> = current
        .into_iter()
        .filter(|code| open_nodes.iter().any(|n| &n.node_code == code))
        .collect();

    if open_pins.len() >= 3 {
        return Ok(open_pins);
    }

    let mut candidates: Vec<_> = open_nodes
        .into_iter()
        .filter(|n| {
            n.status != "待客户确认"
                && n.status != "待通知"
                && !open_pins.contains(&n.node_code)
        })
        .collect();

    candidates.sort_by(|a, b| {
        let urgent_a = a.days_remaining.unwrap_or(9999);
        let urgent_b = b.days_remaining.unwrap_or(9999);
        urgent_a.cmp(&urgent_b).then_with(|| a.node_code.cmp(&b.node_code))
    });

    for cand in candidates {
        if open_pins.len() >= 3 {
            break;
        }
        wb.execute(
            "INSERT OR IGNORE INTO daily_pins (date_ymd, node_code, pinned_at) VALUES (?1, ?2, ?3)",
            params![date_ymd, cand.node_code, now_iso()],
        )?;
        open_pins.push(cand.node_code);
    }

    list_daily_pins(wb, &date_ymd)
}

pub fn record_focus_session(
    wb: &Connection,
    pepin: &Connection,
    today: NaiveDate,
    input: RecordFocusInput,
) -> Result<FocusSession> {
    if input.minutes <= 0 {
        return Err(anyhow!("专注时长必须大于 0 分钟"));
    }
    let date_ymd = input
        .date_ymd
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| today.format("%Y-%m-%d").to_string());
    let now = now_iso();
    let title = if input.title.trim().is_empty() {
        "案卷研判与文书推进".to_string()
    } else {
        input.title.trim().to_string()
    };

    wb.execute(
        "INSERT INTO focus_sessions (date_ymd, matter_code, node_code, title, minutes, completed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            date_ymd,
            input.matter_code.trim(),
            input.node_code.trim(),
            title,
            input.minutes,
            now
        ],
    )?;
    let id = wb.last_insert_rowid();

    // If tied to a real Pepin matter, log a low-noise process event so progress never gets lost
    if !input.matter_code.trim().is_empty() {
        let _ = create_event(
            pepin,
            today,
            CreateEventInput {
                matter_code: input.matter_code.trim().to_string(),
                event_date: Some(date_ymd.clone()),
                category: Some("专注研判".into()),
                title: format!("沉浸专注 {} 分钟 · {}", input.minutes, title),
                detail: if input.node_code.trim().is_empty() {
                    Some("由 Casy 专注空间自动记入".into())
                } else {
                    Some(format!("关联节点：{}", input.node_code.trim()))
                },
                source_channel: Some("casy-focus".into()),
                importance: Some("normal".into()),
                ..Default::default()
            },
        );
    }

    Ok(FocusSession {
        id,
        date_ymd,
        matter_code: input.matter_code,
        node_code: input.node_code,
        title,
        minutes: input.minutes,
        completed_at: now,
    })
}

pub fn save_journal_note(
    wb: &Connection,
    kind: &str,
    date_key: &str,
    mood: &str,
    note_text: &str,
) -> Result<JournalNote> {
    let now = now_iso();
    wb.execute(
        "INSERT INTO journal_notes (kind, date_key, mood, note_text, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(kind, date_key) DO UPDATE SET
            mood = excluded.mood,
            note_text = excluded.note_text,
            updated_at = excluded.updated_at",
        params![kind, date_key, mood, note_text, now],
    )?;
    Ok(JournalNote {
        kind: kind.to_string(),
        date_key: date_key.to_string(),
        mood: mood.to_string(),
        note_text: note_text.to_string(),
        updated_at: now,
    })
}

pub fn load_journal_note(wb: &Connection, kind: &str, date_key: &str) -> Result<Option<JournalNote>> {
    wb.query_row(
        "SELECT kind, date_key, mood, note_text, updated_at FROM journal_notes WHERE kind = ?1 AND date_key = ?2",
        params![kind, date_key],
        |r| {
            Ok(JournalNote {
                kind: r.get(0)?,
                date_key: r.get(1)?,
                mood: r.get(2)?,
                note_text: r.get(3)?,
                updated_at: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

pub fn compute_footprint_28d(
    wb: &Connection,
    pepin: &Connection,
    end_date: NaiveDate,
) -> Result<Vec<DayEffortCell>> {
    let start_date = end_date - Duration::days(27);
    let start_str = start_date.format("%Y-%m-%d").to_string();
    let end_str = end_date.format("%Y-%m-%d").to_string();

    let mut nodes_by_day: HashMap<String, i64> = HashMap::new();
    {
        let mut s = pepin.prepare(
            "SELECT substr(updated_at, 1, 10) AS d, COUNT(*)
             FROM nodes
             WHERE status = '已完成' AND substr(updated_at, 1, 10) >= ?1 AND substr(updated_at, 1, 10) <= ?2
             GROUP BY d",
        )?;
        for r in s.query_map(params![start_str, end_str], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })? {
            let (d, c) = r?;
            nodes_by_day.insert(d, c);
        }
    }

    let mut events_by_day: HashMap<String, i64> = HashMap::new();
    {
        let mut s = pepin.prepare(
            "SELECT event_date, COUNT(*) FROM process_events
             WHERE event_date >= ?1 AND event_date <= ?2
             GROUP BY event_date",
        )?;
        for r in s.query_map(params![start_str, end_str], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })? {
            let (d, c) = r?;
            events_by_day.insert(d, c);
        }
    }

    let mut files_by_day: HashMap<String, i64> = HashMap::new();
    {
        let mut s = pepin.prepare(
            "SELECT substr(created_at, 1, 10) AS d, COUNT(*)
             FROM matter_files
             WHERE substr(created_at, 1, 10) >= ?1 AND substr(created_at, 1, 10) <= ?2
             GROUP BY d",
        )?;
        for r in s.query_map(params![start_str, end_str], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })? {
            let (d, c) = r?;
            files_by_day.insert(d, c);
        }
    }

    let mut focus_by_day: HashMap<String, i64> = HashMap::new();
    {
        let mut s = wb.prepare(
            "SELECT date_ymd, COALESCE(SUM(minutes), 0)
             FROM focus_sessions
             WHERE date_ymd >= ?1 AND date_ymd <= ?2
             GROUP BY date_ymd",
        )?;
        for r in s.query_map(params![start_str, end_str], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })? {
            let (d, m) = r?;
            focus_by_day.insert(d, m);
        }
    }

    let mut cells = Vec::with_capacity(28);
    for i in 0..28 {
        let d = start_date + Duration::days(i);
        let key = d.format("%Y-%m-%d").to_string();
        let nodes_done = *nodes_by_day.get(&key).unwrap_or(&0);
        let focus_minutes = *focus_by_day.get(&key).unwrap_or(&0);
        let events_count = *events_by_day.get(&key).unwrap_or(&0);
        let files_count = *files_by_day.get(&key).unwrap_or(&0);

        let points = nodes_done * 3 + events_count + files_count + (focus_minutes / 20);
        let score_level = if points <= 0 {
            0
        } else if points <= 2 {
            1
        } else if points <= 5 {
            2
        } else if points <= 10 {
            3
        } else {
            4
        };
        cells.push(DayEffortCell {
            date: key,
            nodes_done,
            focus_minutes,
            events_count,
            files_count,
            score_level,
        });
    }
    Ok(cells)
}

fn map_quick_todo(r: &rusqlite::Row<'_>) -> rusqlite::Result<QuickTodo> {
    Ok(QuickTodo {
        id: r.get(0)?,
        title: r.get(1)?,
        matter_code: r.get(2)?,
        due_date: r.get(3)?,
        done: r.get::<_, i64>(4)? != 0,
        created_at: r.get(5)?,
        completed_at: r.get(6)?,
    })
}

pub fn list_quick_todos(wb: &Connection, include_done: bool) -> Result<Vec<QuickTodo>> {
    let sql = if include_done {
        "SELECT id, title, matter_code, due_date, done, created_at, completed_at
         FROM quick_todos ORDER BY done ASC, id DESC LIMIT 120"
    } else {
        "SELECT id, title, matter_code, due_date, done, created_at, completed_at
         FROM quick_todos WHERE done = 0 ORDER BY id DESC LIMIT 120"
    };
    let mut stmt = wb.prepare(sql)?;
    let rows = stmt
        .query_map([], map_quick_todo)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn create_quick_todo(
    wb: &Connection,
    title: &str,
    matter_code: &str,
    due_date: &str,
) -> Result<QuickTodo> {
    let clean = title.trim();
    if clean.is_empty() {
        return Err(anyhow!("随手待办标题不能为空"));
    }
    let now = now_iso();
    wb.execute(
        "INSERT INTO quick_todos (title, matter_code, due_date, done, created_at, completed_at)
         VALUES (?1, ?2, ?3, 0, ?4, '')",
        params![clean, matter_code.trim(), due_date.trim(), now],
    )?;
    let id = wb.last_insert_rowid();
    wb.query_row(
        "SELECT id, title, matter_code, due_date, done, created_at, completed_at
         FROM quick_todos WHERE id = ?1",
        params![id],
        map_quick_todo,
    )
    .map_err(Into::into)
}

pub fn toggle_quick_todo(wb: &Connection, id: i64, done: bool) -> Result<QuickTodo> {
    let completed_at = if done { now_iso() } else { String::new() };
    let changed = wb.execute(
        "UPDATE quick_todos SET done = ?1, completed_at = ?2 WHERE id = ?3",
        params![if done { 1 } else { 0 }, completed_at, id],
    )?;
    if changed == 0 {
        return Err(anyhow!("未找到随手待办 #{id}"));
    }
    wb.query_row(
        "SELECT id, title, matter_code, due_date, done, created_at, completed_at
         FROM quick_todos WHERE id = ?1",
        params![id],
        map_quick_todo,
    )
    .map_err(Into::into)
}

pub fn delete_quick_todo(wb: &Connection, id: i64) -> Result<bool> {
    let changed = wb.execute("DELETE FROM quick_todos WHERE id = ?1", params![id])?;
    Ok(changed > 0)
}

pub fn update_quick_todo(
    wb: &Connection,
    id: i64,
    title: Option<&str>,
    matter_code: Option<&str>,
    due_date: Option<&str>,
) -> Result<QuickTodo> {
    let existing = wb
        .query_row(
            "SELECT id, title, matter_code, due_date, done, created_at, completed_at
             FROM quick_todos WHERE id = ?1",
            params![id],
            map_quick_todo,
        )
        .optional()?
        .ok_or_else(|| anyhow!("未找到随手待办 #{id}"))?;

    let next_title = match title {
        Some(t) => {
            let clean = t.trim();
            if clean.is_empty() {
                return Err(anyhow!("随手待办标题不能为空"));
            }
            clean.to_string()
        }
        None => existing.title,
    };
    let next_matter = match matter_code {
        Some(mc) => mc.trim().to_string(),
        None => existing.matter_code,
    };
    let next_due = match due_date {
        Some(dd) => dd.trim().to_string(),
        None => existing.due_date,
    };

    wb.execute(
        "UPDATE quick_todos SET title = ?1, matter_code = ?2, due_date = ?3 WHERE id = ?4",
        params![next_title, next_matter, next_due, id],
    )?;

    wb.query_row(
        "SELECT id, title, matter_code, due_date, done, created_at, completed_at
         FROM quick_todos WHERE id = ?1",
        params![id],
        map_quick_todo,
    )
    .map_err(Into::into)
}

pub fn get_today_rhythm(
    wb: &Connection,
    pepin: &Connection,
    today: NaiveDate,
) -> Result<TodayRhythm> {
    let date_ymd = today.format("%Y-%m-%d").to_string();
    let pinned_node_codes = list_daily_pins(wb, &date_ymd)?;

    let mut stmt = wb.prepare(
        "SELECT id, date_ymd, matter_code, node_code, title, minutes, completed_at
         FROM focus_sessions WHERE date_ymd = ?1 ORDER BY id DESC",
    )?;
    let focus_sessions_today = stmt
        .query_map(params![date_ymd], |r| {
            Ok(FocusSession {
                id: r.get(0)?,
                date_ymd: r.get(1)?,
                matter_code: r.get(2)?,
                node_code: r.get(3)?,
                title: r.get(4)?,
                minutes: r.get(5)?,
                completed_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let focus_minutes_today: i64 = focus_sessions_today.iter().map(|s| s.minutes).sum();
    let journal = load_journal_note(wb, "daily", &date_ymd)?;
    let footprint_28d = compute_footprint_28d(wb, pepin, today)?;

    let done_prefix = format!("{date_ymd}%");
    let mut todo_stmt = wb.prepare(
        "SELECT id, title, matter_code, due_date, done, created_at, completed_at
         FROM quick_todos
         WHERE done = 0 OR completed_at LIKE ?1
         ORDER BY done ASC, id DESC
         LIMIT 80",
    )?;
    let quick_todos = todo_stmt
        .query_map(params![done_prefix], map_quick_todo)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(TodayRhythm {
        date_ymd,
        pinned_node_codes,
        focus_minutes_today,
        focus_sessions_today,
        journal,
        footprint_28d,
        quick_todos,
    })
}

pub fn list_workspace_saved_views(wb: &Connection, scope: &str) -> Result<Vec<WorkspaceSavedView>> {
    let mut stmt = wb.prepare(
        "SELECT id, scope, name, state_json, pinned, created_at
         FROM workspace_saved_views
         WHERE scope = ?1
         ORDER BY pinned DESC, id ASC",
    )?;
    let rows = stmt
        .query_map(params![scope.trim()], |r| {
            Ok(WorkspaceSavedView {
                id: r.get(0)?,
                scope: r.get(1)?,
                name: r.get(2)?,
                state_json: r.get(3)?,
                pinned: r.get::<_, i64>(4)? != 0,
                created_at: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn upsert_workspace_saved_view(
    wb: &Connection,
    id: Option<i64>,
    scope: &str,
    name: &str,
    state_json: &str,
    pinned: Option<bool>,
) -> Result<WorkspaceSavedView> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err(anyhow!("保存视图名称不能为空"));
    }
    let clean_scope = if scope.trim().is_empty() { "schedule" } else { scope.trim() };
    let now = now_iso();
    let pin_i = if pinned.unwrap_or(false) { 1i64 } else { 0i64 };

    let target_id = if let Some(vid) = id {
        let changed = wb.execute(
            "UPDATE workspace_saved_views SET name = ?1, state_json = ?2, pinned = ?3 WHERE id = ?4",
            params![clean_name, state_json, pin_i, vid],
        )?;
        if changed == 0 {
            return Err(anyhow!("未找到视图 #{vid}"));
        }
        vid
    } else {
        wb.execute(
            "INSERT INTO workspace_saved_views (scope, name, state_json, pinned, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![clean_scope, clean_name, state_json, pin_i, now],
        )?;
        wb.last_insert_rowid()
    };

    wb.query_row(
        "SELECT id, scope, name, state_json, pinned, created_at
         FROM workspace_saved_views WHERE id = ?1",
        params![target_id],
        |r| {
            Ok(WorkspaceSavedView {
                id: r.get(0)?,
                scope: r.get(1)?,
                name: r.get(2)?,
                state_json: r.get(3)?,
                pinned: r.get::<_, i64>(4)? != 0,
                created_at: r.get(5)?,
            })
        },
    )
    .map_err(Into::into)
}

pub fn delete_workspace_saved_view(wb: &Connection, id: i64) -> Result<()> {
    wb.execute("DELETE FROM workspace_saved_views WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn list_node_dependencies(
    wb: &Connection,
    pepin_opt: Option<&Connection>,
    matter_code: Option<&str>,
) -> Result<Vec<NodeDependency>> {
    let mut stmt = wb.prepare(
        "SELECT from_node_code, to_node_code, kind, created_at
         FROM node_dependencies ORDER BY created_at ASC",
    )?;
    let mut deps = stmt
        .query_map([], |r| {
            Ok(NodeDependency {
                from_node_code: r.get(0)?,
                to_node_code: r.get(1)?,
                kind: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    if let (Some(pepin), Some(mc)) = (pepin_opt, matter_code.map(str::trim).filter(|s| !s.is_empty())) {
        let mut nstmt = pepin.prepare(
            "SELECT n.node_code FROM nodes n JOIN matters m ON m.id = n.matter_id WHERE m.matter_code = ?1",
        )?;
        let codes: HashSet<String> = nstmt
            .query_map(params![mc], |r| r.get(0))?
            .filter_map(|x| x.ok())
            .collect();
        deps.retain(|d| codes.contains(&d.from_node_code) || codes.contains(&d.to_node_code));
    }
    Ok(deps)
}

pub fn add_node_dependency(
    wb: &Connection,
    from_node_code: &str,
    to_node_code: &str,
) -> Result<NodeDependency> {
    let from = from_node_code.trim().to_string();
    let to = to_node_code.trim().to_string();
    if from.is_empty() || to.is_empty() {
        return Err(anyhow!("前置与后置节点编码均不能为空"));
    }
    if from == to {
        return Err(anyhow!("节点不能依赖自身"));
    }

    // DFS check: if `to` can already reach `from`, adding `from -> to` would form a cycle!
    let all = list_node_dependencies(wb, None, None)?;
    let mut adj: HashMap<String, Vec<String>> = HashMap::new();
    for d in all {
        adj.entry(d.from_node_code).or_default().push(d.to_node_code);
    }
    let mut stack = vec![to.clone()];
    let mut visited = HashSet::new();
    while let Some(cur) = stack.pop() {
        if cur == from {
            return Err(anyhow!("添加依赖 {from} -> {to} 会形成循环依赖"));
        }
        if visited.insert(cur.clone()) {
            if let Some(nexts) = adj.get(&cur) {
                for nxt in nexts {
                    stack.push(nxt.clone());
                }
            }
        }
    }

    let now = now_iso();
    wb.execute(
        "INSERT OR IGNORE INTO node_dependencies (from_node_code, to_node_code, kind, created_at)
         VALUES (?1, ?2, 'finish_to_start', ?3)",
        params![from, to, now],
    )?;
    Ok(NodeDependency {
        from_node_code: from,
        to_node_code: to,
        kind: "finish_to_start".into(),
        created_at: now,
    })
}

pub fn remove_node_dependency(wb: &Connection, from_node_code: &str, to_node_code: &str) -> Result<()> {
    wb.execute(
        "DELETE FROM node_dependencies WHERE from_node_code = ?1 AND to_node_code = ?2",
        params![from_node_code.trim(), to_node_code.trim()],
    )?;
    Ok(())
}

pub fn list_node_dossier_links(
    wb: &Connection,
    node_code: Option<&str>,
    dossier_entry_id: Option<i64>,
) -> Result<Vec<NodeDossierLinkItem>> {
    let mut stmt = wb.prepare(
        "SELECT l.node_code, l.dossier_entry_id, l.role, l.note, l.created_at,
                d.original_name, d.full_path, d.ext, d.matter_code, d.evidence_no, d.stage_folder
         FROM node_dossier_links l
         JOIN dossier_entries d ON d.id = l.dossier_entry_id
         WHERE (?1 IS NULL OR ?1 = '' OR l.node_code = ?1)
           AND (?2 IS NULL OR l.dossier_entry_id = ?2)
         ORDER BY l.created_at DESC",
    )?;
    let rows = stmt
        .query_map(
            params![node_code.map(str::trim).unwrap_or(""), dossier_entry_id],
            |r| {
                Ok(NodeDossierLinkItem {
                    node_code: r.get(0)?,
                    dossier_entry_id: r.get(1)?,
                    role: r.get(2)?,
                    note: r.get(3)?,
                    created_at: r.get(4)?,
                    original_name: r.get(5)?,
                    full_path: r.get(6)?,
                    ext: r.get(7)?,
                    matter_code: r.get(8)?,
                    evidence_no: r.get(9)?,
                    stage_folder: r.get(10)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn add_node_dossier_link(
    wb: &Connection,
    node_code: &str,
    dossier_entry_id: i64,
    role: Option<&str>,
    note: Option<&str>,
) -> Result<NodeDossierLinkItem> {
    let clean_code = node_code.trim();
    if clean_code.is_empty() {
        return Err(anyhow!("节点编码不能为空"));
    }
    let now = now_iso();
    let role_str = role
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("source");
    let note_str = note.map(str::trim).unwrap_or("");
    wb.execute(
        "INSERT INTO node_dossier_links (node_code, dossier_entry_id, role, note, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(node_code, dossier_entry_id) DO UPDATE SET
           role = excluded.role,
           note = excluded.note",
        params![clean_code, dossier_entry_id, role_str, note_str, now],
    )?;
    list_node_dossier_links(wb, Some(clean_code), Some(dossier_entry_id))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("关联案卷文件不存在 #{dossier_entry_id}"))
}

pub fn remove_node_dossier_link(
    wb: &Connection,
    node_code: &str,
    dossier_entry_id: i64,
) -> Result<()> {
    wb.execute(
        "DELETE FROM node_dossier_links WHERE node_code = ?1 AND dossier_entry_id = ?2",
        params![node_code.trim(), dossier_entry_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use crate::db::create_node;
    use crate::models::CreateNodeInput;
    use tempfile::NamedTempFile;

    #[test]
    fn test_top3_pin_limit_and_focus_session() {
        let (_ptmp, pepin) = setup_test_db();
        let wtmp = NamedTempFile::new().unwrap();
        let wb = open_workbench_conn(wtmp.path()).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let today_str = "2026-12-02";

        for i in 1..=4 {
            create_node(
                &pepin,
                today,
                CreateNodeInput {
                    matter_code: "T-01".into(),
                    title: format!("待办任务 {i}"),
                    due_date: Some(format!("2026-12-0{}", i + 2)),
                    ..Default::default()
                },
            )
            .unwrap();
        }

        toggle_daily_pin(&wb, &pepin, today_str, "T-01-01").unwrap();
        toggle_daily_pin(&wb, &pepin, today_str, "T-01-02").unwrap();
        let pins = toggle_daily_pin(&wb, &pepin, today_str, "T-01-03").unwrap();
        assert_eq!(pins.len(), 3);

        // 4th uncompleted pin must be rejected with "最多保留 3 件事"
        let err = toggle_daily_pin(&wb, &pepin, today_str, "T-01-04").unwrap_err();
        assert!(err.to_string().contains("最多保留 3 件事"));

        // Recording a focus session updates today's minutes and logs event in pepin.db
        let fs = record_focus_session(
            &wb,
            &pepin,
            today,
            RecordFocusInput {
                matter_code: "T-01".into(),
                node_code: "T-01-01".into(),
                title: "研判对比文件".into(),
                minutes: 25,
                date_ymd: Some(today_str.into()),
            },
        )
        .unwrap();
        assert_eq!(fs.minutes, 25);

        let rhythm = get_today_rhythm(&wb, &pepin, today).unwrap();
        assert_eq!(rhythm.focus_minutes_today, 25);
        assert_eq!(rhythm.footprint_28d.len(), 28);
        assert_eq!(rhythm.footprint_28d.last().unwrap().focus_minutes, 25);
        assert!(rhythm.footprint_28d.last().unwrap().events_count >= 1);
    }

    #[test]
    fn test_quick_todos_lifecycle() {
        let (_ptmp, pepin) = setup_test_db();
        let wtmp = NamedTempFile::new().unwrap();
        let wb = open_workbench_conn(wtmp.path()).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();

        let t1 = create_quick_todo(&wb, "下午给王总回电话", "T-01", "2026-12-03").unwrap();
        assert!(!t1.done);
        assert_eq!(t1.matter_code, "T-01");

        let active = list_quick_todos(&wb, false).unwrap();
        assert_eq!(active.len(), 1);

        let toggled = toggle_quick_todo(&wb, t1.id, true).unwrap();
        assert!(toggled.done);
        assert!(!toggled.completed_at.is_empty());

        let active_after = list_quick_todos(&wb, false).unwrap();
        assert_eq!(active_after.len(), 0);

        let all_items = list_quick_todos(&wb, true).unwrap();
        assert_eq!(all_items.len(), 1);

        // Today rhythm includes open + today's completed quick todos
        let _rhythm = get_today_rhythm(&wb, &pepin, today).unwrap();
        assert!(delete_quick_todo(&wb, t1.id).unwrap());
        assert_eq!(list_quick_todos(&wb, true).unwrap().len(), 0);
    }

    #[test]
    fn test_update_quick_todo_partial_and_validation() {
        let wtmp = NamedTempFile::new().unwrap();
        let wb = open_workbench_conn(wtmp.path()).unwrap();

        let created = create_quick_todo(&wb, "初版随手待办", "P-101", "2026-12-06").unwrap();

        // Partial update: only title
        let u1 = update_quick_todo(&wb, created.id, Some("  修订后待办标题  "), None, None).unwrap();
        assert_eq!(u1.title, "修订后待办标题");
        assert_eq!(u1.matter_code, "P-101");
        assert_eq!(u1.due_date, "2026-12-06");

        // Partial update: matter_code and due_date
        let u2 = update_quick_todo(&wb, created.id, None, Some("L-2"), Some("2026-12-10")).unwrap();
        assert_eq!(u2.title, "修订后待办标题");
        assert_eq!(u2.matter_code, "L-2");
        assert_eq!(u2.due_date, "2026-12-10");

        // Empty title must be rejected
        let blank_err = update_quick_todo(&wb, created.id, Some("   "), None, None).unwrap_err();
        assert!(blank_err.to_string().contains("不能为空"));

        // Non-existent id must return an error
        let missing_err = update_quick_todo(&wb, 999_999, Some("x"), None, None).unwrap_err();
        assert!(missing_err.to_string().contains("未找到"));
    }

    #[test]
    fn test_saved_views_dependencies_cycle_and_node_dossier_links() {
        let (_ptmp, _pepin) = setup_test_db();
        let wtmp = NamedTempFile::new().unwrap();
        let wb = open_workbench_conn(wtmp.path()).unwrap();

        // 1. Workspace Saved Views CRUD
        let v1 = upsert_workspace_saved_view(
            &wb,
            None,
            "schedule",
            "14日法定绝限",
            r#"{"timeWindow":"14d"}"#,
            Some(true),
        )
        .unwrap();
        assert!(v1.pinned);
        let views = list_workspace_saved_views(&wb, "schedule").unwrap();
        assert_eq!(views.len(), 1);
        delete_workspace_saved_view(&wb, v1.id).unwrap();
        assert!(list_workspace_saved_views(&wb, "schedule").unwrap().is_empty());

        // 2. Node dependencies with DFS cycle guard
        add_node_dependency(&wb, "T-01-01", "T-01-02").unwrap();
        add_node_dependency(&wb, "T-01-02", "T-01-03").unwrap();
        let cycle_err = add_node_dependency(&wb, "T-01-03", "T-01-01").unwrap_err();
        assert!(cycle_err.to_string().contains("循环依赖"));
        assert_eq!(list_node_dependencies(&wb, None, None).unwrap().len(), 2);
        remove_node_dependency(&wb, "T-01-01", "T-01-02").unwrap();
        assert_eq!(list_node_dependencies(&wb, None, None).unwrap().len(), 1);

        // 3. Node <-> Dossier links
        wb.execute(
            "INSERT INTO dossier_entries (
                source_kind, full_path, original_name, ext, matter_code, stage_folder,
                evidence_no, updated_at
             ) VALUES ('root', '/tmp/ev1.pdf', '证据1_检测报告.pdf', 'pdf', 'T-01', '03 证据材料', '证据1', '2026-12-06')",
            [],
        )
        .unwrap();
        let eid = wb.last_insert_rowid();
        let link = add_node_dossier_link(&wb, "T-01-01", eid, Some("delivery"), Some("定稿附件")).unwrap();
        assert_eq!(link.original_name, "证据1_检测报告.pdf");
        assert_eq!(list_node_dossier_links(&wb, Some("T-01-01"), None).unwrap().len(), 1);
        remove_node_dossier_link(&wb, "T-01-01", eid).unwrap();
        assert!(list_node_dossier_links(&wb, Some("T-01-01"), None).unwrap().is_empty());
    }
}
