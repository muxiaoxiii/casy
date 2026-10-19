use rusqlite::{params, Connection};

/// 当前 Schema 版本号
#[allow(dead_code)]
pub const CURRENT_SCHEMA_VERSION: i64 = 51;

/// 完整数据库 Schema（含所有 CHECK 约束、索引、触发器、FTS 表）
pub const SCHEMA_SQL: &str = r#"
-- ============================================================
-- 案件表
-- ============================================================
CREATE TABLE IF NOT EXISTS cases (
  id              TEXT PRIMARY KEY,
  track           TEXT NOT NULL DEFAULT 'patent_invalidation'
                  CHECK(track IN ('patent_invalidation','admin_litigation','civil_tort','other')),
  case_name       TEXT NOT NULL,
  case_no         TEXT,
  internal_no     TEXT,
  cause_action    TEXT,

  -- 当事人
  client_name     TEXT NOT NULL,
  our_role        TEXT,
  opponent_name   TEXT NOT NULL DEFAULT '',
  opponent_role   TEXT,
  opponent_firm   TEXT,
  opponent_agent  TEXT,

  -- 审理
  court           TEXT,
  judge_panel     TEXT,
  clerk           TEXT,
  attorneys       TEXT,            -- JSON array
  case_level      TEXT CHECK(case_level IN ('一审','二审','再审','结案',NULL)),
  case_status     TEXT,            -- 自动计算：从 case_result 推导
  case_progress   TEXT,
  case_result     TEXT,

  -- 专利
  patent_name     TEXT,
  patent_app_no   TEXT,
  procedure_type  TEXT CHECK(procedure_type IN ('普通','简易',NULL)),

  -- 日期里程碑
  filing_date     TEXT,
  complaint_received_date TEXT,
  trial_date      TEXT,
  trial2_date     TEXT,
  trial3_date     TEXT,
  verdict_type    TEXT,
  verdict_date    TEXT,
  stay_date       TEXT,
  relief_deadline TEXT,

  -- 专利无效专属
  petitioner_first_invalid TEXT,
  petitioner_supp_deadline TEXT,
  petitioner_submit_date   TEXT,
  petitioner_received_date TEXT,
  petitioner_reply_deadline TEXT,
  patentee_received_date   TEXT,
  patentee_statement_deadline TEXT,
  patentee_received_supp_date TEXT,
  patentee_supp_deadline TEXT,
  patentee_submit_supp_date TEXT,

  -- 文件夹
  folder_path     TEXT,

  -- 文书
  last_doc_path   TEXT,
  last_doc_at     TEXT,

  -- 进度
  completed_text  TEXT,
  notes           TEXT,

  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_cases_track ON cases(track);
CREATE INDEX IF NOT EXISTS idx_cases_client ON cases(client_name);
CREATE INDEX IF NOT EXISTS idx_cases_court ON cases(court);
CREATE INDEX IF NOT EXISTS idx_cases_status ON cases(case_status);
CREATE INDEX IF NOT EXISTS idx_cases_filing ON cases(filing_date);
CREATE INDEX IF NOT EXISTS idx_cases_progress ON cases(case_progress);

-- case_status 自动计算触发器
CREATE TRIGGER IF NOT EXISTS trg_cases_status_insert
AFTER INSERT ON cases
FOR EACH ROW
WHEN NEW.case_status IS NULL
BEGIN
  UPDATE cases SET case_status = CASE
    WHEN NEW.case_result IN ('结案','胜诉','败诉','对方撤案','撤诉','解除委托') THEN '已完结'
    WHEN NEW.case_result IS NOT NULL AND NEW.case_result != '' THEN '进行中'
    ELSE '未知'
  END WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_cases_status_update
AFTER UPDATE OF case_result ON cases
FOR EACH ROW
BEGIN
  UPDATE cases SET case_status = CASE
    WHEN NEW.case_result IN ('结案','胜诉','败诉','对方撤案','撤诉','解除委托') THEN '已完结'
    WHEN NEW.case_result IS NOT NULL AND NEW.case_result != '' THEN '进行中'
    ELSE '未知'
  END WHERE id = NEW.id;
END;

-- updated_at 自动更新触发器
CREATE TRIGGER IF NOT EXISTS trg_cases_updated
AFTER UPDATE ON cases
FOR EACH ROW
BEGIN
  UPDATE cases SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- FTS5 全文搜索
CREATE VIRTUAL TABLE IF NOT EXISTS cases_fts USING fts5(
  case_name, case_no, client_name, opponent_name,
  patent_name, notes, content=cases, content_rowid=rowid
);

-- FTS 同步触发器
CREATE TRIGGER IF NOT EXISTS trg_cases_ai AFTER INSERT ON cases BEGIN
  INSERT INTO cases_fts(rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES (new.rowid, new.case_name, new.case_no, new.client_name, new.opponent_name, new.patent_name, new.notes);
END;
CREATE TRIGGER IF NOT EXISTS trg_cases_ad AFTER DELETE ON cases BEGIN
  INSERT INTO cases_fts(cases_fts, rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES ('delete', old.rowid, old.case_name, old.case_no, old.client_name, old.opponent_name, old.patent_name, old.notes);
END;
CREATE TRIGGER IF NOT EXISTS trg_cases_au AFTER UPDATE OF case_name, case_no, client_name, opponent_name, patent_name, notes ON cases
WHEN old.case_name IS NOT new.case_name OR old.case_no IS NOT new.case_no
 OR old.client_name IS NOT new.client_name OR old.opponent_name IS NOT new.opponent_name
 OR old.patent_name IS NOT new.patent_name OR old.notes IS NOT new.notes
BEGIN
  INSERT INTO cases_fts(cases_fts, rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES ('delete', old.rowid, old.case_name, old.case_no, old.client_name, old.opponent_name, old.patent_name, old.notes);
  INSERT INTO cases_fts(rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES (new.rowid, new.case_name, new.case_no, new.client_name, new.opponent_name, new.patent_name, new.notes);
END;

-- ============================================================
-- 客户表
-- ============================================================
CREATE TABLE IF NOT EXISTS clients (
  id              TEXT PRIMARY KEY,
  name            TEXT NOT NULL UNIQUE,
  type            TEXT DEFAULT 'company' CHECK(type IN ('company','individual')),
  contact_person  TEXT,
  phone           TEXT,
  email           TEXT,
  address         TEXT,
  notes           TEXT,
  case_count      INTEGER DEFAULT 0,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE TRIGGER IF NOT EXISTS trg_clients_updated
AFTER UPDATE ON clients FOR EACH ROW
BEGIN
  UPDATE clients SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- 办案日志
-- ============================================================
CREATE TABLE IF NOT EXISTS case_logs (
  id            TEXT PRIMARY KEY,
  case_id       TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  event_summary TEXT NOT NULL,
  event_name    TEXT,
  event_type    TEXT NOT NULL CHECK(event_type IN ('task','submitted','received','record','email')),
  event_date    TEXT NOT NULL,
  content       TEXT,
  files_json    TEXT,            -- [{name, path, size}]
  created_at    TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_logs_case ON case_logs(case_id);
CREATE INDEX IF NOT EXISTS idx_logs_date ON case_logs(event_date);
CREATE INDEX IF NOT EXISTS idx_logs_type ON case_logs(event_type);

-- ============================================================
-- 庭审信息
-- ============================================================
CREATE TABLE IF NOT EXISTS hearings (
  id              TEXT PRIMARY KEY,
  case_id         TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  hearing_record  TEXT NOT NULL,
  hearing_name    TEXT,
  hearing_date    TEXT NOT NULL,
  venue           TEXT,
  attendees       TEXT,
  judges          TEXT,            -- JSON array
  court           TEXT,
  case_level      TEXT,
  contact_info    TEXT,
  actual_status   TEXT CHECK(actual_status IN ('已开','未开',NULL)),
  files_json      TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_hearings_case ON hearings(case_id);
CREATE INDEX IF NOT EXISTS idx_hearings_date ON hearings(hearing_date);

-- ============================================================
-- 任务管理
-- ============================================================
CREATE TABLE IF NOT EXISTS tasks (
  id            TEXT PRIMARY KEY,
  case_id       TEXT REFERENCES cases(id) ON DELETE CASCADE,
  task_name     TEXT NOT NULL,
  description   TEXT,
  created_date  TEXT NOT NULL,
  deadline      TEXT,
  priority      TEXT CHECK(priority IN ('urgent_important','important','urgent','normal',NULL)),
  completed     INTEGER DEFAULT 0 CHECK(completed IN (0,1)),
  assignee      TEXT,
  finish_note   TEXT,
  source_log_id TEXT,
  created_at    TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_tasks_case ON tasks(case_id);
CREATE INDEX IF NOT EXISTS idx_tasks_deadline ON tasks(deadline);
CREATE INDEX IF NOT EXISTS idx_tasks_priority ON tasks(priority);
CREATE INDEX IF NOT EXISTS idx_tasks_completed ON tasks(completed);

-- ============================================================
-- 官方人员
-- ============================================================
CREATE TABLE IF NOT EXISTS officials (
  id              TEXT PRIMARY KEY,
  name            TEXT,
  role            TEXT NOT NULL CHECK(role IN ('法官','法官助理','书记员','法院')),
  court           TEXT NOT NULL,
  contact_detail  TEXT NOT NULL,
  contact_text    TEXT,
  contact_record  TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_officials_court ON officials(court);
CREATE INDEX IF NOT EXISTS idx_officials_role ON officials(role);

-- ============================================================
-- 案件-官方人员关联
-- ============================================================
CREATE TABLE IF NOT EXISTS case_officials (
  case_id       TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  official_id   TEXT NOT NULL REFERENCES officials(id) ON DELETE CASCADE,
  PRIMARY KEY (case_id, official_id)
);

-- ============================================================
-- 案件关系（自引用多对多）
-- ============================================================
CREATE TABLE IF NOT EXISTS case_relations (
  id              TEXT PRIMARY KEY,
  source_case_id  TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  target_case_id  TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  relation_type   TEXT NOT NULL CHECK(relation_type IN ('same_patent','same_party','appeal_of','cross_reference')),
  label           TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  UNIQUE(source_case_id, target_case_id, relation_type)
);

-- ============================================================
-- 期限规则（法定期限模板）
-- ============================================================
CREATE TABLE IF NOT EXISTS deadline_rules (
  id              TEXT PRIMARY KEY,
  track           TEXT NOT NULL,
  rule_name       TEXT NOT NULL,
  legal_basis     TEXT NOT NULL,
  trigger_field   TEXT NOT NULL,
  offset_value    INTEGER NOT NULL,
  offset_unit     TEXT NOT NULL DEFAULT 'day'
                  CHECK(offset_unit IN ('day','calendar_month')),
  calc_method     TEXT NOT NULL DEFAULT 'civil'
                  CHECK(calc_method IN ('civil','patent')),
  procedure_types TEXT,
  deadline_source TEXT NOT NULL DEFAULT 'statutory'
                  CHECK(deadline_source IN ('statutory','recommended')),
  auto_calculate  INTEGER NOT NULL DEFAULT 1,
  priority        INTEGER DEFAULT 0,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

-- ============================================================
-- 案件实际期限
-- ============================================================
CREATE TABLE IF NOT EXISTS case_deadlines (
  id              TEXT PRIMARY KEY,
  case_id         TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  rule_id         TEXT REFERENCES deadline_rules(id),
  deadline_name   TEXT NOT NULL,
  trigger_date    TEXT,
  due_date        TEXT NOT NULL,
  days_left       INTEGER,
  deadline_source TEXT NOT NULL DEFAULT 'statutory'
                  CHECK(deadline_source IN ('statutory','court','manual')),
  legal_basis     TEXT,
  court_order_ref TEXT,
  notes           TEXT,
  completed       INTEGER DEFAULT 0,
  completed_at    TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_case_deadlines_case ON case_deadlines(case_id);
CREATE INDEX IF NOT EXISTS idx_case_deadlines_due ON case_deadlines(due_date);
CREATE INDEX IF NOT EXISTS idx_case_deadlines_source ON case_deadlines(deadline_source);

CREATE TRIGGER IF NOT EXISTS trg_case_deadlines_updated
AFTER UPDATE ON case_deadlines FOR EACH ROW
BEGIN
  UPDATE case_deadlines SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- 收件箱
-- ============================================================
CREATE TABLE IF NOT EXISTS inbox_items (
  id              TEXT PRIMARY KEY,
  source_type     TEXT NOT NULL CHECK(source_type IN ('file','email','sms','note','paste','imap')),
  source_path     TEXT,
  source_url      TEXT,
  source_time     TEXT,
  title           TEXT,
  content_text    TEXT,
  content_html    TEXT,
  ai_category     TEXT,
  ai_confidence   REAL,
  ai_extracted    TEXT,
  ai_suggested_case_id TEXT,
  status          TEXT DEFAULT 'pending' CHECK(status IN ('pending','processing','filed','dismissed','ignored')),
  user_category   TEXT,
  linked_case_id  TEXT REFERENCES cases(id) ON DELETE SET NULL,
  filed_to        TEXT,
  filed_as        TEXT,
  knowledge_mark  INTEGER DEFAULT 0 CHECK(knowledge_mark IN (0,1,2)),
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  processed_at    TEXT
);

CREATE INDEX IF NOT EXISTS idx_inbox_status ON inbox_items(status);
CREATE INDEX IF NOT EXISTS idx_inbox_category ON inbox_items(ai_category);
CREATE INDEX IF NOT EXISTS idx_inbox_case ON inbox_items(linked_case_id);

-- ============================================================
-- 收件箱推荐反馈（设计哲学 §10：推荐拒绝 → 学习信号）
-- ============================================================
CREATE TABLE IF NOT EXISTS inbox_feedback (
  id              TEXT PRIMARY KEY,
  inbox_item_id   TEXT NOT NULL REFERENCES inbox_items(id) ON DELETE CASCADE,
  action          TEXT NOT NULL,
  reason          TEXT,
  intent_json     TEXT,
  accepted        INTEGER DEFAULT 1 CHECK(accepted IN (0, 1)),
  rejected_at     TEXT DEFAULT (datetime('now','localtime')),
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_inbox_feedback_item ON inbox_feedback(inbox_item_id);
CREATE INDEX IF NOT EXISTS idx_inbox_feedback_action ON inbox_feedback(action);
CREATE INDEX IF NOT EXISTS idx_inbox_feedback_accepted ON inbox_feedback(accepted);

-- ============================================================
-- 案卷文件
-- ============================================================
CREATE TABLE IF NOT EXISTS case_files (
  id              TEXT PRIMARY KEY,
  case_id         TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  file_name       TEXT NOT NULL,
  file_path       TEXT NOT NULL,
  file_size       INTEGER,
  file_type       TEXT,
  category        TEXT NOT NULL CHECK(category IN ('summons','evidence','submitted','received','internal','correspondence','other')),
  sub_category    TEXT,
  source_inbox_id TEXT,
  source_type     TEXT CHECK(source_type IN ('inbox','manual','generated','imported',NULL)),
  knowledge_mark  INTEGER DEFAULT 0 CHECK(knowledge_mark IN (0,1,2)),
  knowledge_summary TEXT,
  knowledge_keywords TEXT,
  document_date   TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_files_case ON case_files(case_id);
CREATE INDEX IF NOT EXISTS idx_files_category ON case_files(category);
CREATE INDEX IF NOT EXISTS idx_files_knowledge ON case_files(knowledge_mark);

CREATE TRIGGER IF NOT EXISTS trg_files_updated
AFTER UPDATE ON case_files FOR EACH ROW
BEGIN
  UPDATE case_files SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- files_fts 全文搜索
CREATE VIRTUAL TABLE IF NOT EXISTS files_fts USING fts5(
  file_name, knowledge_summary, knowledge_keywords,
  content=case_files, content_rowid=rowid
);

CREATE TRIGGER IF NOT EXISTS trg_files_ai AFTER INSERT ON case_files BEGIN
  INSERT INTO files_fts(rowid, file_name, knowledge_summary, knowledge_keywords)
  VALUES (new.rowid, new.file_name, new.knowledge_summary, new.knowledge_keywords);
END;
CREATE TRIGGER IF NOT EXISTS trg_files_ad AFTER DELETE ON case_files BEGIN
  INSERT INTO files_fts(files_fts, rowid, file_name, knowledge_summary, knowledge_keywords)
  VALUES ('delete', old.rowid, old.file_name, old.knowledge_summary, old.knowledge_keywords);
END;
CREATE TRIGGER IF NOT EXISTS trg_files_au AFTER UPDATE ON case_files BEGIN
  INSERT INTO files_fts(files_fts, rowid, file_name, knowledge_summary, knowledge_keywords)
  VALUES ('delete', old.rowid, old.file_name, old.knowledge_summary, old.knowledge_keywords);
  INSERT INTO files_fts(rowid, file_name, knowledge_summary, knowledge_keywords)
  VALUES (new.rowid, new.file_name, new.knowledge_summary, new.knowledge_keywords);
END;

-- ============================================================
-- PageIndex 逻辑检索树 (Phase 3)
-- ============================================================
CREATE TABLE IF NOT EXISTS page_index_nodes (
  id              TEXT PRIMARY KEY,
  file_id         TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
  parent_id       TEXT REFERENCES page_index_nodes(id) ON DELETE CASCADE,
  title           TEXT NOT NULL,
  summary         TEXT,
  content         TEXT,
  level           INTEGER NOT NULL DEFAULT 0,
  page_start      INTEGER,
  page_end        INTEGER,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_page_index_file ON page_index_nodes(file_id);
CREATE INDEX IF NOT EXISTS idx_page_index_parent ON page_index_nodes(parent_id);

-- ============================================================
-- 邮件记录
-- ============================================================
CREATE TABLE IF NOT EXISTS email_records (
  id              TEXT PRIMARY KEY,
  message_id      TEXT,
  subject         TEXT NOT NULL,
  from_address    TEXT NOT NULL,
  from_name       TEXT,
  to_addresses    TEXT,
  cc_addresses    TEXT,
  date            TEXT NOT NULL,
  body_text       TEXT,
  body_html       TEXT,
  linked_case_id  TEXT REFERENCES cases(id) ON DELETE SET NULL,
  source_inbox_id TEXT,
  email_type      TEXT CHECK(email_type IN ('correspondence','court_notice','client_instruction','opposing_counsel','other',NULL)),
  importance      TEXT DEFAULT 'normal' CHECK(importance IN ('high','normal','low')),
  knowledge_mark  INTEGER DEFAULT 0,
  knowledge_summary TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_email_case ON email_records(linked_case_id);
CREATE INDEX IF NOT EXISTS idx_email_date ON email_records(date);
CREATE INDEX IF NOT EXISTS idx_email_from ON email_records(from_address);

-- ============================================================
-- 知识库
-- ============================================================
CREATE TABLE IF NOT EXISTS knowledge_items (
  id            TEXT PRIMARY KEY,
  title         TEXT NOT NULL,
  category      TEXT NOT NULL DEFAULT 'other', -- v23 起不再用 CHECK 枚举：分类由应用层演进（笔记本/卷宗沉淀等），见条件重建段
  content       TEXT NOT NULL,
  tags          TEXT,
  source_type   TEXT,
  source_id     TEXT,
  linked_case_id TEXT REFERENCES cases(id) ON DELETE SET NULL,

  -- 法条专用字段
  law_name      TEXT,
  article_no    TEXT,
  effective_date TEXT,
  status        TEXT DEFAULT 'current',

  created_at    TEXT DEFAULT (datetime('now','localtime')),
  updated_at    TEXT DEFAULT (datetime('now','localtime'))
);

-- 知识条目版本
CREATE TABLE IF NOT EXISTS knowledge_versions (
  id            TEXT PRIMARY KEY,
  item_id       TEXT NOT NULL REFERENCES knowledge_items(id) ON DELETE CASCADE,
  content       TEXT NOT NULL,
  changed_at    TEXT DEFAULT (datetime('now','localtime')),
  change_reason TEXT
);

-- 知识条目关系
CREATE TABLE IF NOT EXISTS knowledge_relations (
  id            TEXT PRIMARY KEY,
  source_id     TEXT NOT NULL REFERENCES knowledge_items(id) ON DELETE CASCADE,
  target_id     TEXT NOT NULL REFERENCES knowledge_items(id) ON DELETE CASCADE,
  relation_type TEXT NOT NULL CHECK(relation_type IN ('cites','amends','supersedes','implements','related')),
  UNIQUE(source_id, target_id, relation_type)
);

CREATE INDEX IF NOT EXISTS idx_knowledge_category ON knowledge_items(category);
CREATE INDEX IF NOT EXISTS idx_knowledge_case ON knowledge_items(linked_case_id);
-- idx_knowledge_law moved to migration (old DBs may not have law_name column)

CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_fts USING fts5(
  title, content, tags,
  content=knowledge_items, content_rowid=rowid
);

CREATE TRIGGER IF NOT EXISTS trg_knowledge_ai AFTER INSERT ON knowledge_items BEGIN
  INSERT INTO knowledge_fts(rowid, title, content, tags)
  VALUES (new.rowid, new.title, new.content, new.tags);
END;
CREATE TRIGGER IF NOT EXISTS trg_knowledge_ad AFTER DELETE ON knowledge_items BEGIN
  INSERT INTO knowledge_fts(knowledge_fts, rowid, title, content, tags)
  VALUES ('delete', old.rowid, old.title, old.content, old.tags);
END;
CREATE TRIGGER IF NOT EXISTS trg_knowledge_au AFTER UPDATE ON knowledge_items BEGIN
  INSERT INTO knowledge_fts(knowledge_fts, rowid, title, content, tags)
  VALUES ('delete', old.rowid, old.title, old.content, old.tags);
  INSERT INTO knowledge_fts(rowid, title, content, tags)
  VALUES (new.rowid, new.title, new.content, new.tags);
END;

CREATE TRIGGER IF NOT EXISTS trg_knowledge_updated
AFTER UPDATE ON knowledge_items FOR EACH ROW
BEGIN
  UPDATE knowledge_items SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- 知识条目向量嵌入（用于语义检索）
CREATE TABLE IF NOT EXISTS knowledge_embeddings (
  item_id       TEXT PRIMARY KEY REFERENCES knowledge_items(id) ON DELETE CASCADE,
  embedding     BLOB NOT NULL,
  model         TEXT NOT NULL DEFAULT 'nomic-embed-text',
  dimension     INTEGER NOT NULL DEFAULT 768,
  created_at    TEXT DEFAULT (datetime('now','localtime'))
);

-- ============================================================
-- Skill 工作流
-- ============================================================
CREATE TABLE IF NOT EXISTS skills (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL,
  category      TEXT,
  description   TEXT,
  workflow_json TEXT,
  template_path TEXT,
  knowledge_ids TEXT,
  created_at    TEXT DEFAULT (datetime('now','localtime'))
);

-- ============================================================
-- AI 授权提案表（P0-2：服务端不可绕过授权网关）
-- ============================================================
CREATE TABLE IF NOT EXISTS ai_proposals (
  id                 TEXT PRIMARY KEY,
  tool_name          TEXT NOT NULL,
  target_entity_type TEXT NOT NULL,
  target_entity_id   TEXT,
  pre_state_hash     TEXT,
  payload_json       TEXT NOT NULL,
  auth_token         TEXT NOT NULL UNIQUE,
  expires_at         TEXT NOT NULL,
  status             TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','executed','rejected','expired')),
  created_at         TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
  executed_at        TEXT
);
CREATE INDEX IF NOT EXISTS idx_ai_proposals_token ON ai_proposals(auth_token);
CREATE INDEX IF NOT EXISTS idx_ai_proposals_status ON ai_proposals(status);

-- ============================================================
-- 草稿
-- ============================================================
CREATE TABLE IF NOT EXISTS drafts (
  id            TEXT PRIMARY KEY,
  case_id       TEXT REFERENCES cases(id) ON DELETE SET NULL,
  title         TEXT NOT NULL,
  content       TEXT,
  template_path TEXT,
  status        TEXT DEFAULT 'draft' CHECK(status IN ('draft','final','archived')),
  version       INTEGER DEFAULT 1,
  created_at    TEXT DEFAULT (datetime('now','localtime')),
  updated_at    TEXT DEFAULT (datetime('now','localtime'))
);

CREATE TRIGGER IF NOT EXISTS trg_drafts_updated
AFTER UPDATE ON drafts FOR EACH ROW
BEGIN
  UPDATE drafts SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- 同步映射
-- ============================================================
CREATE TABLE IF NOT EXISTS sync_map (
  id              TEXT PRIMARY KEY,
  local_table     TEXT NOT NULL,
  local_id        TEXT NOT NULL,
  remote_id       TEXT,
  remote_source   TEXT NOT NULL CHECK(remote_source IN ('feishu','webdav')),
  local_updated   TEXT,
  remote_updated  TEXT,
  sync_status     TEXT DEFAULT 'synced' CHECK(sync_status IN ('synced','local_newer','remote_newer','conflict','push_failed')),
  conflict_fields TEXT,
  last_synced_at  TEXT,
  UNIQUE(local_table, local_id, remote_source)
);

CREATE INDEX IF NOT EXISTS idx_sync_status ON sync_map(sync_status);

-- ============================================================
-- 同步队列
-- ============================================================
CREATE TABLE IF NOT EXISTS sync_queue (
  id            TEXT PRIMARY KEY,
  direction     TEXT NOT NULL CHECK(direction IN ('push','pull')),
  source        TEXT NOT NULL CHECK(source IN ('feishu','webdav')),
  local_table   TEXT NOT NULL,
  local_id      TEXT,
  remote_id     TEXT,
  payload_json  TEXT,
  attempts      INTEGER DEFAULT 0,
  max_attempts  INTEGER DEFAULT 3,
  last_error    TEXT,
  status        TEXT DEFAULT 'pending' CHECK(status IN ('pending','processing','done','failed')),
  created_at    TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_syncq_status ON sync_queue(status);

-- ============================================================
-- IMAP 配置
-- ============================================================
CREATE TABLE IF NOT EXISTS imap_accounts (
  id            TEXT PRIMARY KEY,
  email_address TEXT NOT NULL,
  imap_server   TEXT NOT NULL,
  imap_port     INTEGER DEFAULT 993,
  username      TEXT NOT NULL,
  password_enc  TEXT NOT NULL,
  use_tls       INTEGER DEFAULT 1,
  watch_folders TEXT DEFAULT 'INBOX',
  filter_from   TEXT,
  filter_subject TEXT,
  enabled       INTEGER DEFAULT 1,
  last_sync_uid TEXT,
  created_at    TEXT DEFAULT (datetime('now','localtime'))
);

-- ============================================================
-- 设置（键值对）
-- ============================================================
CREATE TABLE IF NOT EXISTS settings (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
"#;

/// 迁移定义: (版本号, SQL)
/// 版本 1 = 初始 schema（含所有表、索引、触发器、FTS）
#[allow(dead_code)]
pub const MIGRATIONS: &[(&str, &str)] = &[
    ("1", SCHEMA_SQL),
    ("2", MIGRATION_V2_SQL),
    ("3", MIGRATION_V3_SQL),
    ("4", MIGRATION_V4_SQL),
    ("5", MIGRATION_V5_SQL),
    ("6", MIGRATION_V6_SQL),
    ("7", MIGRATION_V7_SQL),
    ("8", MIGRATION_V8_SQL),
    ("9", MIGRATION_V9_SQL),
    ("10", MIGRATION_V10_SQL),
    ("11", MIGRATION_V11_SQL),
    ("12", MIGRATION_V12_SQL),
    ("13", MIGRATION_V13_SQL),
    ("14", MIGRATION_V14_SQL),
    ("15", MIGRATION_V15_SQL),
    ("16", MIGRATION_V16_SQL),
    ("17", MIGRATION_V17_SQL),
    ("18", MIGRATION_V18_SQL),
    ("19", MIGRATION_V19_SQL),
    ("20", MIGRATION_V20_SQL),
    ("21", MIGRATION_V21_SQL),
    ("22", MIGRATION_V22_SQL),
    ("23", MIGRATION_V23_SQL),
    ("24", MIGRATION_V24_SQL),
    ("25", MIGRATION_V25_SQL),
    ("26", MIGRATION_V26_SQL),
    ("27", MIGRATION_V27_SQL),
    ("28", MIGRATION_V28_SQL),
    ("29", MIGRATION_V29_SQL),
    ("30", MIGRATION_V30_SQL),
    ("31", MIGRATION_V31_SQL),
    ("32", MIGRATION_V32_SQL),
    ("33", MIGRATION_V33_SQL),
    ("34", MIGRATION_V34_SQL),
    ("35", MIGRATION_V35_SQL),
    ("36", MIGRATION_V36_SQL),
    ("37", MIGRATION_V37_SQL),
    ("38", MIGRATION_V38_SQL),
    ("39", MIGRATION_V39_SQL),
    ("40", MIGRATION_V40_SQL),
    ("41", MIGRATION_V41_SQL),
    ("42", MIGRATION_V42_SQL),
    ("43", MIGRATION_V43_SQL),
    ("44", MIGRATION_V44_SQL),
    ("45", MIGRATION_V45_SQL),
    ("46", MIGRATION_V46_SQL),
    ("47", MIGRATION_V47_SQL),
    ("48", MIGRATION_V48_SQL),
    ("49", MIGRATION_V49_SQL),
    ("50", MIGRATION_V50_SQL),
    ("51", MIGRATION_V51_SQL),
];


const MIGRATION_V37_SQL: &str = r#"
-- Status-only writes must not delete an FTS row before its INSERT trigger runs.
DROP TRIGGER IF EXISTS trg_cases_au;
CREATE TRIGGER IF NOT EXISTS trg_cases_au AFTER UPDATE OF case_name, case_no, client_name, opponent_name, patent_name, notes ON cases
WHEN old.case_name IS NOT new.case_name OR old.case_no IS NOT new.case_no
 OR old.client_name IS NOT new.client_name OR old.opponent_name IS NOT new.opponent_name
 OR old.patent_name IS NOT new.patent_name OR old.notes IS NOT new.notes
BEGIN
  INSERT INTO cases_fts(cases_fts, rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES ('delete', old.rowid, old.case_name, old.case_no, old.client_name, old.opponent_name, old.patent_name, old.notes);
  INSERT INTO cases_fts(rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES (new.rowid, new.case_name, new.case_no, new.client_name, new.opponent_name, new.patent_name, new.notes);
END;
DROP TRIGGER IF EXISTS trg_cases_status_insert;
DROP TRIGGER IF EXISTS trg_cases_status_update;
CREATE TRIGGER trg_cases_status_insert AFTER INSERT ON cases FOR EACH ROW WHEN NEW.case_status IS NULL
BEGIN
 UPDATE cases SET case_status=CASE WHEN NEW.case_result IN ('结案','对方撤案','撤诉','解除委托') THEN '已完结' WHEN COALESCE(NEW.case_result,'')!='' THEN '进行中' ELSE '未知' END WHERE id=NEW.id;
END;
CREATE TRIGGER trg_cases_status_update AFTER UPDATE OF case_result ON cases FOR EACH ROW
BEGIN
 UPDATE cases SET case_status=CASE WHEN NEW.case_result IN ('结案','对方撤案','撤诉','解除委托') THEN '已完结' WHEN COALESCE(NEW.case_result,'')!='' THEN '进行中' ELSE '未知' END WHERE id=NEW.id;
END;
DROP VIEW IF EXISTS v_case_unified;
CREATE VIEW v_case_unified AS
SELECT c.id,c.case_name,c.case_no,c.client_name,c.cause_action,c.track,c.case_status AS status,c.court,c.case_level,c.attorneys AS operator,c.trial_date,c.filing_date,
COALESCE(CASE WHEN c.cause_action LIKE '%无效%' THEN c.formula_petitioner_supp END,CASE WHEN c.cause_action LIKE '%侵权%' OR c.cause_action LIKE '%侵害%' THEN c.formula_defense_deadline END,CASE WHEN c.cause_action LIKE '%行政%' THEN c.relief_deadline END,c.formula_estimated_trial_limit) AS next_deadline,
CASE WHEN EXISTS(SELECT 1 FROM hearings h WHERE h.case_id=c.id OR EXISTS(SELECT 1 FROM case_hearing_links l WHERE l.hearing_id=h.id AND l.case_id=c.id)) THEN
      (SELECT MIN(h.hearing_date) FROM hearings h WHERE (h.case_id=c.id OR EXISTS(SELECT 1 FROM case_hearing_links l WHERE l.hearing_id=h.id AND l.case_id=c.id)) AND h.lifecycle_status='scheduled' AND COALESCE(h.actual_status,'未开')!='已开' AND substr(h.hearing_date,1,10)>=date('now','localtime'))
    ELSE c.trial_date END AS next_hearing,c.updated_at FROM cases c;
"#;

const MIGRATION_V36_SQL: &str = r#"
CREATE TABLE hearing_reminder_receipts (
 hearing_id TEXT NOT NULL, due_snapshot TEXT NOT NULL, rule_id TEXT NOT NULL, channel TEXT NOT NULL,
 PRIMARY KEY(hearing_id,due_snapshot,rule_id,channel)
);
CREATE TABLE whiteboard_scenes (
 whiteboard_id TEXT PRIMARY KEY REFERENCES whiteboards(id) ON DELETE CASCADE,
 scene_json TEXT NOT NULL CHECK(json_valid(scene_json)), revision INTEGER NOT NULL, preview TEXT
);
CREATE TABLE whiteboard_scene_history (
 whiteboard_id TEXT NOT NULL REFERENCES whiteboards(id) ON DELETE CASCADE,
 revision INTEGER NOT NULL, scene_json TEXT NOT NULL, preview TEXT,
 PRIMARY KEY(whiteboard_id,revision)
);
ALTER TABLE hearings ADD COLUMN lifecycle_status TEXT NOT NULL DEFAULT 'scheduled' CHECK(lifecycle_status IN ('scheduled','held','postponed','cancelled'));
ALTER TABLE hearings ADD COLUMN change_reason TEXT NOT NULL DEFAULT '';
UPDATE hearings SET lifecycle_status='held' WHERE actual_status='已开';
CREATE TRIGGER hearing_reminders_changed AFTER UPDATE ON hearings
WHEN OLD.hearing_date IS NOT NEW.hearing_date OR OLD.lifecycle_status IS NOT NEW.lifecycle_status
BEGIN
 UPDATE reminder_jobs SET status='cancelled',last_error='庭审已改期或状态变化，请按最新记录核对',updated_at=datetime('now','localtime')
 WHERE entity_type='hearing' AND entity_id=NEW.id AND executor='local' AND status IN ('pending','sync_failed');
END;
CREATE TRIGGER hearing_history_update AFTER UPDATE ON hearings
WHEN OLD.hearing_date IS NOT NEW.hearing_date OR OLD.lifecycle_status IS NOT NEW.lifecycle_status OR OLD.venue IS NOT NEW.venue
BEGIN
 INSERT INTO audit_events(id,aggregate_type,aggregate_id,event_type,payload,actor,created_at)
 VALUES(lower(hex(randomblob(16))),'case',NEW.case_id,'hearing_updated',
 json_object('hearingId',NEW.id,'before',json_object('date',OLD.hearing_date,'status',OLD.lifecycle_status,'venue',OLD.venue),'after',json_object('date',NEW.hearing_date,'status',NEW.lifecycle_status,'venue',NEW.venue),'reason',NEW.change_reason),
 'system',strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;
"#;

// Fact history survives node deletion; database triggers cover UI and sync writes.
pub const MIGRATION_V35_SQL: &str = r#"
UPDATE deadline_rules SET offset_value=45,offset_unit='day',legal_basis='行政诉讼法第83条'
WHERE id='rule-al-002' AND offset_value=3 AND offset_unit='calendar_month' AND legal_basis='行政诉讼法第84条';

CREATE TABLE IF NOT EXISTS procedure_events (
 id TEXT PRIMARY KEY,
 case_id TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
 payload TEXT NOT NULL CHECK(json_valid(payload)),
 revision INTEGER NOT NULL DEFAULT 1,
 created_at TEXT NOT NULL,
 updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_procedure_events_case ON procedure_events(case_id);
CREATE TABLE IF NOT EXISTS procedure_item_states (
 item_id TEXT PRIMARY KEY,
 fingerprint TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('open','done','not_applicable')),
 note TEXT NOT NULL,
 updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS procedure_reminder_receipts (
 item_id TEXT NOT NULL, fingerprint TEXT NOT NULL, rule_id TEXT NOT NULL,
 sent_on TEXT NOT NULL, PRIMARY KEY(item_id,fingerprint,rule_id)
);
CREATE TABLE IF NOT EXISTS procedure_audit (
 id TEXT PRIMARY KEY,
 case_id TEXT NOT NULL,
 event_id TEXT NOT NULL,
 action TEXT NOT NULL,
 before_json TEXT,
 after_json TEXT NOT NULL,
 reason TEXT NOT NULL,
 created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_procedure_audit_case ON procedure_audit(case_id,created_at);
"#;

const MIGRATION_V34_SQL: &str = r#"
CREATE TRIGGER IF NOT EXISTS fact_history_insert AFTER INSERT ON fact_nodes BEGIN
 INSERT INTO audit_events(id,aggregate_type,aggregate_id,event_type,payload,actor,created_at)
 VALUES(lower(hex(randomblob(16))),'whiteboard',NEW.whiteboard_id,'fact_created',
 json_object('nodeId',NEW.id,'before',NULL,'after',json_object('excerpt',NEW.excerpt,'note',NEW.note,'page',NEW.page,'fileId',NEW.file_id,'fileName',(SELECT file_name FROM case_files WHERE id=NEW.file_id))),
 'system',strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;
CREATE TRIGGER IF NOT EXISTS fact_history_update AFTER UPDATE ON fact_nodes
WHEN OLD.excerpt IS NOT NEW.excerpt OR OLD.note IS NOT NEW.note OR OLD.page IS NOT NEW.page OR OLD.file_id IS NOT NEW.file_id
BEGIN
 INSERT INTO audit_events(id,aggregate_type,aggregate_id,event_type,payload,actor,created_at)
 VALUES(lower(hex(randomblob(16))),'whiteboard',NEW.whiteboard_id,'fact_updated',
 json_object('nodeId',NEW.id,'before',json_object('excerpt',OLD.excerpt,'note',OLD.note,'page',OLD.page,'fileId',OLD.file_id,'fileName',(SELECT file_name FROM case_files WHERE id=OLD.file_id)),
 'after',json_object('excerpt',NEW.excerpt,'note',NEW.note,'page',NEW.page,'fileId',NEW.file_id,'fileName',(SELECT file_name FROM case_files WHERE id=NEW.file_id))),
 'system',strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;
CREATE TRIGGER IF NOT EXISTS fact_history_delete AFTER DELETE ON fact_nodes BEGIN
 INSERT INTO audit_events(id,aggregate_type,aggregate_id,event_type,payload,actor,created_at)
 VALUES(lower(hex(randomblob(16))),'whiteboard',OLD.whiteboard_id,'fact_deleted',
 json_object('nodeId',OLD.id,'before',json_object('excerpt',OLD.excerpt,'note',OLD.note,'page',OLD.page,'fileId',OLD.file_id,'fileName',(SELECT file_name FROM case_files WHERE id=OLD.file_id)),'after',NULL),
 'system',strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;
"#;

const MIGRATION_V33_SQL: &str = r#"
CREATE TABLE knowledge_ann_state (id INTEGER PRIMARY KEY CHECK(id=1), revision TEXT NOT NULL);
INSERT INTO knowledge_ann_state VALUES(1, lower(hex(randomblob(16))));
CREATE TABLE knowledge_ann_jobs (
    job_id TEXT PRIMARY KEY REFERENCES knowledge_index_jobs(id) ON DELETE CASCADE,
    revision TEXT NOT NULL
);
INSERT INTO knowledge_ann_jobs SELECT id, lower(hex(randomblob(16))) FROM knowledge_index_jobs;
CREATE TRIGGER knowledge_ann_job_insert AFTER INSERT ON knowledge_index_jobs BEGIN
    INSERT OR REPLACE INTO knowledge_ann_jobs VALUES(NEW.id, lower(hex(randomblob(16))));
    UPDATE knowledge_ann_state SET revision=lower(hex(randomblob(16)));
END;
CREATE TRIGGER knowledge_ann_job_update AFTER UPDATE ON knowledge_index_jobs BEGIN
    INSERT OR REPLACE INTO knowledge_ann_jobs VALUES(NEW.id, lower(hex(randomblob(16))));
    UPDATE knowledge_ann_state SET revision=lower(hex(randomblob(16)));
END;
CREATE TRIGGER knowledge_ann_job_delete AFTER DELETE ON knowledge_index_jobs BEGIN
    UPDATE knowledge_ann_state SET revision=lower(hex(randomblob(16)));
END;
CREATE TRIGGER knowledge_ann_chunk_insert AFTER INSERT ON knowledge_index_chunks BEGIN
    INSERT OR REPLACE INTO knowledge_ann_jobs VALUES(NEW.job_id, lower(hex(randomblob(16))));
    UPDATE knowledge_ann_state SET revision=lower(hex(randomblob(16)));
END;
CREATE TRIGGER knowledge_ann_chunk_update AFTER UPDATE ON knowledge_index_chunks BEGIN
    UPDATE knowledge_ann_jobs SET revision=lower(hex(randomblob(16))) WHERE job_id IN (OLD.job_id,NEW.job_id);
    UPDATE knowledge_ann_state SET revision=lower(hex(randomblob(16)));
END;
CREATE TRIGGER knowledge_ann_chunk_delete AFTER DELETE ON knowledge_index_chunks BEGIN
    UPDATE knowledge_ann_jobs SET revision=lower(hex(randomblob(16))) WHERE job_id=OLD.job_id;
    UPDATE knowledge_ann_state SET revision=lower(hex(randomblob(16)));
END;
CREATE TRIGGER knowledge_ann_item_status AFTER UPDATE OF status ON knowledge_items BEGIN
    UPDATE knowledge_ann_state SET revision=lower(hex(randomblob(16)));
END;
CREATE TRIGGER knowledge_ann_item_delete AFTER DELETE ON knowledge_items BEGIN
    UPDATE knowledge_ann_state SET revision=lower(hex(randomblob(16)));
END;
"#;

const MIGRATION_V32_SQL: &str = r#"
CREATE TABLE workspace_file_state (
    file_id TEXT PRIMARY KEY REFERENCES case_files(id) ON DELETE CASCADE,
    stamp TEXT NOT NULL DEFAULT '',
    sha256 TEXT NOT NULL DEFAULT '',
    named INTEGER NOT NULL DEFAULT 0,
    content_named_job TEXT,
    missing INTEGER NOT NULL DEFAULT 0
);
"#;

const MIGRATION_V31_SQL: &str = r#"
CREATE TABLE inbox_action_results (
    inbox_item_id TEXT PRIMARY KEY REFERENCES inbox_items(id) ON DELETE CASCADE,
    action TEXT NOT NULL,
    result_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);
"#;

pub const MIGRATION_V30_SQL: &str = r#"
CREATE TEMP TABLE task_events_v30 AS SELECT id,task_id,event_type,occurred_at,payload,actor FROM task_events;
DROP TABLE task_events;
CREATE TABLE task_events (
  id TEXT PRIMARY KEY,
  task_id TEXT REFERENCES tasks(id) ON DELETE CASCADE,
  event_type TEXT NOT NULL CHECK(event_type IN ('created','completed','deferred','snoozed','reminded','overdue','escalated','cancelled','moved','recursion_gap','deleted','restored','edited')),
  occurred_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  payload TEXT,
  actor TEXT DEFAULT 'user' CHECK(actor IN ('user','ai','system'))
);
INSERT INTO task_events SELECT id,task_id,event_type,occurred_at,payload,actor FROM task_events_v30;
DROP TABLE task_events_v30;
CREATE INDEX idx_task_events_task ON task_events(task_id);
CREATE INDEX idx_task_events_type ON task_events(event_type);
CREATE INDEX idx_task_events_time ON task_events(occurred_at);
CREATE TABLE IF NOT EXISTS task_recurrence_instances (
  source_task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
  successor_task_id TEXT NOT NULL UNIQUE REFERENCES tasks(id) ON DELETE CASCADE,
  generated_hash TEXT NOT NULL
);
"#;

pub const MIGRATION_V29_SQL: &str = r#"
ALTER TABLE case_files ADD COLUMN deleted_at TEXT;
CREATE INDEX idx_files_live ON case_files(case_id,deleted_at);
DROP TRIGGER IF EXISTS trg_files_au;
CREATE TRIGGER trg_files_au AFTER UPDATE OF file_name,knowledge_summary,knowledge_keywords ON case_files
WHEN OLD.file_name IS NOT NEW.file_name OR OLD.knowledge_summary IS NOT NEW.knowledge_summary OR OLD.knowledge_keywords IS NOT NEW.knowledge_keywords
BEGIN
  INSERT INTO files_fts(files_fts,rowid,file_name,knowledge_summary,knowledge_keywords)
    VALUES('delete',OLD.rowid,OLD.file_name,OLD.knowledge_summary,OLD.knowledge_keywords);
  INSERT INTO files_fts(rowid,file_name,knowledge_summary,knowledge_keywords)
    VALUES(NEW.rowid,NEW.file_name,NEW.knowledge_summary,NEW.knowledge_keywords);
END;
INSERT INTO files_fts(files_fts) VALUES('rebuild');
CREATE TRIGGER trg_files_remove AFTER UPDATE OF deleted_at ON case_files
WHEN OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL
BEGIN
  UPDATE document_processing_jobs SET status='cancelled',error_code='FILE_REMOVED',
    error_message='文件登记已移除',updated_at=datetime('now','localtime')
    WHERE file_id=NEW.id AND status IN ('queued','running');
END;
"#;

pub const MIGRATION_V28_SQL: &str = r#"
DROP TRIGGER IF EXISTS trg_knowledge_au;
CREATE TRIGGER trg_knowledge_au AFTER UPDATE OF title,content,tags ON knowledge_items
WHEN OLD.title IS NOT NEW.title OR OLD.content IS NOT NEW.content OR OLD.tags IS NOT NEW.tags
BEGIN
  INSERT INTO knowledge_fts(knowledge_fts,rowid,title,content,tags)
    VALUES('delete',OLD.rowid,OLD.title,OLD.content,OLD.tags);
  INSERT INTO knowledge_fts(rowid,title,content,tags) VALUES(NEW.rowid,NEW.title,NEW.content,NEW.tags);
END;
INSERT INTO knowledge_fts(knowledge_fts) VALUES('rebuild');
CREATE TABLE knowledge_index_jobs (
  id TEXT PRIMARY KEY,
  item_id TEXT NOT NULL REFERENCES knowledge_items(id) ON DELETE CASCADE,
  source_hash TEXT NOT NULL,
  config_hash TEXT NOT NULL,
  model TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('queued','running','completed','failed','cancelled','stale')),
  completed_chunks INTEGER NOT NULL DEFAULT 0,
  total_chunks INTEGER NOT NULL DEFAULT 0,
  dimension INTEGER,
  error TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE UNIQUE INDEX idx_knowledge_index_active ON knowledge_index_jobs(item_id)
  WHERE status IN ('queued','running');
CREATE INDEX idx_knowledge_index_config ON knowledge_index_jobs(config_hash,status,item_id);
CREATE TABLE knowledge_index_chunks (
  job_id TEXT NOT NULL REFERENCES knowledge_index_jobs(id) ON DELETE CASCADE,
  chunk_index INTEGER NOT NULL,
  content TEXT NOT NULL,
  embedding BLOB NOT NULL,
  PRIMARY KEY(job_id,chunk_index)
);
CREATE TRIGGER trg_knowledge_vector_invalidate AFTER UPDATE OF title,content ON knowledge_items
WHEN OLD.title IS NOT NEW.title OR OLD.content IS NOT NEW.content
BEGIN
  UPDATE knowledge_index_jobs SET status='stale',error='正文已修改，请重新建立索引',updated_at=datetime('now','localtime')
    WHERE item_id=NEW.id AND status IN ('queued','running','completed');
  DELETE FROM knowledge_index_chunks WHERE job_id IN (SELECT id FROM knowledge_index_jobs WHERE item_id=NEW.id);
  DELETE FROM knowledge_embeddings WHERE item_id=NEW.id;
END;
CREATE VIRTUAL TABLE knowledge_trigram USING fts5(title,content,tags,
  content='knowledge_items',content_rowid='rowid',tokenize='trigram');
INSERT INTO knowledge_trigram(knowledge_trigram) VALUES('rebuild');
CREATE TRIGGER trg_knowledge_trigram_insert AFTER INSERT ON knowledge_items BEGIN
  INSERT INTO knowledge_trigram(rowid,title,content,tags) VALUES(NEW.rowid,NEW.title,NEW.content,NEW.tags);
END;
CREATE TRIGGER trg_knowledge_trigram_delete AFTER DELETE ON knowledge_items BEGIN
  INSERT INTO knowledge_trigram(knowledge_trigram,rowid,title,content,tags)
    VALUES('delete',OLD.rowid,OLD.title,OLD.content,OLD.tags);
END;
CREATE TRIGGER trg_knowledge_trigram_update AFTER UPDATE OF title,content,tags ON knowledge_items
WHEN OLD.title IS NOT NEW.title OR OLD.content IS NOT NEW.content OR OLD.tags IS NOT NEW.tags
BEGIN
  INSERT INTO knowledge_trigram(knowledge_trigram,rowid,title,content,tags)
    VALUES('delete',OLD.rowid,OLD.title,OLD.content,OLD.tags);
  INSERT INTO knowledge_trigram(rowid,title,content,tags) VALUES(NEW.rowid,NEW.title,NEW.content,NEW.tags);
END;
"#;

pub const MIGRATION_V27_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS case_task_links (
  case_id TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  PRIMARY KEY(case_id,task_id)
);
CREATE TABLE IF NOT EXISTS case_hearing_links (
  case_id TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  hearing_id TEXT NOT NULL REFERENCES hearings(id) ON DELETE CASCADE,
  PRIMARY KEY(case_id,hearing_id)
);
CREATE TABLE IF NOT EXISTS case_log_links (
  case_id TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  log_id TEXT NOT NULL REFERENCES case_logs(id) ON DELETE CASCADE,
  PRIMARY KEY(case_id,log_id)
);
CREATE TABLE IF NOT EXISTS imported_assets (
  source TEXT NOT NULL, file_token TEXT NOT NULL, name TEXT NOT NULL,
  mime_type TEXT NOT NULL, content BLOB NOT NULL,
  PRIMARY KEY(source,file_token)
);
CREATE TABLE IF NOT EXISTS imported_tables (
  source TEXT NOT NULL, table_id TEXT NOT NULL, name TEXT NOT NULL,
  fields_json TEXT NOT NULL, PRIMARY KEY(source, table_id)
);
CREATE TABLE IF NOT EXISTS imported_records (
  source TEXT NOT NULL, table_id TEXT NOT NULL, record_id TEXT NOT NULL,
  fields_json TEXT NOT NULL, display_json TEXT NOT NULL,
  PRIMARY KEY(source, table_id, record_id)
);
CREATE TABLE IF NOT EXISTS imported_links (
  source TEXT NOT NULL, table_id TEXT NOT NULL, record_id TEXT NOT NULL,
  field_name TEXT NOT NULL, target_table_id TEXT NOT NULL, target_record_id TEXT NOT NULL,
  PRIMARY KEY(source, table_id, record_id, field_name, target_table_id, target_record_id)
);
CREATE TABLE IF NOT EXISTS imported_case_records (
  case_id TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  source TEXT NOT NULL, table_id TEXT NOT NULL, record_id TEXT NOT NULL,
  PRIMARY KEY(case_id, source, table_id, record_id)
);
"#;

/// 版本 23：knowledge_items.category 去除 CHECK 枚举。
/// 真正的表重建在 run_migrations 末尾的条件重建段幂等执行（检测旧 CHECK 存在才动手），
/// 这里只推进 user_version 作为修复留痕。
pub const MIGRATION_V23_SQL: &str = r#"
SELECT 1;
"#;

/// 版本 24：tasks 软删除（deleted_at）。
/// 幂等说明：ADD COLUMN / 索引 / task_events 重建在 run_migrations 的条件执行段完成
/// （PRAGMA 探测后按需变更），这里只推进 user_version 作为版本留痕，避免重复迁移时
/// duplicate column / duplicate event_type。
pub const MIGRATION_V24_SQL: &str = r#"
SELECT 1;
"#;

/// 版本 25：案件路由补齐“民事诉讼+行政诉讼”。
/// SQLite 不能原地修改 CHECK 约束，实际重建在 run_migrations 条件段中完成；
/// 这里仅推进 user_version，保证已到 v24 的真实库会进入本次修复。
pub const MIGRATION_V25_SQL: &str = r#"
SELECT 1;
"#;

/// 版本 26：PDF/OCR 页文本正式进入 FTS5 trigram 索引。
/// 真实建表、触发器和旧数据 rebuild 在条件执行段中幂等完成。
pub const MIGRATION_V26_SQL: &str = r#"
SELECT 1;
"#;

/// task_events 重建 SQL（v24）：event_type CHECK 扩展 'deleted'/'restored'（软删除审计）。
/// 仅在旧表 CHECK 不含 'deleted' 时由 run_migrations 执行；task_id 保持可空
/// （继承 v11 的 recursion_gap 形态），索引与 FK 完整重建。12 步重建，临时关 FK。
const TASK_EVENTS_REBUILD_V24_SQL: &str = r#"
PRAGMA foreign_keys=OFF;

DROP TABLE IF EXISTS task_events_v24;

CREATE TABLE task_events_v24 (
  id              TEXT PRIMARY KEY,
  task_id         TEXT REFERENCES tasks(id) ON DELETE CASCADE,
  event_type      TEXT NOT NULL CHECK(event_type IN (
    'created','completed','deferred','snoozed','reminded',
    'overdue','escalated','cancelled','moved','recursion_gap',
    'deleted','restored'
  )),
  occurred_at     TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  payload         TEXT,  -- JSON
  actor           TEXT DEFAULT 'user' CHECK(actor IN ('user','ai','system'))
);

INSERT INTO task_events_v24 (id, task_id, event_type, occurred_at, payload, actor)
SELECT id, task_id, event_type, occurred_at, payload, actor FROM task_events;

DROP TABLE task_events;
ALTER TABLE task_events_v24 RENAME TO task_events;

CREATE INDEX IF NOT EXISTS idx_task_events_task ON task_events(task_id);
CREATE INDEX IF NOT EXISTS idx_task_events_type ON task_events(event_type);
CREATE INDEX IF NOT EXISTS idx_task_events_time ON task_events(occurred_at);

PRAGMA foreign_keys=ON;
"#;

/// v23b 条件重建：旧库 decisions.entity_type CHECK 枚举缺 'recommendation'
/// （首页 AI 建议反馈 recordDecision 以 recommendation 为实体类型，旧库必拒）。
/// decisions 无 FTS 依赖，12 步重建即可；需重建索引与 updated_at 触发器。
pub const DECISIONS_REBUILD_V23B_SQL: &str = r#"
PRAGMA foreign_keys=OFF;

DROP TABLE IF EXISTS decisions_v23b;

CREATE TABLE decisions_v23b (
  id              TEXT PRIMARY KEY,
  entity_type     TEXT NOT NULL CHECK(entity_type IN ('case','client','task','knowledge','recommendation')),
  entity_id       TEXT NOT NULL,
  decision_type   TEXT NOT NULL CHECK(decision_type IN (
    'appeal','settle','accept','refuse','other',
    'recommend_today','recommend_priority','recommend_estimate',
    'recommend_schedule','recommend_action','recommend_followup'
  )),
  decision        TEXT NOT NULL,
  basis           TEXT,
  ai_advice       TEXT,
  ai_model        TEXT,
  source_ref      TEXT,
  status          TEXT DEFAULT 'proposed' CHECK(status IN ('proposed','confirmed','rejected','voided')),
  recursive_checked INTEGER DEFAULT 0 CHECK(recursive_checked IN (0,1)),
  confirmed_at    TEXT,
  review_due      TEXT,
  reviewed_at     TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

INSERT INTO decisions_v23b (rowid, id, entity_type, entity_id, decision_type, decision, basis,
  ai_advice, ai_model, source_ref, status, recursive_checked, confirmed_at, review_due, reviewed_at,
  created_at, updated_at)
SELECT rowid, id, entity_type, entity_id, decision_type, decision, basis,
  ai_advice, ai_model, source_ref, status, recursive_checked, confirmed_at, review_due, reviewed_at,
  created_at, updated_at
FROM decisions;

DROP TABLE decisions;
ALTER TABLE decisions_v23b RENAME TO decisions;

CREATE INDEX IF NOT EXISTS idx_decisions_entity ON decisions(entity_type, entity_id);
CREATE INDEX IF NOT EXISTS idx_decisions_status ON decisions(status);

CREATE TRIGGER IF NOT EXISTS trg_decisions_updated
AFTER UPDATE ON decisions FOR EACH ROW
BEGIN
  UPDATE decisions SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

PRAGMA foreign_keys=ON;
"#;

/// v23 条件重建：旧库的 knowledge_items 带有 category CHECK 枚举（法律分类），
/// 会拒绝笔记本分类（reference/inspiration/...）与后续任何新分类。
/// 按 SQLite 12 步重建：保 rowid（FTS external-content 依赖），临时关 FK 避免
/// DROP 隐式 DELETE 触发 knowledge_versions/knowledge_relations 的 ON DELETE CASCADE，
/// 重建索引与四个触发器。
pub const KNOWLEDGE_ITEMS_REBUILD_V23_SQL: &str = r#"
PRAGMA foreign_keys=OFF;

DROP TABLE IF EXISTS knowledge_items_v23;

CREATE TABLE knowledge_items_v23 (
  id            TEXT PRIMARY KEY,
  title         TEXT NOT NULL,
  category      TEXT NOT NULL DEFAULT 'other',
  content       TEXT NOT NULL,
  tags          TEXT,
  source_type   TEXT,
  source_id     TEXT,
  linked_case_id TEXT REFERENCES cases(id) ON DELETE SET NULL,
  law_name      TEXT,
  article_no    TEXT,
  effective_date TEXT,
  status        TEXT DEFAULT 'current',
  parent_id     TEXT,
  block_type    TEXT DEFAULT 'page',
  created_at    TEXT DEFAULT (datetime('now','localtime')),
  updated_at    TEXT DEFAULT (datetime('now','localtime'))
);

INSERT INTO knowledge_items_v23 (rowid, id, title, category, content, tags, source_type, source_id,
  linked_case_id, law_name, article_no, effective_date, status, parent_id, block_type, created_at, updated_at)
SELECT rowid, id, title, category, content, tags, source_type, source_id,
  linked_case_id, law_name, article_no, effective_date, status, parent_id, block_type, created_at, updated_at
FROM knowledge_items;

DROP TABLE knowledge_items;
ALTER TABLE knowledge_items_v23 RENAME TO knowledge_items;

-- FTS5 external-content 表在内容表被 DROP 后内部状态会损坏（实测报
-- "database disk image is malformed"），必须一并丢弃重建并重灌索引。
DROP TABLE IF EXISTS knowledge_fts;
CREATE VIRTUAL TABLE knowledge_fts USING fts5(
  title, content, tags,
  content=knowledge_items, content_rowid=rowid
);
INSERT INTO knowledge_fts(knowledge_fts) VALUES('rebuild');

CREATE INDEX IF NOT EXISTS idx_knowledge_category ON knowledge_items(category);
CREATE INDEX IF NOT EXISTS idx_knowledge_case ON knowledge_items(linked_case_id);
CREATE INDEX IF NOT EXISTS idx_knowledge_law ON knowledge_items(law_name);
CREATE INDEX IF NOT EXISTS idx_knowledge_parent ON knowledge_items(parent_id);

CREATE TRIGGER IF NOT EXISTS trg_knowledge_ai AFTER INSERT ON knowledge_items BEGIN
  INSERT INTO knowledge_fts(rowid, title, content, tags)
  VALUES (new.rowid, new.title, new.content, new.tags);
END;
CREATE TRIGGER IF NOT EXISTS trg_knowledge_ad AFTER DELETE ON knowledge_items BEGIN
  INSERT INTO knowledge_fts(knowledge_fts, rowid, title, content, tags)
  VALUES ('delete', old.rowid, old.title, old.content, old.tags);
END;
CREATE TRIGGER IF NOT EXISTS trg_knowledge_au AFTER UPDATE ON knowledge_items BEGIN
  INSERT INTO knowledge_fts(knowledge_fts, rowid, title, content, tags)
  VALUES ('delete', old.rowid, old.title, old.content, old.tags);
  INSERT INTO knowledge_fts(rowid, title, content, tags)
  VALUES (new.rowid, new.title, new.content, new.tags);
END;
CREATE TRIGGER IF NOT EXISTS trg_knowledge_updated
AFTER UPDATE ON knowledge_items FOR EACH ROW
BEGIN
  UPDATE knowledge_items SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

PRAGMA foreign_keys=ON;
"#;

pub const MIGRATION_V22_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS whiteboard_edges (
  id             TEXT PRIMARY KEY,
  whiteboard_id  TEXT NOT NULL REFERENCES whiteboards(id) ON DELETE CASCADE,
  source_node_id TEXT NOT NULL REFERENCES fact_nodes(id) ON DELETE CASCADE,
  target_node_id TEXT NOT NULL REFERENCES fact_nodes(id) ON DELETE CASCADE,
  created_at     TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_wb_edges_board ON whiteboard_edges(whiteboard_id);
"#;

/// 版本 21：本地文档智能流水线。原文件只读，所有 OCR/PDF/索引结果均为衍生件。
pub const MIGRATION_V21_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS document_processing_jobs (
  id                    TEXT PRIMARY KEY,
  file_id               TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
  source_sha256         TEXT NOT NULL,
  status                TEXT NOT NULL DEFAULT 'queued'
                        CHECK(status IN ('queued','running','completed','failed','cancelled')),
  engine                TEXT NOT NULL DEFAULT 'ovisocr2+ppocrv5',
  model_version         TEXT,
  current_page          INTEGER NOT NULL DEFAULT 0,
  total_pages           INTEGER NOT NULL DEFAULT 0,
  progress              REAL NOT NULL DEFAULT 0 CHECK(progress >= 0 AND progress <= 1),
  searchable_pdf_path   TEXT,
  page_ir_path          TEXT,
  markdown_path         TEXT,
  error_code            TEXT,
  error_message         TEXT,
  created_at            TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  started_at            TEXT,
  completed_at          TEXT,
  updated_at            TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_document_jobs_file ON document_processing_jobs(file_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_document_jobs_status ON document_processing_jobs(status, created_at);

CREATE TABLE IF NOT EXISTS document_pages (
  job_id                TEXT NOT NULL REFERENCES document_processing_jobs(id) ON DELETE CASCADE,
  file_id               TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
  page_number           INTEGER NOT NULL CHECK(page_number > 0),
  width                 REAL,
  height                REAL,
  plain_text            TEXT NOT NULL DEFAULT '',
  markdown              TEXT NOT NULL DEFAULT '',
  regions_json          TEXT NOT NULL DEFAULT '[]',
  confidence            REAL,
  created_at            TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY(job_id, page_number)
);
CREATE INDEX IF NOT EXISTS idx_document_pages_file_page ON document_pages(file_id, page_number);

CREATE VIRTUAL TABLE IF NOT EXISTS document_pages_fts USING fts5(
  plain_text,
  markdown,
  content=document_pages,
  content_rowid=rowid,
  tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS trg_document_pages_ai AFTER INSERT ON document_pages BEGIN
  INSERT INTO document_pages_fts(rowid, plain_text, markdown)
  VALUES (new.rowid, new.plain_text, new.markdown);
END;
CREATE TRIGGER IF NOT EXISTS trg_document_pages_ad AFTER DELETE ON document_pages BEGIN
  INSERT INTO document_pages_fts(document_pages_fts, rowid, plain_text, markdown)
  VALUES ('delete', old.rowid, old.plain_text, old.markdown);
END;
CREATE TRIGGER IF NOT EXISTS trg_document_pages_au AFTER UPDATE ON document_pages BEGIN
  INSERT INTO document_pages_fts(document_pages_fts, rowid, plain_text, markdown)
  VALUES ('delete', old.rowid, old.plain_text, old.markdown);
  INSERT INTO document_pages_fts(rowid, plain_text, markdown)
  VALUES (new.rowid, new.plain_text, new.markdown);
END;
"#;

/// 版本 20: 全球对标灵感落地（2026-09-01）
/// Defer Date / 通知中心 / 期限规则留痕 / 跨模块双链 / 对象化实体 / Smart Rules / 事实白板
pub const MIGRATION_V20_SQL: &str = r#"
-- ============================================================
-- W2: tasks 推迟日（OmniFocus Defer Date）
-- 注：ALTER 在 run_migrations 末尾的条件补列段幂等执行（本 SQL 仅承载建表）
-- ============================================================

-- ============================================================
-- W2: 应用内通知中心（Linear 式 Inbox-Zero：处理即消失）
-- ============================================================
CREATE TABLE IF NOT EXISTS notifications (
  id           TEXT PRIMARY KEY,
  type         TEXT NOT NULL,              -- reminder/system/ai/ocr/smart_rule 等
  title        TEXT NOT NULL,
  body         TEXT,
  payload_json TEXT,                        -- 跳转上下文（task_id/case_id/file_id 等）
  created_at   TEXT DEFAULT (datetime('now','localtime')),
  read_at      TEXT,
  dismissed_at TEXT                         -- 非空即已从通知中心消失
);
CREATE INDEX IF NOT EXISTS idx_notifications_active
  ON notifications(dismissed_at, created_at);

-- ============================================================
-- W3: 期限规则变更留痕（LawToolBox 式可审计）
-- ============================================================
CREATE TABLE IF NOT EXISTS deadline_rule_audit (
  id          TEXT PRIMARY KEY,
  rule_id     TEXT NOT NULL,
  action      TEXT NOT NULL CHECK(action IN ('create','update','toggle','delete')),
  before_json TEXT,
  after_json  TEXT,
  actor       TEXT NOT NULL DEFAULT 'user',
  created_at  TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_deadline_rule_audit_rule ON deadline_rule_audit(rule_id);

-- ============================================================
-- W4: 通用跨模块双链（Hookmark/Obsidian 式；内部 ID 引用，重命名不断链）
-- ============================================================
CREATE TABLE IF NOT EXISTS links (
  id          TEXT PRIMARY KEY,
  source_type TEXT NOT NULL,               -- doc/knowledge/task/case/file
  source_id   TEXT NOT NULL,
  target_type TEXT NOT NULL,               -- file/knowledge/task/case/doc
  target_id   TEXT NOT NULL,
  anchor      TEXT,                         -- 目标定位：如 PDF 页码 "page:12"
  label       TEXT,
  created_at  TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_links_source ON links(source_type, source_id);
CREATE INDEX IF NOT EXISTS idx_links_target ON links(target_type, target_id);

-- ============================================================
-- W6: 对象化实体（Capacities 式单一事实源）
-- ============================================================
CREATE TABLE IF NOT EXISTS persons (
  id          TEXT PRIMARY KEY,
  kind        TEXT NOT NULL CHECK(kind IN ('judge','client','opposing_counsel','court','contact')),
  name        TEXT NOT NULL,
  org         TEXT,                         -- 所属机构（律所/法院/公司）
  phone       TEXT,
  email       TEXT,
  preferences TEXT,                         -- 偏好/注意事项（如法官偏好）
  notes       TEXT,
  created_at  TEXT DEFAULT (datetime('now','localtime')),
  updated_at  TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_persons_kind ON persons(kind);

CREATE TABLE IF NOT EXISTS case_persons (
  id         TEXT PRIMARY KEY,
  case_id    TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  person_id  TEXT NOT NULL REFERENCES persons(id) ON DELETE CASCADE,
  role       TEXT,                          -- 本案角色（如"主审法官"）
  created_at TEXT DEFAULT (datetime('now','localtime')),
  UNIQUE(case_id, person_id, role)
);
CREATE INDEX IF NOT EXISTS idx_case_persons_case ON case_persons(case_id);
CREATE INDEX IF NOT EXISTS idx_case_persons_person ON case_persons(person_id);

-- ============================================================
-- W5: Smart Rules（DEVONthink 式本地自动化）
-- 注：case_files.ocr_text 的 ALTER 在条件补列段幂等执行
-- ============================================================
CREATE TABLE IF NOT EXISTS smart_rules (
  id             TEXT PRIMARY KEY,
  name           TEXT NOT NULL,
  enabled        INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
  match_field    TEXT NOT NULL CHECK(match_field IN ('filename','ocr_text')),
  match_pattern  TEXT NOT NULL,             -- 子串匹配（大小写不敏感）
  action_type    TEXT NOT NULL CHECK(action_type IN ('set_category','mark_urgent','add_keyword')),
  action_payload TEXT NOT NULL,             -- category 值 / 关键词文本
  created_at     TEXT DEFAULT (datetime('now','localtime')),
  updated_at     TEXT DEFAULT (datetime('now','localtime'))
);

-- ============================================================
-- W7: 事实白板（LiquidText 式事实节点网络）
-- ============================================================
CREATE TABLE IF NOT EXISTS whiteboards (
  id         TEXT PRIMARY KEY,
  case_id    TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  name       TEXT NOT NULL,
  created_at TEXT DEFAULT (datetime('now','localtime')),
  updated_at TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_whiteboards_case ON whiteboards(case_id);

CREATE TABLE IF NOT EXISTS fact_nodes (
  id            TEXT PRIMARY KEY,
  whiteboard_id TEXT NOT NULL REFERENCES whiteboards(id) ON DELETE CASCADE,
  file_id       TEXT REFERENCES case_files(id) ON DELETE SET NULL,
  page          INTEGER,                    -- 出处页码
  excerpt       TEXT NOT NULL,              -- 摘录原文
  note          TEXT,                       -- 律师批注
  x             REAL NOT NULL DEFAULT 0,
  y             REAL NOT NULL DEFAULT 0,
  created_at    TEXT DEFAULT (datetime('now','localtime')),
  updated_at    TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_fact_nodes_board ON fact_nodes(whiteboard_id);

CREATE TABLE IF NOT EXISTS whiteboard_edges (
  id             TEXT PRIMARY KEY,
  whiteboard_id  TEXT NOT NULL REFERENCES whiteboards(id) ON DELETE CASCADE,
  source_node_id TEXT NOT NULL REFERENCES fact_nodes(id) ON DELETE CASCADE,
  target_node_id TEXT NOT NULL REFERENCES fact_nodes(id) ON DELETE CASCADE,
  created_at     TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_wb_edges_board ON whiteboard_edges(whiteboard_id);
"#;

/// 版本 2: inbox v2.1 — 重建 inbox_items、扩展 cases/tasks、新增推荐/命名表
pub const MIGRATION_V2_SQL: &str = r#"
-- ============================================================
-- inbox_items 重建（扩展 status CHECK + 新增字段）
-- ============================================================
CREATE TABLE IF NOT EXISTS inbox_items_new (
  id              TEXT PRIMARY KEY,
  source_type     TEXT NOT NULL CHECK(source_type IN ('file','email','sms','note','paste','imap')),
  source_path     TEXT,
  source_url      TEXT,
  source_time     TEXT,
  title           TEXT,
  content_text    TEXT,
  content_html    TEXT,
  ai_category     TEXT,
  ai_confidence   REAL,
  ai_extracted    TEXT,
  ai_suggested_case_id TEXT,
  status          TEXT NOT NULL DEFAULT 'pending'
                  CHECK(status IN ('pending','processed','filed','archived','ignored','dismissed')),
  user_category   TEXT,
  linked_case_id  TEXT REFERENCES cases(id) ON DELETE SET NULL,
  filed_to        TEXT,
  filed_as        TEXT,
  knowledge_mark  INTEGER DEFAULT 0 CHECK(knowledge_mark IN (0,1,2)),
  parent_id       TEXT REFERENCES inbox_items(id),
  quick_category  TEXT,
  quick_confidence REAL,
  ai_analyzed     INTEGER DEFAULT 0,
  copy_progress   INTEGER,
  file_hash       TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  processed_at    TEXT
);

INSERT INTO inbox_items_new (
  id, source_type, source_path, source_url, title,
  content_text, content_html, ai_category, ai_confidence, ai_extracted,
  ai_suggested_case_id, status, user_category, linked_case_id,
  filed_to, filed_as, knowledge_mark, created_at, processed_at
)
SELECT
  id, source_type, source_path, source_url, title,
  content_text, content_html, ai_category, ai_confidence, ai_extracted,
  ai_suggested_case_id,
  CASE status
    WHEN 'processing' THEN 'pending'
    WHEN 'dismissed'  THEN 'ignored'
    ELSE status
  END,
  user_category, linked_case_id,
  filed_to, filed_as, knowledge_mark, created_at, processed_at
FROM inbox_items;

DROP TABLE inbox_items;
ALTER TABLE inbox_items_new RENAME TO inbox_items;

CREATE INDEX IF NOT EXISTS idx_inbox_status ON inbox_items(status);
CREATE INDEX IF NOT EXISTS idx_inbox_category ON inbox_items(ai_category);
CREATE INDEX IF NOT EXISTS idx_inbox_case ON inbox_items(linked_case_id);

-- ============================================================
-- cases 表新增 folder_name / display_name
-- ============================================================
ALTER TABLE cases ADD COLUMN folder_name TEXT;
ALTER TABLE cases ADD COLUMN display_name TEXT;

-- ============================================================
-- tasks 表新增 inbox_source_id
-- ============================================================
ALTER TABLE tasks ADD COLUMN inbox_source_id TEXT REFERENCES inbox_items(id);

-- ============================================================
-- inbox_recommendations 表
-- ============================================================
CREATE TABLE IF NOT EXISTS inbox_recommendations (
  id              TEXT PRIMARY KEY,
  inbox_item_id   TEXT NOT NULL REFERENCES inbox_items(id) ON DELETE CASCADE,
  action          TEXT NOT NULL,
  target_case_id  TEXT,
  target_folder   TEXT,
  reason          TEXT,
  confidence      REAL,
  accepted        INTEGER,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_inbox_rec_item ON inbox_recommendations(inbox_item_id);

-- ============================================================
-- file_naming_rules 表
-- ============================================================
CREATE TABLE IF NOT EXISTS file_naming_rules (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  template    TEXT NOT NULL,
  pattern     TEXT NOT NULL,
  is_default  INTEGER DEFAULT 0,
  created_at  TEXT DEFAULT (datetime('now','localtime')),
  updated_at  TEXT DEFAULT (datetime('now','localtime'))
);

INSERT OR IGNORE INTO file_naming_rules (id, name, template, pattern, is_default)
VALUES ('rule-default', '四段式', 'four_segment', '{case_no}_{client}_{user}_{date}', 1);
"#;

/// 版本 3: 飞书同步增强 — 字段元数据、链接缓存、公式缓存列、配置表
pub const MIGRATION_V3_SQL: &str = r#"
-- ============================================================
-- 飞书字段元数据表 (§5.1)
-- ============================================================
CREATE TABLE IF NOT EXISTS feishu_field_meta (
  id              TEXT PRIMARY KEY,
  table_id        TEXT NOT NULL,
  table_name      TEXT NOT NULL,
  field_id        TEXT NOT NULL,
  field_name      TEXT NOT NULL,
  field_type      INTEGER NOT NULL,
  ui_type         TEXT NOT NULL,
  is_primary      INTEGER DEFAULT 0,
  formula_expression TEXT,
  property_json   TEXT,
  local_table     TEXT,
  local_column    TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime')),
  UNIQUE(table_id, field_id)
);

CREATE INDEX IF NOT EXISTS idx_feishu_meta_table ON feishu_field_meta(table_id);

CREATE TRIGGER IF NOT EXISTS trg_feishu_meta_updated
AFTER UPDATE ON feishu_field_meta FOR EACH ROW
BEGIN
  UPDATE feishu_field_meta SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- 飞书链接缓存 (§5.2)
-- ============================================================
CREATE TABLE IF NOT EXISTS feishu_link_cache (
  id              TEXT PRIMARY KEY,
  source_table    TEXT NOT NULL,
  source_field    TEXT NOT NULL,
  source_record   TEXT NOT NULL,
  target_table    TEXT NOT NULL,
  target_record   TEXT NOT NULL,
  link_type       TEXT NOT NULL DEFAULT 'duplex'
                  CHECK(link_type IN ('duplex','single')),
  synced_at       TEXT DEFAULT (datetime('now','localtime')),
  UNIQUE(source_table, source_field, source_record, target_record)
);

-- ============================================================
-- 飞书配置表 (§5.6)
-- ============================================================
CREATE TABLE IF NOT EXISTS feishu_base_config (
  id              TEXT PRIMARY KEY,
  app_token       TEXT NOT NULL,
  base_name       TEXT,
  table_mappings  TEXT NOT NULL,
  sync_direction  TEXT DEFAULT 'bidirectional'
                  CHECK(sync_direction IN ('pull_only','push_only','bidirectional')),
  last_full_sync  TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

-- ============================================================
-- cases 表新增公式缓存列 (§5.3)
-- ============================================================
ALTER TABLE cases ADD COLUMN formula_case_status TEXT;
ALTER TABLE cases ADD COLUMN formula_defense_deadline TEXT;
ALTER TABLE cases ADD COLUMN formula_estimated_trial_limit TEXT;
ALTER TABLE cases ADD COLUMN formula_petitioner_first TEXT;
ALTER TABLE cases ADD COLUMN formula_petitioner_supp TEXT;
ALTER TABLE cases ADD COLUMN formula_petitioner_reply TEXT;
ALTER TABLE cases ADD COLUMN formula_patentee_statement TEXT;
ALTER TABLE cases ADD COLUMN formula_patentee_supp TEXT;

-- ============================================================
-- hearings 表新增公式缓存列 (§5.3)
-- ============================================================
ALTER TABLE hearings ADD COLUMN formula_status TEXT;

-- ============================================================
-- tasks 表新增公式缓存列 (§5.3)
-- ============================================================
ALTER TABLE tasks ADD COLUMN formula_days_until_deadline TEXT;

-- ============================================================
-- cases 表新增关联案件 ID (§5.5)
-- ============================================================
ALTER TABLE cases ADD COLUMN related_case_ids TEXT;
"#;

/// 版本 4: 飞书通用同步 v3.0 — 连接管理、表结构缓存、字段映射
pub const MIGRATION_V4_SQL: &str = r#"
-- 飞书连接配置
CREATE TABLE IF NOT EXISTS feishu_connections (
    id              TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    app_id          TEXT NOT NULL,
    app_secret      TEXT NOT NULL,
    app_token       TEXT,
    base_name       TEXT,
    status          TEXT DEFAULT 'disconnected'
                    CHECK(status IN ('connected','disconnected','error')),
    last_sync_at    TEXT,
    created_at      TEXT DEFAULT (datetime('now','localtime')),
    updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE TRIGGER IF NOT EXISTS trg_feishu_connections_updated
AFTER UPDATE ON feishu_connections FOR EACH ROW
BEGIN
    UPDATE feishu_connections SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- 飞书表结构缓存
CREATE TABLE IF NOT EXISTS feishu_tables (
    id              TEXT PRIMARY KEY,
    connection_id   TEXT NOT NULL REFERENCES feishu_connections(id) ON DELETE CASCADE,
    table_id        TEXT NOT NULL,
    table_name      TEXT NOT NULL,
    field_count     INTEGER,
    record_count    INTEGER,
    revision        INTEGER,
    synced_at       TEXT DEFAULT (datetime('now','localtime')),
    UNIQUE(connection_id, table_id)
);

-- 飞书字段定义缓存
CREATE TABLE IF NOT EXISTS feishu_fields (
    id              TEXT PRIMARY KEY,
    table_id        TEXT NOT NULL,
    field_id        TEXT NOT NULL,
    field_name      TEXT NOT NULL,
    field_type      INTEGER NOT NULL,
    type_name       TEXT NOT NULL,
    is_primary      INTEGER DEFAULT 0,
    property_json   TEXT,
    formula_expr    TEXT,
    created_at      TEXT DEFAULT (datetime('now','localtime')),
    UNIQUE(table_id, field_id)
);

-- 字段映射表（连接飞书和本地的桥梁）
CREATE TABLE IF NOT EXISTS feishu_field_mappings (
    id              TEXT PRIMARY KEY,
    connection_id   TEXT NOT NULL REFERENCES feishu_connections(id) ON DELETE CASCADE,
    feishu_table_id TEXT NOT NULL,
    feishu_field_id TEXT NOT NULL,
    feishu_field_name TEXT NOT NULL,
    feishu_field_type INTEGER NOT NULL,
    local_table     TEXT NOT NULL,
    local_column    TEXT NOT NULL,
    transform_rule  TEXT,
    sync_direction  TEXT DEFAULT 'bidirectional'
                    CHECK(sync_direction IN ('pull_only','push_only','bidirectional','none')),
    is_formula      INTEGER DEFAULT 0,
    is_link         INTEGER DEFAULT 0,
    is_lookup       INTEGER DEFAULT 0,
    created_at      TEXT DEFAULT (datetime('now','localtime')),
    updated_at      TEXT DEFAULT (datetime('now','localtime')),
    UNIQUE(connection_id, feishu_table_id, feishu_field_id)
);

CREATE TRIGGER IF NOT EXISTS trg_feishu_field_mappings_updated
AFTER UPDATE ON feishu_field_mappings FOR EACH ROW
BEGIN
    UPDATE feishu_field_mappings SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;
"#;

/// 版本 5: 多通道提醒系统 + 任务模板
pub const MIGRATION_V5_SQL: &str = r#"
-- ============================================================
-- 提醒规则
-- ============================================================
CREATE TABLE IF NOT EXISTS reminder_rules (
    id              TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    trigger_type    TEXT NOT NULL
                    CHECK(trigger_type IN (
                        'deadline_before',
                        'deadline_on',
                        'deadline_after',
                        'hearing_before',
                        'task_due',
                        'task_overdue'
                    )),
    trigger_value   INTEGER,
    channels        TEXT NOT NULL,
    message_template TEXT,
    case_types      TEXT,
    enabled         INTEGER DEFAULT 1,
    created_at      TEXT DEFAULT (datetime('now','localtime'))
);

-- ============================================================
-- 提醒日志
-- ============================================================
CREATE TABLE IF NOT EXISTS reminder_log (
    id              TEXT PRIMARY KEY,
    rule_id         TEXT NOT NULL REFERENCES reminder_rules(id),
    case_id         TEXT,
    task_id         TEXT,
    channel         TEXT NOT NULL,
    message         TEXT NOT NULL,
    level           TEXT CHECK(level IN ('R1','R2','R3','R4')),
    status          TEXT DEFAULT 'sent'
                    CHECK(status IN ('sent','failed','snoozed','deferred')),
    sent_at         TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_reminder_log_rule ON reminder_log(rule_id);
CREATE INDEX IF NOT EXISTS idx_reminder_log_sent ON reminder_log(sent_at);

-- ============================================================
-- 任务模板
-- ============================================================
CREATE TABLE IF NOT EXISTS task_templates (
    id              TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    trigger_type    TEXT,
    tasks_json      TEXT NOT NULL,
    case_types      TEXT,
    enabled         INTEGER DEFAULT 1,
    created_at      TEXT DEFAULT (datetime('now','localtime'))
);

-- ============================================================
-- tasks 表新增 feishu_task_id 列
-- ============================================================
ALTER TABLE tasks ADD COLUMN feishu_task_id TEXT;

-- ============================================================
-- AI 自我进化偏好库 (Sprint 1)
-- ============================================================
CREATE TABLE IF NOT EXISTS ai_preferences (
    id              TEXT PRIMARY KEY,
    module          TEXT NOT NULL,
    prompt_used     TEXT NOT NULL,
    user_input      TEXT,
    ai_output       TEXT,
    action_taken    TEXT CHECK(action_taken IN ('accepted', 'rejected', 'modified')),
    created_at      TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_ai_pref_module ON ai_preferences(module);

-- ============================================================
-- 默认提醒规则
-- ============================================================
INSERT INTO reminder_rules (id, name, trigger_type, trigger_value, channels) VALUES
('rule-1', '期限前7天提醒', 'deadline_before', 7, '["feishu_message"]'),
('rule-2', '期限前3天紧急提醒', 'deadline_before', 3, '["local","feishu_message","feishu_task"]'),
('rule-3', '期限当天强提醒', 'deadline_on', 0, '["local","system","feishu_message","feishu_task"]'),
('rule-4', '开庭前7天准备提醒', 'hearing_before', 7, '["feishu_message"]'),
('rule-5', '开庭前1天最终提醒', 'hearing_before', 1, '["local","system","feishu_message","feishu_task"]'),
('rule-6', '任务到期提醒', 'task_due', 0, '["local","feishu_message"]');
"#;

/// 版本 6: 动态字段系统 + 跨类型筛选视图
pub const MIGRATION_V6_SQL: &str = r#"
-- ============================================================
-- 动态字段分组
-- ============================================================
CREATE TABLE IF NOT EXISTS field_groups (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT,
    case_types TEXT,   -- JSON: ["专利无效"] or null for all
    court_levels TEXT, -- JSON: ["国知局"] or null for all
    sort_order INTEGER DEFAULT 0,
    created_at TEXT DEFAULT (datetime('now','localtime'))
);

CREATE TABLE IF NOT EXISTS field_group_items (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES field_groups(id) ON DELETE CASCADE,
    column_name TEXT NOT NULL,
    label TEXT NOT NULL,
    field_type TEXT NOT NULL DEFAULT 'text',
    options TEXT,  -- JSON: for select type
    required INTEGER DEFAULT 0,
    sort_order INTEGER DEFAULT 0,
    UNIQUE(group_id, column_name)
);

CREATE INDEX IF NOT EXISTS idx_field_group_items_group ON field_group_items(group_id);

-- 预置字段分组（中国专利法）
INSERT INTO field_groups (id, name, description, case_types, sort_order) VALUES
('fg-common', '通用字段', '所有案件类型通用', NULL, 0),
('fg-invalidation', '专利无效专用', '无效宣告案件专用字段', '["专利无效"]', 1),
('fg-infringement', '专利侵权专用', '侵权诉讼案件专用字段', '["专利侵权","侵害发明专利权","侵害实用新型专利权"]', 2),
('fg-administrative', '行政诉讼专用', '行政诉讼案件专用字段', '["专利行政","行政诉讼"]', 3);

-- 通用字段
INSERT INTO field_group_items (id, group_id, column_name, label, field_type, sort_order) VALUES
('fgi-c1', 'fg-common', 'case_name', '案件名称', 'text', 0),
('fgi-c2', 'fg-common', 'case_no', '案号', 'text', 1),
('fgi-c3', 'fg-common', 'client_name', '客户名称', 'text', 2),
('fgi-c4', 'fg-common', 'opponent_name', '对方名称', 'text', 3),
('fgi-c5', 'fg-common', 'our_role', '我方诉讼地位', 'select', 4),
('fgi-c6', 'fg-common', 'opponent_role', '对方诉讼地位', 'select', 5),
('fgi-c7', 'fg-common', 'court', '审理机关', 'select', 6),
('fgi-c8', 'fg-common', 'case_level', '审级', 'select', 7),
('fgi-c9', 'fg-common', 'attorneys', '办案人', 'text', 8),
('fgi-c10', 'fg-common', 'filing_date', '立案时间', 'date', 9),
('fgi-c11', 'fg-common', 'trial_date', '开庭/口审', 'date', 10),
('fgi-c12', 'fg-common', 'notes', '备注', 'textarea', 11);

-- 专利无效专用字段
INSERT INTO field_group_items (id, group_id, column_name, label, field_type, sort_order) VALUES
('fgi-i1', 'fg-invalidation', 'petitioner_first_invalid', '请求人首次无效时间', 'date', 0),
('fgi-i2', 'fg-invalidation', 'petitioner_received_date', '请求人收到专利权人意见时间', 'date', 1),
('fgi-i3', 'fg-invalidation', 'patentee_received_date', '专利权人收到受通时间', 'date', 2),
('fgi-i4', 'fg-invalidation', 'patentee_received_supp_date', '专利权人收到补充意见时间', 'date', 3),
('fgi-i5', 'fg-invalidation', 'formula_petitioner_first', '请求人首次无效（公式）', 'date', 4),
('fgi-i6', 'fg-invalidation', 'formula_petitioner_supp', '请求人补充意见期限（公式）', 'date', 5),
('fgi-i7', 'fg-invalidation', 'formula_petitioner_reply', '请求人答复意见期限（公式）', 'date', 6),
('fgi-i8', 'fg-invalidation', 'formula_patentee_statement', '专利权人陈述意见期限（公式）', 'date', 7),
('fgi-i9', 'fg-invalidation', 'formula_patentee_supp', '专利权人补充意见时间（公式）', 'date', 8);

-- 专利侵权专用字段
INSERT INTO field_group_items (id, group_id, column_name, label, field_type, sort_order) VALUES
('fgi-n1', 'fg-infringement', 'complaint_received_date', '收到起诉状时间', 'date', 0),
('fgi-n2', 'fg-infringement', 'formula_defense_deadline', '提交答辩状期间（公式）', 'date', 1),
('fgi-n3', 'fg-infringement', 'procedure_type', '诉讼程序', 'select', 2),
('fgi-n4', 'fg-infringement', 'stay_date', '裁定中止日', 'date', 3),
('fgi-n5', 'fg-infringement', 'formula_estimated_trial_limit', '预估审限（公式）', 'date', 4),
('fgi-n6', 'fg-infringement', 'patent_name', '专利名称', 'text', 5),
('fgi-n7', 'fg-infringement', 'patent_app_no', '专利申请号', 'text', 6);

-- 行政诉讼专用字段
INSERT INTO field_group_items (id, group_id, column_name, label, field_type, sort_order) VALUES
('fgi-a1', 'fg-administrative', 'relief_deadline', '救济期限', 'date', 0),
('fgi-a2', 'fg-administrative', 'verdict_type', '判决/裁定', 'select', 1),
('fgi-a3', 'fg-administrative', 'verdict_date', '判决日期', 'date', 2);

-- ============================================================
-- 跨类型统一筛选视图
-- ============================================================
CREATE VIEW IF NOT EXISTS v_case_unified AS
SELECT
    c.id,
    c.case_name,
    c.case_no,
    c.client_name,
    c.cause_action,
    c.track,
    c.case_status AS status,
    c.court,
    c.case_level,
    c.attorneys AS operator,
    c.trial_date,
    c.filing_date,
    -- 统一期限：取每种类型对应的期限字段
    COALESCE(
        CASE WHEN c.cause_action LIKE '%无效%' THEN c.formula_petitioner_supp END,
        CASE WHEN c.cause_action LIKE '%侵权%' OR c.cause_action LIKE '%侵害%' THEN c.formula_defense_deadline END,
        CASE WHEN c.cause_action LIKE '%行政%' THEN c.relief_deadline END,
        c.formula_estimated_trial_limit
    ) AS next_deadline,
    -- 统一庭审日期
    c.trial_date AS next_hearing,
    c.updated_at
FROM cases c;
"#;

/// 版本 7: 案件文件夹模板系统
pub const MIGRATION_V7_SQL: &str = r#"
-- ============================================================
-- 案件文件夹模板
-- ============================================================
CREATE TABLE IF NOT EXISTS case_folder_templates (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    case_type TEXT NOT NULL,
    is_builtin INTEGER DEFAULT 0,
    directories_json TEXT NOT NULL,
    file_naming_json TEXT,
    created_at TEXT DEFAULT (datetime('now','localtime'))
);

ALTER TABLE cases ADD COLUMN folder_template_id TEXT;

-- 内置模板
INSERT INTO case_folder_templates (id, name, case_type, is_builtin, directories_json) VALUES
('tpl-litigation', '诉讼案件（默认）', 'litigation', 1, '[{"id":"01","name":"委托材料","desc":"委托合同、授权书、身份证明"},{"id":"02","name":"案件分析","desc":"案件分析、争议焦点、诉讼策略"},{"id":"03","name":"法律研究","desc":"法条检索、判例研究"},{"id":"04","name":"客户提供","desc":"客户提供的所有材料"},{"id":"05","name":"证据材料","desc":"证据清单、质证意见"},{"id":"06","name":"法律文书","desc":"起诉状、答辩状、代理词"},{"id":"07","name":"对方提交","desc":"对方当事人提交的材料"},{"id":"08","name":"法院文书","desc":"传票、判决书、裁定书、送达文书"},{"id":"09","name":"庭审材料","desc":"庭审笔录、庭后分析"},{"id":"10","name":"综合报告","desc":"进展报告、客户汇报"},{"id":"11","name":"其他","desc":"辅助性参考材料"}]'),
('tpl-patent', '专利案件（默认）', 'patent', 1, '[{"id":"01","name":"委托材料","desc":"代理委托书、合同、工作记录"},{"id":"02","name":"申请清单","desc":"拟申请专利清单"},{"id":"03","name":"客户提供","desc":"技术交底书、现有技术资料"},{"id":"04","name":"律师工作","desc":"检索报告、分析、申请规划"},{"id":"05","name":"申请文件","desc":"请求书、说明书、权利要求书"},{"id":"06","name":"国知局文件","desc":"受理通知书、审查意见、授权通知"},{"id":"07","name":"对方提交","desc":"对方意见、无效请求"},{"id":"08","name":"证据材料","desc":"证据清单、对比文件"},{"id":"09","name":"财务","desc":"代理费发票、官费凭证"}]'),
('tpl-trademark', '商标案件（默认）', 'trademark', 1, '[{"id":"01","name":"委托材料","desc":"委托书、合同、工作记录"},{"id":"02","name":"商标图样","desc":"商标图样、设计稿"},{"id":"03","name":"申请文件","desc":"申请书、商品清单"},{"id":"04","name":"律师工作","desc":"检索报告、分析、策略"},{"id":"05","name":"官方文书","desc":"受理通知书、驳回决定"},{"id":"06","name":"商标注册证","desc":"注册证、续展证明"},{"id":"07","name":"证据材料","desc":"异议/无效证据"},{"id":"08","name":"对方提交","desc":"对方意见、答辩"},{"id":"09","name":"财务","desc":"代理费发票、官费凭证"}]'),
('tpl-consultation', '咨询/其他（默认）', 'consultation', 1, '[{"id":"01","name":"客户材料","desc":"客户提供的所有材料"},{"id":"02","name":"工作文件","desc":"律师工作产出"},{"id":"03","name":"其他","desc":"辅助性材料"}]');

-- 文件命名默认设置
INSERT OR IGNORE INTO settings (key, value) VALUES
('folder_naming_date_format', '"YYYY-MM-DD"'),
('folder_naming_case_no_format', '"{case_no}_{short_id}"'),
('folder_naming_file_format', '"{date}_{category}_{case_no}_{hash}.{ext}"');
"#;

/// 版本 8: 双轨状态机 + 审级历程 + 批量处理队列
pub const MIGRATION_V8_SQL: &str = r#"
-- ============================================================
-- cases 表：双轨状态机字段
-- ============================================================
ALTER TABLE cases ADD COLUMN case_route TEXT NOT NULL DEFAULT '民事诉讼'
  CHECK(case_route IN ('民事诉讼','专利无效','行政诉讼','民事诉讼+专利无效','民事诉讼+行政诉讼','专利无效+行政诉讼','三轨并行','其他'));

ALTER TABLE cases ADD COLUMN civil_status TEXT DEFAULT 'intake'
  CHECK(civil_status IN ('intake','filed','pre_hearing','in_trial','settled','awaiting_verdict','verdict_issued','appeal_period','second_instance','second_verdict','retrial','enforcement','suspended','closed'));

ALTER TABLE cases ADD COLUMN invalidation_status TEXT
  CHECK(invalidation_status IN ('preparing','filed','pre_oral','oral_done','awaiting_decision','decision_issued'));

ALTER TABLE cases ADD COLUMN admin_status TEXT
  CHECK(admin_status IN ('filed','pre_hearing','in_trial','awaiting_verdict','verdict_issued','second_instance','closed'));

-- 无效程序新增日期
ALTER TABLE cases ADD COLUMN invalidation_decision_date TEXT;
ALTER TABLE cases ADD COLUMN invalidation_decision_type TEXT;

-- 行政诉讼新增日期
ALTER TABLE cases ADD COLUMN admin_filing_date TEXT;
ALTER TABLE cases ADD COLUMN admin_verdict_date TEXT;
ALTER TABLE cases ADD COLUMN admin_trial2_date TEXT;

-- 新增索引
CREATE INDEX IF NOT EXISTS idx_cases_route ON cases(case_route);
CREATE INDEX IF NOT EXISTS idx_cases_civil_status ON cases(civil_status);
CREATE INDEX IF NOT EXISTS idx_cases_invalidation_status ON cases(invalidation_status);
CREATE INDEX IF NOT EXISTS idx_cases_admin_status ON cases(admin_status);

-- ============================================================
-- 审级历程表
-- ============================================================
CREATE TABLE IF NOT EXISTS case_track_history (
  id          TEXT PRIMARY KEY,
  case_id     TEXT NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
  track       TEXT NOT NULL CHECK(track IN ('民事诉讼','专利无效','行政诉讼')),
  from_status TEXT,
  to_status   TEXT NOT NULL,
  changed_at  TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  source      TEXT NOT NULL DEFAULT 'manual' CHECK(source IN ('manual','auto','ai')),
  note        TEXT
);

CREATE INDEX IF NOT EXISTS idx_track_history_case ON case_track_history(case_id, track);

-- ============================================================
-- 收件箱批量处理字段
-- ============================================================
ALTER TABLE inbox_items ADD COLUMN retry_count INTEGER DEFAULT 0;
ALTER TABLE inbox_items ADD COLUMN last_error TEXT;
ALTER TABLE inbox_items ADD COLUMN processing_started_at TEXT;

-- 扩展 status CHECK（保留现有值，新增 processing/failed）
-- 注意：SQLite 不支持 ALTER CHECK，需要重建表
CREATE TABLE IF NOT EXISTS inbox_items_v8 (
  id              TEXT PRIMARY KEY,
  source_type     TEXT NOT NULL CHECK(source_type IN ('file','email','sms','note','paste','imap')),
  source_path     TEXT,
  source_url      TEXT,
  source_time     TEXT,
  title           TEXT,
  content_text    TEXT,
  content_html    TEXT,
  ai_category     TEXT,
  ai_confidence   REAL,
  ai_extracted    TEXT,
  ai_suggested_case_id TEXT,
  status          TEXT NOT NULL DEFAULT 'pending'
                  CHECK(status IN ('pending','processing','processed','filed','archived','ignored','dismissed','failed')),
  user_category   TEXT,
  linked_case_id  TEXT REFERENCES cases(id) ON DELETE SET NULL,
  filed_to        TEXT,
  filed_as        TEXT,
  knowledge_mark  INTEGER DEFAULT 0 CHECK(knowledge_mark IN (0,1,2)),
  parent_id       TEXT REFERENCES inbox_items(id),
  quick_category  TEXT,
  quick_confidence REAL,
  ai_analyzed     INTEGER DEFAULT 0,
  copy_progress   INTEGER,
  file_hash       TEXT,
  retry_count     INTEGER DEFAULT 0,
  last_error      TEXT,
  processing_started_at TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  processed_at    TEXT
);

INSERT INTO inbox_items_v8 (
  id, source_type, source_path, source_url, title,
  content_text, content_html, ai_category, ai_confidence, ai_extracted,
  ai_suggested_case_id, status, user_category, linked_case_id,
  filed_to, filed_as, knowledge_mark, parent_id, quick_category,
  quick_confidence, ai_analyzed, copy_progress, file_hash,
  created_at, processed_at
)
SELECT
  id, source_type, source_path, source_url, title,
  content_text, content_html, ai_category, ai_confidence, ai_extracted,
  ai_suggested_case_id, status, user_category, linked_case_id,
  filed_to, filed_as, knowledge_mark, parent_id, quick_category,
  quick_confidence, ai_analyzed, copy_progress, file_hash,
  created_at, processed_at
FROM inbox_items;

DROP TABLE inbox_items;
ALTER TABLE inbox_items_v8 RENAME TO inbox_items;

CREATE INDEX IF NOT EXISTS idx_inbox_status ON inbox_items(status);
CREATE INDEX IF NOT EXISTS idx_inbox_category ON inbox_items(ai_category);
CREATE INDEX IF NOT EXISTS idx_inbox_case ON inbox_items(linked_case_id);

-- 知识库 law_name 索引在 run_migrations 中条件创建（旧 DB 可能缺少该列）

-- 处理队列视图
CREATE VIEW IF NOT EXISTS v_inbox_queue AS
SELECT id, title, source_type, content_text, source_path, retry_count
FROM inbox_items
WHERE status IN ('pending', 'failed')
ORDER BY
  CASE source_type
    WHEN 'manual' THEN 1
    WHEN 'paste' THEN 2
    WHEN 'file' THEN 3
    WHEN 'email' THEN 4
    WHEN 'imap' THEN 5
    WHEN 'sms' THEN 6
    WHEN 'note' THEN 7
    ELSE 8
  END,
  created_at ASC;
"#;

/// 版本 9: GTD 化改造 — 任务/案件 GTD 字段 + 领域 + 智伴/审计新表
pub const MIGRATION_V9_SQL: &str = r#"
-- ============================================================
-- 领域表（areas）—— 长期业务方向
-- ============================================================
CREATE TABLE IF NOT EXISTS areas (
  id              TEXT PRIMARY KEY,
  name            TEXT NOT NULL UNIQUE,
  description     TEXT,
  icon            TEXT,
  sort_order      INTEGER DEFAULT 0,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE TRIGGER IF NOT EXISTS trg_areas_updated
AFTER UPDATE ON areas FOR EACH ROW
BEGIN
  UPDATE areas SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- 种子数据：默认领域
INSERT OR IGNORE INTO areas (id, name, description, sort_order) VALUES
  ('area-patent-litigation', '专利诉讼', '专利侵权、无效等诉讼业务', 1),
  ('area-patent-invalidation', '专利无效', '专利无效宣告程序', 2),
  ('area-admin-litigation', '行政诉讼', '行政诉讼业务', 3),
  ('area-advisory', '顾问咨询', '常年顾问、法律咨询', 4);

-- ============================================================
-- tasks 表：GTD 化字段
-- ============================================================
-- 任务类型
ALTER TABLE tasks ADD COLUMN task_type TEXT DEFAULT 'action'
  CHECK(task_type IN ('action','waiting','delegated','someday'));

-- 时间双轨
ALTER TABLE tasks ADD COLUMN start_date TEXT;
ALTER TABLE tasks ADD COLUMN due_date TEXT;

-- 等待/委派
ALTER TABLE tasks ADD COLUMN waiting_for TEXT;
ALTER TABLE tasks ADD COLUMN follow_up_date TEXT;

-- 上下文
ALTER TABLE tasks ADD COLUMN context TEXT;

-- 旗标
ALTER TABLE tasks ADD COLUMN flagged INTEGER DEFAULT 0 CHECK(flagged IN (0,1));

-- 顺序项目
ALTER TABLE tasks ADD COLUMN sequential INTEGER DEFAULT 0 CHECK(sequential IN (0,1));
ALTER TABLE tasks ADD COLUMN blocked INTEGER DEFAULT 0 CHECK(blocked IN (0,1));
ALTER TABLE tasks ADD COLUMN sequence_order INTEGER DEFAULT 0;

-- 时间桶
ALTER TABLE tasks ADD COLUMN start_bucket TEXT DEFAULT 'anytime'
  CHECK(start_bucket IN ('inbox','anytime','someday','today'));

-- Today 排序
ALTER TABLE tasks ADD COLUMN today_index INTEGER DEFAULT 0;

-- 时间预估/实际
ALTER TABLE tasks ADD COLUMN estimated_minutes INTEGER;
ALTER TABLE tasks ADD COLUMN actual_minutes INTEGER;

-- 缓存标志
ALTER TABLE tasks ADD COLUMN is_overdue INTEGER DEFAULT 0 CHECK(is_overdue IN (0,1));
ALTER TABLE tasks ADD COLUMN due_soon INTEGER DEFAULT 0 CHECK(due_soon IN (0,1));

-- 回顾
ALTER TABLE tasks ADD COLUMN last_review_date TEXT;
ALTER TABLE tasks ADD COLUMN next_review_date TEXT;

-- 关联
ALTER TABLE tasks ADD COLUMN area_id TEXT REFERENCES areas(id);
ALTER TABLE tasks ADD COLUMN knowledge_id TEXT REFERENCES knowledge_items(id);

-- 更新时间
ALTER TABLE tasks ADD COLUMN updated_at TEXT DEFAULT (datetime('now','localtime'));

-- 新增索引
CREATE INDEX IF NOT EXISTS idx_tasks_type ON tasks(task_type);
CREATE INDEX IF NOT EXISTS idx_tasks_start_date ON tasks(start_date);
CREATE INDEX IF NOT EXISTS idx_tasks_due_date ON tasks(due_date);
CREATE INDEX IF NOT EXISTS idx_tasks_bucket ON tasks(start_bucket);
CREATE INDEX IF NOT EXISTS idx_tasks_flagged ON tasks(flagged);
CREATE INDEX IF NOT EXISTS idx_tasks_blocked ON tasks(blocked);
CREATE INDEX IF NOT EXISTS idx_tasks_overdue ON tasks(is_overdue);
CREATE INDEX IF NOT EXISTS idx_tasks_area ON tasks(area_id);

-- tasks updated_at 触发器
CREATE TRIGGER IF NOT EXISTS trg_tasks_updated
AFTER UPDATE ON tasks FOR EACH ROW
BEGIN
  UPDATE tasks SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- cases 表：GTD 化字段
-- ============================================================
-- 顺序项目
ALTER TABLE cases ADD COLUMN sequential INTEGER DEFAULT 1 CHECK(sequential IN (0,1));
ALTER TABLE cases ADD COLUMN next_action_id TEXT REFERENCES tasks(id);

-- 统计缓存
ALTER TABLE cases ADD COLUMN overdue_task_count INTEGER DEFAULT 0;
ALTER TABLE cases ADD COLUMN remaining_task_count INTEGER DEFAULT 0;

-- 回顾
ALTER TABLE cases ADD COLUMN next_review_date TEXT;

-- 客户/领域关联
ALTER TABLE cases ADD COLUMN client_id TEXT REFERENCES clients(id);
ALTER TABLE cases ADD COLUMN area_id TEXT REFERENCES areas(id);

-- 案件类型（计算/探索/成长）
ALTER TABLE cases ADD COLUMN case_type TEXT DEFAULT 'exploratory'
  CHECK(case_type IN ('computational','exploratory','growth'));

-- 案件目标（30字内）
ALTER TABLE cases ADD COLUMN case_goal TEXT;

-- 新增索引
CREATE INDEX IF NOT EXISTS idx_cases_sequential ON cases(sequential);
CREATE INDEX IF NOT EXISTS idx_cases_next_action ON cases(next_action_id);
CREATE INDEX IF NOT EXISTS idx_cases_review_date ON cases(next_review_date);
CREATE INDEX IF NOT EXISTS idx_cases_client_id ON cases(client_id);
CREATE INDEX IF NOT EXISTS idx_cases_area_id ON cases(area_id);
CREATE INDEX IF NOT EXISTS idx_cases_case_type ON cases(case_type);

-- ============================================================
-- 行为事件表（task_events）—— 学习数据
-- ============================================================
CREATE TABLE IF NOT EXISTS task_events (
  id              TEXT PRIMARY KEY,
  task_id         TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  event_type      TEXT NOT NULL CHECK(event_type IN (
    'created','completed','deferred','snoozed','reminded',
    'overdue','escalated','cancelled','moved'
  )),
  occurred_at     TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  payload         TEXT,  -- JSON
  actor           TEXT DEFAULT 'user' CHECK(actor IN ('user','ai','system'))
);

CREATE INDEX IF NOT EXISTS idx_task_events_task ON task_events(task_id);
CREATE INDEX IF NOT EXISTS idx_task_events_type ON task_events(event_type);
CREATE INDEX IF NOT EXISTS idx_task_events_time ON task_events(occurred_at);

-- ============================================================
-- 决策记录表（decisions）
-- ============================================================
CREATE TABLE IF NOT EXISTS decisions (
  id              TEXT PRIMARY KEY,
  entity_type     TEXT NOT NULL CHECK(entity_type IN ('case','client','task','knowledge','recommendation')),
  entity_id       TEXT NOT NULL,
  decision_type   TEXT NOT NULL CHECK(decision_type IN (
    'appeal','settle','accept','refuse','other',
    'recommend_today','recommend_priority','recommend_estimate',
    'recommend_schedule','recommend_action','recommend_followup'
  )),
  decision        TEXT NOT NULL,
  basis           TEXT,  -- JSON: 决策依据
  ai_advice       TEXT,  -- AI 建议留档
  ai_model        TEXT,
  source_ref      TEXT,  -- JSON: 依据来源
  status          TEXT DEFAULT 'proposed' CHECK(status IN ('proposed','confirmed','rejected','voided')),
  recursive_checked INTEGER DEFAULT 0 CHECK(recursive_checked IN (0,1)),
  confirmed_at    TEXT,
  review_due      TEXT,
  reviewed_at     TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_decisions_entity ON decisions(entity_type, entity_id);
CREATE INDEX IF NOT EXISTS idx_decisions_type ON decisions(decision_type);
CREATE INDEX IF NOT EXISTS idx_decisions_status ON decisions(status);

CREATE TRIGGER IF NOT EXISTS trg_decisions_updated
AFTER UPDATE ON decisions FOR EACH ROW
BEGIN
  UPDATE decisions SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- AI 审计表（ai_runs + ai_context_items）
-- ============================================================
CREATE TABLE IF NOT EXISTS ai_runs (
  id              TEXT PRIMARY KEY,
  provider        TEXT NOT NULL,
  model           TEXT NOT NULL,
  purpose         TEXT NOT NULL,
  prompt_version  TEXT,
  status          TEXT DEFAULT 'pending' CHECK(status IN ('pending','running','completed','failed')),
  input_hash      TEXT,
  output_hash     TEXT,
  job_id          TEXT,
  error_message   TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  completed_at    TEXT
);

CREATE INDEX IF NOT EXISTS idx_ai_runs_purpose ON ai_runs(purpose);
CREATE INDEX IF NOT EXISTS idx_ai_runs_model ON ai_runs(model);
CREATE INDEX IF NOT EXISTS idx_ai_runs_status ON ai_runs(status);

CREATE TABLE IF NOT EXISTS ai_context_items (
  id              TEXT PRIMARY KEY,
  run_id          TEXT NOT NULL REFERENCES ai_runs(id) ON DELETE CASCADE,
  source_type     TEXT NOT NULL,
  source_id       TEXT NOT NULL,
  source_field    TEXT,
  content_hash    TEXT,
  snapshot_version TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_ai_context_run ON ai_context_items(run_id);

-- ============================================================
-- 领域事件表（audit_events）
-- ============================================================
CREATE TABLE IF NOT EXISTS audit_events (
  id              TEXT PRIMARY KEY,
  aggregate_type  TEXT NOT NULL,
  aggregate_id    TEXT NOT NULL,
  event_type      TEXT NOT NULL,
  payload         TEXT,  -- JSON
  actor           TEXT DEFAULT 'user' CHECK(actor IN ('user','ai','system','mcp','skill')),
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_audit_aggregate ON audit_events(aggregate_type, aggregate_id);
CREATE INDEX IF NOT EXISTS idx_audit_type ON audit_events(event_type);
CREATE INDEX IF NOT EXISTS idx_audit_time ON audit_events(created_at);

-- ============================================================
-- 报表/总结表（smart_summaries）
-- ============================================================
CREATE TABLE IF NOT EXISTS smart_summaries (
  id              TEXT PRIMARY KEY,
  summary_type    TEXT NOT NULL CHECK(summary_type IN ('daily','weekly','monthly','project','client')),
  entity_type     TEXT,  -- case/client/null
  entity_id       TEXT,
  title           TEXT NOT NULL,
  content         TEXT,  -- Markdown/JSON
  structured_data TEXT,  -- JSON: 结构化数据
  ai_model        TEXT,
  status          TEXT DEFAULT 'draft' CHECK(status IN ('draft','confirmed','archived')),
  period_start    TEXT,
  period_end      TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_summaries_type ON smart_summaries(summary_type);
CREATE INDEX IF NOT EXISTS idx_summaries_entity ON smart_summaries(entity_type, entity_id);
CREATE INDEX IF NOT EXISTS idx_summaries_period ON smart_summaries(period_start, period_end);

CREATE TRIGGER IF NOT EXISTS trg_summaries_updated
AFTER UPDATE ON smart_summaries FOR EACH ROW
BEGIN
  UPDATE smart_summaries SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- 每日统计表（daily_stats）
-- ============================================================
CREATE TABLE IF NOT EXISTS daily_stats (
  id              TEXT PRIMARY KEY,
  date            TEXT NOT NULL UNIQUE,
  task_done       INTEGER DEFAULT 0,
  task_total      INTEGER DEFAULT 0,
  overdue_count   INTEGER DEFAULT 0,
  overdue_days    INTEGER DEFAULT 0,
  hearing_count   INTEGER DEFAULT 0,
  deadline_count  INTEGER DEFAULT 0,
  waiting_overdue_3d INTEGER DEFAULT 0,
  case_transitions TEXT,  -- JSON
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_daily_stats_date ON daily_stats(date);

-- ============================================================
-- 外置记忆表（memory_entries）
-- ============================================================
CREATE TABLE IF NOT EXISTS memory_entries (
  id              TEXT PRIMARY KEY,
  layer           TEXT NOT NULL CHECK(layer IN ('l1','l2','l3')),
  content         TEXT NOT NULL,
  source_ref      TEXT,  -- JSON: 单一来源
  status          TEXT DEFAULT 'active' CHECK(status IN ('active','stale','archived')),
  confidence      REAL DEFAULT 0.5,
  ai_model        TEXT,
  last_used_at    TEXT,
  merged_from     TEXT,  -- JSON: 合并来源 ID 列表
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_memory_layer ON memory_entries(layer);
CREATE INDEX IF NOT EXISTS idx_memory_status ON memory_entries(status);
CREATE INDEX IF NOT EXISTS idx_memory_last_used ON memory_entries(last_used_at);

CREATE TRIGGER IF NOT EXISTS trg_memory_updated
AFTER UPDATE ON memory_entries FOR EACH ROW
BEGIN
  UPDATE memory_entries SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- 多来源引用表（provenance）
-- ============================================================
CREATE TABLE IF NOT EXISTS provenance (
  id              TEXT PRIMARY KEY,
  entity_type     TEXT NOT NULL,
  entity_id       TEXT NOT NULL,
  source_type     TEXT NOT NULL,
  source_id       TEXT NOT NULL,
  source_field    TEXT,
  relation        TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_provenance_entity ON provenance(entity_type, entity_id);
CREATE INDEX IF NOT EXISTS idx_provenance_source ON provenance(source_type, source_id);

-- ============================================================
-- 提醒作业表（reminder_jobs）
-- ============================================================
CREATE TABLE IF NOT EXISTS reminder_jobs (
  id                TEXT PRIMARY KEY,
  rule_id           TEXT REFERENCES reminder_rules(id),
  entity_type       TEXT NOT NULL CHECK(entity_type IN ('case','task','hearing','deadline')),
  entity_id         TEXT NOT NULL,
  channel           TEXT NOT NULL CHECK(channel IN ('local','system','calendar','email_ics','feishu_message','feishu_task')),
  executor          TEXT DEFAULT 'local' CHECK(executor IN ('local','calendar')),
  scheduled_at      TEXT NOT NULL,
  timezone          TEXT NOT NULL DEFAULT 'Asia/Shanghai',
  offset_snapshot   TEXT,
  calendar_account  TEXT,
  calendar_event_id TEXT,
  calendar_etag     TEXT,
  content           TEXT,
  masked_content    TEXT,
  due_snapshot      TEXT,
  status            TEXT DEFAULT 'pending' CHECK(status IN (
    'pending','synced','sent','delivered','read',
    'sync_failed','delivery_unknown','cancelled','dead_lettered'
  )),
  attempts          INTEGER DEFAULT 0,
  last_error        TEXT,
  next_attempt_at   TEXT,
  supersedes_id     TEXT,
  version           INTEGER DEFAULT 1,
  server_msg_id     TEXT,
  created_at        TEXT DEFAULT (datetime('now','localtime')),
  updated_at        TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_reminder_jobs_entity ON reminder_jobs(entity_type, entity_id);
CREATE INDEX IF NOT EXISTS idx_reminder_jobs_status ON reminder_jobs(status);
CREATE INDEX IF NOT EXISTS idx_reminder_jobs_scheduled ON reminder_jobs(scheduled_at);
CREATE INDEX IF NOT EXISTS idx_reminder_jobs_executor ON reminder_jobs(executor);

CREATE TRIGGER IF NOT EXISTS trg_reminder_jobs_updated
AFTER UPDATE ON reminder_jobs FOR EACH ROW
BEGIN
  UPDATE reminder_jobs SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- AI 洞察表（ai_insights）
-- ============================================================
CREATE TABLE IF NOT EXISTS ai_insights (
  id              TEXT PRIMARY KEY,
  insight_type    TEXT NOT NULL CHECK(insight_type IN ('pattern','recommendation','warning','correlation')),
  entity_type     TEXT,
  entity_id       TEXT,
  title           TEXT NOT NULL,
  content         TEXT NOT NULL,
  confidence      REAL DEFAULT 0.5,
  source_ref      TEXT,  -- JSON
  status          TEXT DEFAULT 'pending' CHECK(status IN ('pending','confirmed','rejected','archived')),
  ai_model        TEXT,
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_insights_type ON ai_insights(insight_type);
CREATE INDEX IF NOT EXISTS idx_insights_entity ON ai_insights(entity_type, entity_id);
CREATE INDEX IF NOT EXISTS idx_insights_status ON ai_insights(status);

CREATE TRIGGER IF NOT EXISTS trg_insights_updated
AFTER UPDATE ON ai_insights FOR EACH ROW
BEGIN
  UPDATE ai_insights SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

-- ============================================================
-- 更新 clients 表：添加别名归一支持
-- ============================================================
ALTER TABLE clients ADD COLUMN aliases TEXT;  -- JSON: 别名列表
ALTER TABLE clients ADD COLUMN normalized_name TEXT;
CREATE INDEX IF NOT EXISTS idx_clients_normalized ON clients(normalized_name);

-- ============================================================
-- 更新 cases 表：添加 deadline 字段别名
-- ============================================================
-- due_date 是 deadline 的别名，保持兼容
ALTER TABLE cases ADD COLUMN due_date TEXT;

-- ============================================================
-- 双路径路由表（Rule/AI 路径标记）
-- ============================================================
CREATE TABLE IF NOT EXISTS command_routes (
  command_name    TEXT PRIMARY KEY,
  route_type      TEXT NOT NULL CHECK(route_type IN ('rule','ai','hybrid')),
  description     TEXT,
  requires_confirmation INTEGER DEFAULT 0,
  min_confirm_level TEXT DEFAULT 'L1' CHECK(min_confirm_level IN ('L1','L2','L3')),
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

-- 种子数据：核心命令路由
INSERT OR IGNORE INTO command_routes (command_name, route_type, description, requires_confirmation, min_confirm_level) VALUES
  ('create_case', 'rule', '创建案件', 0, 'L1'),
  ('update_case', 'rule', '更新案件', 0, 'L1'),
  ('delete_case', 'rule', '删除案件', 1, 'L3'),
  ('create_task', 'rule', '创建任务', 0, 'L1'),
  ('update_task', 'rule', '更新任务', 0, 'L1'),
  ('toggle_task', 'rule', '完成任务', 0, 'L1'),
  ('delete_task', 'rule', '删除任务', 1, 'L3'),
  ('process_inbox_item', 'ai', '处理收件箱', 1, 'L2'),
  ('generate_writing_suggestion', 'ai', '生成写作建议', 1, 'L2'),
  ('classify_document_with_prompt', 'ai', 'AI 文档分类', 1, 'L2'),
  ('extract_info_with_prompt', 'ai', 'AI 信息提取', 1, 'L2');
"#;

/// 版本 10: Saved Filters + memory_entries status 扩展（蒸馏确认区）
pub const MIGRATION_V10_SQL: &str = r#"
-- ============================================================
-- Saved Filters（设计哲学 §9：筛选/排序/分组规则可保存复用）
-- ============================================================
CREATE TABLE IF NOT EXISTS saved_filters (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  entity_type TEXT NOT NULL,
  name        TEXT NOT NULL,
  filter_json TEXT NOT NULL,
  sort_order  INTEGER DEFAULT 0,
  created_at  TEXT DEFAULT (datetime('now','localtime')),
  updated_at  TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_saved_filters_entity ON saved_filters(entity_type);

-- ============================================================
-- memory_entries 重建：扩展 status CHECK
-- 新增 pending（待确认）/ merged（已合并）/ dismissed（已丢弃），供数据蒸馏确认区使用
-- SQLite 不支持 ALTER CHECK，按 inbox_items v8 模式重建表
-- ============================================================
DROP TABLE IF EXISTS memory_entries_v10;

CREATE TABLE memory_entries_v10 (
  id              TEXT PRIMARY KEY,
  layer           TEXT NOT NULL CHECK(layer IN ('l1','l2','l3')),
  content         TEXT NOT NULL,
  source_ref      TEXT,  -- JSON: 单一来源
  status          TEXT DEFAULT 'active'
                  CHECK(status IN ('active','stale','archived','pending','merged','dismissed')),
  confidence      REAL DEFAULT 0.5,
  ai_model        TEXT,
  last_used_at    TEXT,
  merged_from     TEXT,  -- JSON: 合并来源 ID 列表
  created_at      TEXT DEFAULT (datetime('now','localtime')),
  updated_at      TEXT DEFAULT (datetime('now','localtime'))
);

INSERT INTO memory_entries_v10 (
  id, layer, content, source_ref, status, confidence, ai_model,
  last_used_at, merged_from, created_at, updated_at
)
SELECT
  id, layer, content, source_ref, status, confidence, ai_model,
  last_used_at, merged_from, created_at, updated_at
FROM memory_entries;

DROP TABLE memory_entries;
ALTER TABLE memory_entries_v10 RENAME TO memory_entries;

CREATE INDEX IF NOT EXISTS idx_memory_layer ON memory_entries(layer);
CREATE INDEX IF NOT EXISTS idx_memory_status ON memory_entries(status);
CREATE INDEX IF NOT EXISTS idx_memory_last_used ON memory_entries(last_used_at);

CREATE TRIGGER IF NOT EXISTS trg_memory_updated
AFTER UPDATE ON memory_entries FOR EACH ROW
BEGIN
  UPDATE memory_entries SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;
"#;

/// 版本 11: 知识块级化 + 报表叙事层 + L3 递归确认
///
/// 实际变更全部在 run_migrations 的条件执行段完成（PRAGMA 探测后按需 ALTER/重建），
/// 保证迁移幂等；此常量仅作版本占位，用于把 user_version 推进到 11。
///
/// 内容：
/// - knowledge_items 加 parent_id（自引用）/ block_type（'page'/'block'/'reference'）+ parent_id 索引（§8.2）
/// - smart_summaries 加 narrative_source（'rule'/'ai'，叙事层来源标记，§11.3）
/// - task_events 重建：event_type CHECK 新增 'recursion_gap'，task_id 改为可空（§11.5）
pub const MIGRATION_V11_SQL: &str = r#"
-- v11 实际变更见 run_migrations 条件执行段（幂等）
SELECT 1;
"#;

/// 版本 13: 任务具体时间点（设计哲学 §7 时间分配：due_time HH:MM）
/// 幂等说明：ADD COLUMN 在 run_migrations 的条件补列段执行（PRAGMA 探测），
/// 此处只推进版本号，避免重复迁移时 duplicate column。
pub const MIGRATION_V13_SQL: &str = r#"
-- tasks.due_time 由条件补列段添加（幂等）
"#;

/// 版本 14: 收件箱推荐反馈（设计哲学 §10：推荐拒绝 → 学习信号）
pub const MIGRATION_V14_SQL: &str = r#"
-- ============================================================
-- inbox_feedback（收件箱推荐反馈）
-- ============================================================
CREATE TABLE IF NOT EXISTS inbox_feedback (
  id              TEXT PRIMARY KEY,
  inbox_item_id   TEXT NOT NULL REFERENCES inbox_items(id) ON DELETE CASCADE,
  action          TEXT NOT NULL,
  reason          TEXT,
  intent_json     TEXT,
  accepted        INTEGER DEFAULT 1 CHECK(accepted IN (0, 1)),
  rejected_at     TEXT DEFAULT (datetime('now','localtime')),
  created_at      TEXT DEFAULT (datetime('now','localtime'))
);

CREATE INDEX IF NOT EXISTS idx_inbox_feedback_item ON inbox_feedback(inbox_item_id);
CREATE INDEX IF NOT EXISTS idx_inbox_feedback_action ON inbox_feedback(action);
CREATE INDEX IF NOT EXISTS idx_inbox_feedback_accepted ON inbox_feedback(accepted);
"#;

/// 版本 12: MCP 写操作待确认队列（设计哲学 §11.11 安全约束）
///
/// 外部 AI 经 MCP 通道发起的写操作不直接执行，先落队等待应用内确认；
/// 确认/拒绝留痕 audit_events（actor='mcp'）。
pub const MIGRATION_V12_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS mcp_pending_writes (
  id          TEXT PRIMARY KEY,
  tool        TEXT NOT NULL,
  arguments   TEXT NOT NULL,  -- JSON
  status      TEXT NOT NULL DEFAULT 'pending'
              CHECK(status IN ('pending','approved','rejected','executed','failed')),
  result      TEXT,
  created_at  TEXT DEFAULT (datetime('now','localtime')),
  resolved_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_mcp_pending_writes_status ON mcp_pending_writes(status);
CREATE INDEX IF NOT EXISTS idx_mcp_pending_writes_created ON mcp_pending_writes(created_at);
"#;

/// task_events 重建 SQL（v11）：event_type CHECK 扩展 recursion_gap，task_id 可空
/// 仅在旧表 CHECK 不含 recursion_gap 时由 run_migrations 执行
const TASK_EVENTS_REBUILD_V11_SQL: &str = r#"
DROP TABLE IF EXISTS task_events_v11;

CREATE TABLE task_events_v11 (
  id              TEXT PRIMARY KEY,
  task_id         TEXT REFERENCES tasks(id) ON DELETE CASCADE,
  event_type      TEXT NOT NULL CHECK(event_type IN (
    'created','completed','deferred','snoozed','reminded',
    'overdue','escalated','cancelled','moved','recursion_gap'
  )),
  occurred_at     TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  payload         TEXT,  -- JSON
  actor           TEXT DEFAULT 'user' CHECK(actor IN ('user','ai','system'))
);

INSERT INTO task_events_v11 (id, task_id, event_type, occurred_at, payload, actor)
SELECT id, task_id, event_type, occurred_at, payload, actor FROM task_events;

DROP TABLE task_events;
ALTER TABLE task_events_v11 RENAME TO task_events;

CREATE INDEX IF NOT EXISTS idx_task_events_task ON task_events(task_id);
CREATE INDEX IF NOT EXISTS idx_task_events_type ON task_events(event_type);
CREATE INDEX IF NOT EXISTS idx_task_events_time ON task_events(occurred_at);
"#;

pub const MIGRATION_V15_SQL: &str = r#"
-- ============================================================
-- calendar_events（D-7 独立日程实体 · M-CAL-1）
-- 日程是独立事实源：不再降级存为任务；可关联案件/任务但非 JOIN 投影
-- ============================================================
CREATE TABLE IF NOT EXISTS calendar_events (
  id          TEXT PRIMARY KEY,
  title       TEXT NOT NULL,
  event_date  TEXT NOT NULL,              -- YYYY-MM-DD
  start_time  TEXT,                       -- HH:MM；NULL = 全天/无固定时刻
  end_time    TEXT,                       -- HH:MM
  all_day     INTEGER NOT NULL DEFAULT 0,
  color       TEXT,
  location    TEXT,
  notes       TEXT,
  case_id     TEXT REFERENCES cases(id),
  task_id     TEXT REFERENCES tasks(id),  -- 来源任务（时间块/由任务生成），可空
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_calendar_events_date ON calendar_events(event_date);
CREATE INDEX IF NOT EXISTS idx_calendar_events_case ON calendar_events(case_id);
"#;

pub const MIGRATION_V16_SQL: &str = r#"
-- ============================================================
-- A1-4 子任务 + A1-5 重复任务最小集（M-GTD-2）
-- ============================================================
-- 子任务：保持单表自引用，SQL 可直接查询层级
ALTER TABLE tasks ADD COLUMN parent_task_id TEXT REFERENCES tasks(id);

-- 重复规则（RRULE 极简子集，完成后由 toggle 生成下一实例）：
--   'daily' | 'weekdays' | 'weekly:<1-7>'(周一=1) | 'monthly:<DD>'
ALTER TABLE tasks ADD COLUMN recurrence_rule TEXT;

CREATE INDEX IF NOT EXISTS idx_tasks_parent ON tasks(parent_task_id);
"#;

pub const MIGRATION_V18_SQL: &str = r#"
-- A1-6+/序时参考：今日重点（Top-3 纪律，配合 Today Reset 整理仪式）
ALTER TABLE tasks ADD COLUMN is_focus INTEGER NOT NULL DEFAULT 0;
"#;

pub const MIGRATION_V19_SQL: &str = r#"
-- ============================================================
-- V19: 扁平化架构改造，绕过 cases 表的硬编码约束
-- ============================================================
-- ALTER TABLE cases ADD COLUMN raw_track TEXT; -- 已移至 run_migrations 中，通过条件检查保证幂等

DROP TRIGGER IF EXISTS trg_cases_to_proj_ins;
CREATE TRIGGER trg_cases_to_proj_ins
AFTER INSERT ON cases FOR EACH ROW
BEGIN
  INSERT INTO projects (id,name,kind,status,area_id,created_at,updated_at)
  VALUES (NEW.id, NEW.case_name,'legal', COALESCE(NULLIF(NEW.case_status,''),'active'), NEW.area_id, NEW.created_at, NEW.updated_at)
  ON CONFLICT(id) DO UPDATE SET name=excluded.name, status=excluded.status, updated_at=excluded.updated_at;
  INSERT INTO case_legal_details (project_id,track,case_no,internal_no,cause_action,
    client_name,our_role,opponent_name,opponent_role,opponent_firm,opponent_agent,
    court,judge_panel,clerk,attorneys,case_level,case_progress,case_result,
    patent_name,patent_app_no,procedure_type,filing_date,complaint_received_date,
    trial_date,trial2_date,trial3_date,verdict_type,verdict_date,stay_date,relief_deadline,
    petitioner_first_invalid,petitioner_supp_deadline,petitioner_submit_date,
    petitioner_received_date,petitioner_reply_deadline,
    patentee_received_date,patentee_statement_deadline,patentee_received_supp_date,
    patentee_supp_deadline,patentee_submit_supp_date,
    folder_path,last_doc_path,last_doc_at,completed_text,notes)
  VALUES (NEW.id,COALESCE(NEW.raw_track, NEW.track),NEW.case_no,NEW.internal_no,NEW.cause_action,
    NEW.client_name,NEW.our_role,NEW.opponent_name,NEW.opponent_role,NEW.opponent_firm,NEW.opponent_agent,
    NEW.court,NEW.judge_panel,NEW.clerk,NEW.attorneys,NEW.case_level,NEW.case_progress,NEW.case_result,
    NEW.patent_name,NEW.patent_app_no,NEW.procedure_type,NEW.filing_date,NEW.complaint_received_date,
    NEW.trial_date,NEW.trial2_date,NEW.trial3_date,NEW.verdict_type,NEW.verdict_date,NEW.stay_date,NEW.relief_deadline,
    NEW.petitioner_first_invalid,NEW.petitioner_supp_deadline,NEW.petitioner_submit_date,
    NEW.petitioner_received_date,NEW.petitioner_reply_deadline,
    NEW.patentee_received_date,NEW.patentee_statement_deadline,NEW.patentee_received_supp_date,
    NEW.patentee_supp_deadline,NEW.patentee_submit_supp_date,
    NEW.folder_path,NEW.last_doc_path,NEW.last_doc_at,NEW.completed_text,NEW.notes)
  ON CONFLICT(project_id) DO UPDATE SET
    track=excluded.track, case_no=excluded.case_no, internal_no=excluded.internal_no,
    cause_action=excluded.cause_action, client_name=excluded.client_name, our_role=excluded.our_role,
    opponent_name=excluded.opponent_name, opponent_role=excluded.opponent_role,
    opponent_firm=excluded.opponent_firm, opponent_agent=excluded.opponent_agent,
    court=excluded.court, judge_panel=excluded.judge_panel, clerk=excluded.clerk,
    attorneys=excluded.attorneys, case_level=excluded.case_level,
    case_progress=excluded.case_progress, case_result=excluded.case_result,
    patent_name=excluded.patent_name, patent_app_no=excluded.patent_app_no,
    procedure_type=excluded.procedure_type, filing_date=excluded.filing_date,
    complaint_received_date=excluded.complaint_received_date,
    trial_date=excluded.trial_date, trial2_date=excluded.trial2_date, trial3_date=excluded.trial3_date,
    verdict_type=excluded.verdict_type, verdict_date=excluded.verdict_date,
    stay_date=excluded.stay_date, relief_deadline=excluded.relief_deadline,
    petitioner_first_invalid=excluded.petitioner_first_invalid,
    petitioner_supp_deadline=excluded.petitioner_supp_deadline,
    petitioner_submit_date=excluded.petitioner_submit_date,
    petitioner_received_date=excluded.petitioner_received_date,
    petitioner_reply_deadline=excluded.petitioner_reply_deadline,
    patentee_received_date=excluded.patentee_received_date,
    patentee_statement_deadline=excluded.patentee_statement_deadline,
    patentee_received_supp_date=excluded.patentee_received_supp_date,
    patentee_supp_deadline=excluded.patentee_supp_deadline,
    patentee_submit_supp_date=excluded.patentee_submit_supp_date,
    folder_path=excluded.folder_path, last_doc_path=excluded.last_doc_path,
    last_doc_at=excluded.last_doc_at, completed_text=excluded.completed_text, notes=excluded.notes;
END;

DROP TRIGGER IF EXISTS trg_cases_to_proj_upd;
CREATE TRIGGER trg_cases_to_proj_upd
AFTER UPDATE ON cases FOR EACH ROW
BEGIN
  UPDATE projects SET name=NEW.case_name, status=COALESCE(NULLIF(NEW.case_status,''),'active'), updated_at=NEW.updated_at
  WHERE id=NEW.id;
  UPDATE case_legal_details SET
    track=COALESCE(NEW.raw_track, NEW.track), case_no=NEW.case_no, internal_no=NEW.internal_no,
    cause_action=NEW.cause_action, client_name=NEW.client_name, our_role=NEW.our_role,
    opponent_name=NEW.opponent_name, opponent_role=NEW.opponent_role,
    opponent_firm=NEW.opponent_firm, opponent_agent=NEW.opponent_agent,
    court=NEW.court, judge_panel=NEW.judge_panel, clerk=NEW.clerk,
    attorneys=NEW.attorneys, case_level=NEW.case_level,
    case_progress=NEW.case_progress, case_result=NEW.case_result,
    patent_name=NEW.patent_name, patent_app_no=NEW.patent_app_no,
    procedure_type=NEW.procedure_type, filing_date=NEW.filing_date,
    complaint_received_date=NEW.complaint_received_date,
    trial_date=NEW.trial_date, trial2_date=NEW.trial2_date, trial3_date=NEW.trial3_date,
    verdict_type=NEW.verdict_type, verdict_date=NEW.verdict_date,
    stay_date=NEW.stay_date, relief_deadline=NEW.relief_deadline,
    petitioner_first_invalid=NEW.petitioner_first_invalid,
    petitioner_supp_deadline=NEW.petitioner_supp_deadline,
    petitioner_submit_date=NEW.petitioner_submit_date,
    petitioner_received_date=NEW.petitioner_received_date,
    petitioner_reply_deadline=NEW.petitioner_reply_deadline,
    patentee_received_date=NEW.patentee_received_date,
    patentee_statement_deadline=NEW.patentee_statement_deadline,
    patentee_received_supp_date=NEW.patentee_received_supp_date,
    patentee_supp_deadline=NEW.patentee_supp_deadline,
    patentee_submit_supp_date=NEW.patentee_submit_supp_date,
    folder_path=NEW.folder_path, last_doc_path=NEW.last_doc_path,
    last_doc_at=NEW.last_doc_at, completed_text=NEW.completed_text, notes=NEW.notes
  WHERE project_id=NEW.id;
END;
"#;

pub const MIGRATION_V17_SQL: &str = r#"
-- ============================================================
-- A1-1/D-9 项目垂直拆表 · 阶段一（绞杀式）
-- projects 精简主表承载通用列 + case_legal_details 法律专列侧表；
-- 存量 cases 全量回填为 kind='legal'；cases 本阶段仍为法律流事实源，
-- 由触发器单向同步到 projects/case_legal_details，个人项目直写 projects。
-- ============================================================
CREATE TABLE IF NOT EXISTS projects (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  kind        TEXT NOT NULL DEFAULT 'personal' CHECK(kind IN ('legal','personal')),
  description TEXT,
  status      TEXT NOT NULL DEFAULT 'active',
  area_id     TEXT REFERENCES areas(id),
  color       TEXT,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS case_legal_details (
  project_id      TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  track           TEXT,
  case_no         TEXT,
  internal_no     TEXT,
  cause_action    TEXT,
  client_name     TEXT,
  our_role        TEXT,
  opponent_name   TEXT,
  opponent_role   TEXT,
  opponent_firm   TEXT,
  opponent_agent  TEXT,
  court           TEXT,
  judge_panel     TEXT,
  clerk           TEXT,
  attorneys       TEXT,
  case_level      TEXT,
  case_progress   TEXT,
  case_result     TEXT,
  patent_name     TEXT,
  patent_app_no   TEXT,
  procedure_type  TEXT,
  filing_date     TEXT,
  complaint_received_date TEXT,
  trial_date      TEXT,
  trial2_date     TEXT,
  trial3_date     TEXT,
  verdict_type    TEXT,
  verdict_date    TEXT,
  stay_date       TEXT,
  relief_deadline TEXT,
  petitioner_first_invalid    TEXT,
  petitioner_supp_deadline    TEXT,
  petitioner_submit_date      TEXT,
  petitioner_received_date    TEXT,
  petitioner_reply_deadline   TEXT,
  patentee_received_date      TEXT,
  patentee_statement_deadline TEXT,
  patentee_received_supp_date TEXT,
  patentee_supp_deadline      TEXT,
  patentee_submit_supp_date   TEXT,
  folder_path     TEXT,
  last_doc_path   TEXT,
  last_doc_at     TEXT,
  completed_text  TEXT,
  notes           TEXT
);

CREATE INDEX IF NOT EXISTS idx_projects_kind ON projects(kind);
CREATE INDEX IF NOT EXISTS idx_projects_area ON projects(area_id);
CREATE INDEX IF NOT EXISTS idx_cld_client ON case_legal_details(client_name);
CREATE INDEX IF NOT EXISTS idx_cld_court ON case_legal_details(court);

-- 存量回填：cases → projects(通用) + case_legal_details(法律专列)
INSERT INTO projects (id, name, kind, status, area_id, created_at, updated_at)
SELECT id, case_name, 'legal',
       COALESCE(NULLIF(case_status,''), 'active'),
       area_id,
       COALESCE(created_at, datetime('now','localtime')),
       COALESCE(updated_at, datetime('now','localtime'))
FROM cases;

INSERT INTO case_legal_details (project_id, track, case_no, internal_no, cause_action,
  client_name, our_role, opponent_name, opponent_role, opponent_firm, opponent_agent,
  court, judge_panel, clerk, attorneys, case_level, case_progress, case_result,
  patent_name, patent_app_no, procedure_type,
  filing_date, complaint_received_date, trial_date, trial2_date, trial3_date,
  verdict_type, verdict_date, stay_date, relief_deadline,
  petitioner_first_invalid, petitioner_supp_deadline, petitioner_submit_date,
  petitioner_received_date, petitioner_reply_deadline,
  patentee_received_date, patentee_statement_deadline, patentee_received_supp_date,
  patentee_supp_deadline, patentee_submit_supp_date,
  folder_path, last_doc_path, last_doc_at, completed_text, notes)
SELECT id, track, case_no, internal_no, cause_action,
  client_name, our_role, opponent_name, opponent_role, opponent_firm, opponent_agent,
  court, judge_panel, clerk, attorneys, case_level, case_progress, case_result,
  patent_name, patent_app_no, procedure_type,
  filing_date, complaint_received_date, trial_date, trial2_date, trial3_date,
  verdict_type, verdict_date, stay_date, relief_deadline,
  petitioner_first_invalid, petitioner_supp_deadline, petitioner_submit_date,
  petitioner_received_date, petitioner_reply_deadline,
  patentee_received_date, patentee_statement_deadline, patentee_received_supp_date,
  patentee_supp_deadline, patentee_submit_supp_date,
  folder_path, last_doc_path, last_doc_at, completed_text, notes
FROM cases;

-- 绞杀式同步：cases（法律流事实源）→ projects / case_legal_details
CREATE TRIGGER IF NOT EXISTS trg_cases_to_proj_ins
AFTER INSERT ON cases FOR EACH ROW
BEGIN
  INSERT INTO projects (id,name,kind,status,area_id,created_at,updated_at)
  VALUES (NEW.id, NEW.case_name,'legal', COALESCE(NULLIF(NEW.case_status,''),'active'), NEW.area_id, NEW.created_at, NEW.updated_at)
  ON CONFLICT(id) DO UPDATE SET name=excluded.name, status=excluded.status, updated_at=excluded.updated_at;
  INSERT INTO case_legal_details (project_id,track,case_no,internal_no,cause_action,
    client_name,our_role,opponent_name,opponent_role,opponent_firm,opponent_agent,
    court,judge_panel,clerk,attorneys,case_level,case_progress,case_result,
    patent_name,patent_app_no,procedure_type,filing_date,complaint_received_date,
    trial_date,trial2_date,trial3_date,verdict_type,verdict_date,stay_date,relief_deadline,
    petitioner_first_invalid,petitioner_supp_deadline,petitioner_submit_date,
    petitioner_received_date,petitioner_reply_deadline,
    patentee_received_date,patentee_statement_deadline,patentee_received_supp_date,
    patentee_supp_deadline,patentee_submit_supp_date,
    folder_path,last_doc_path,last_doc_at,completed_text,notes)
  VALUES (NEW.id,COALESCE(NEW.raw_track, NEW.track),NEW.case_no,NEW.internal_no,NEW.cause_action,
    NEW.client_name,NEW.our_role,NEW.opponent_name,NEW.opponent_role,NEW.opponent_firm,NEW.opponent_agent,
    NEW.court,NEW.judge_panel,NEW.clerk,NEW.attorneys,NEW.case_level,NEW.case_progress,NEW.case_result,
    NEW.patent_name,NEW.patent_app_no,NEW.procedure_type,NEW.filing_date,NEW.complaint_received_date,
    NEW.trial_date,NEW.trial2_date,NEW.trial3_date,NEW.verdict_type,NEW.verdict_date,NEW.stay_date,NEW.relief_deadline,
    NEW.petitioner_first_invalid,NEW.petitioner_supp_deadline,NEW.petitioner_submit_date,
    NEW.petitioner_received_date,NEW.petitioner_reply_deadline,
    NEW.patentee_received_date,NEW.patentee_statement_deadline,NEW.patentee_received_supp_date,
    NEW.patentee_supp_deadline,NEW.patentee_submit_supp_date,
    NEW.folder_path,NEW.last_doc_path,NEW.last_doc_at,NEW.completed_text,NEW.notes)
  ON CONFLICT(project_id) DO UPDATE SET
    track=excluded.track, case_no=excluded.case_no, internal_no=excluded.internal_no,
    cause_action=excluded.cause_action, client_name=excluded.client_name, our_role=excluded.our_role,
    opponent_name=excluded.opponent_name, opponent_role=excluded.opponent_role,
    opponent_firm=excluded.opponent_firm, opponent_agent=excluded.opponent_agent,
    court=excluded.court, judge_panel=excluded.judge_panel, clerk=excluded.clerk,
    attorneys=excluded.attorneys, case_level=excluded.case_level,
    case_progress=excluded.case_progress, case_result=excluded.case_result,
    patent_name=excluded.patent_name, patent_app_no=excluded.patent_app_no,
    procedure_type=excluded.procedure_type, filing_date=excluded.filing_date,
    complaint_received_date=excluded.complaint_received_date,
    trial_date=excluded.trial_date, trial2_date=excluded.trial2_date, trial3_date=excluded.trial3_date,
    verdict_type=excluded.verdict_type, verdict_date=excluded.verdict_date,
    stay_date=excluded.stay_date, relief_deadline=excluded.relief_deadline,
    petitioner_first_invalid=excluded.petitioner_first_invalid,
    petitioner_supp_deadline=excluded.petitioner_supp_deadline,
    petitioner_submit_date=excluded.petitioner_submit_date,
    petitioner_received_date=excluded.petitioner_received_date,
    petitioner_reply_deadline=excluded.petitioner_reply_deadline,
    patentee_received_date=excluded.patentee_received_date,
    patentee_statement_deadline=excluded.patentee_statement_deadline,
    patentee_received_supp_date=excluded.patentee_received_supp_date,
    patentee_supp_deadline=excluded.patentee_supp_deadline,
    patentee_submit_supp_date=excluded.patentee_submit_supp_date,
    folder_path=excluded.folder_path, last_doc_path=excluded.last_doc_path,
    last_doc_at=excluded.last_doc_at, completed_text=excluded.completed_text, notes=excluded.notes;
END;

CREATE TRIGGER IF NOT EXISTS trg_cases_to_proj_upd
AFTER UPDATE ON cases FOR EACH ROW
BEGIN
  UPDATE projects SET name=NEW.case_name,
    status=COALESCE(NULLIF(NEW.case_status,''),'active'),
    area_id=NEW.area_id, updated_at=NEW.updated_at
  WHERE id=NEW.id;
  UPDATE case_legal_details SET
    track=COALESCE(NEW.raw_track, NEW.track), case_no=NEW.case_no, internal_no=NEW.internal_no,
    cause_action=NEW.cause_action, client_name=NEW.client_name, our_role=NEW.our_role,
    opponent_name=NEW.opponent_name, opponent_role=NEW.opponent_role,
    opponent_firm=NEW.opponent_firm, opponent_agent=NEW.opponent_agent,
    court=NEW.court, judge_panel=NEW.judge_panel, clerk=NEW.clerk,
    attorneys=NEW.attorneys, case_level=NEW.case_level,
    case_progress=NEW.case_progress, case_result=NEW.case_result,
    patent_name=NEW.patent_name, patent_app_no=NEW.patent_app_no,
    procedure_type=NEW.procedure_type, filing_date=NEW.filing_date,
    complaint_received_date=NEW.complaint_received_date,
    trial_date=NEW.trial_date, trial2_date=NEW.trial2_date, trial3_date=NEW.trial3_date,
    verdict_type=NEW.verdict_type, verdict_date=NEW.verdict_date,
    stay_date=NEW.stay_date, relief_deadline=NEW.relief_deadline,
    petitioner_first_invalid=NEW.petitioner_first_invalid,
    petitioner_supp_deadline=NEW.petitioner_supp_deadline,
    petitioner_submit_date=NEW.petitioner_submit_date,
    petitioner_received_date=NEW.petitioner_received_date,
    petitioner_reply_deadline=NEW.petitioner_reply_deadline,
    patentee_received_date=NEW.patentee_received_date,
    patentee_statement_deadline=NEW.patentee_statement_deadline,
    patentee_received_supp_date=NEW.patentee_received_supp_date,
    patentee_supp_deadline=NEW.patentee_supp_deadline,
    patentee_submit_supp_date=NEW.patentee_submit_supp_date,
    folder_path=NEW.folder_path, last_doc_path=NEW.last_doc_path,
    last_doc_at=NEW.last_doc_at, completed_text=NEW.completed_text, notes=NEW.notes
  WHERE project_id=NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_cases_to_proj_del
AFTER DELETE ON cases FOR EACH ROW
BEGIN
  DELETE FROM case_legal_details WHERE project_id = OLD.id;
  DELETE FROM projects WHERE id = OLD.id;
END;
"#;

/// 执行迁移：从 from_version 之后的版本逐条应用。
///
/// 事务边界设计（SQLite 的 `PRAGMA foreign_keys` 不能在活动事务中随意切换，
/// 事务内切换是 no-op，只能在无活动事务时生效）：
/// - 进入任何事务前先把 FK 置为 OFF（表重建时 DROP 不会触发级联删除），
///   全部迁移结束后再恢复为进入前的取值；FK 的 ON/OFF 永不与事务重叠。
/// - 每个版本升级各自包裹在一个事务内：schema DDL 与 `PRAGMA user_version`
///   在同一事务里原子提交。某版本中途失败 → 该版本整体回滚，user_version
///   停在上一已提交版本，重跑时从失败版本续起（幂等且可恢复）。
/// - 条件执行段（幂等：PRAGMA 探测后按需 ALTER/重建）在单个事务内整体执行，
///   中途失败同样整体回滚，重跑自愈。
///
/// 以库内 `PRAGMA user_version` 为权威（from_version 仅作下限提示），
/// 重复调用幂等，ALTER 类迁移不会被二次执行。
#[allow(dead_code)]
pub fn run_migrations(conn: &Connection, from_version: i64) -> Result<(), anyhow::Error> {
    // 进入事务前锁定 FK 状态；表重建需要 FK=OFF，但该 PRAGMA 不能在有事务时切换，
    // 因此必须放在整个迁移过程的第一个事务之前、最后一个事务之后。
    let fk_before: bool = fk_enabled(conn)?;
    let result = (|| -> Result<(), anyhow::Error> {
        set_fk(conn, false)?;
        apply_versions(conn, MIGRATIONS, from_version)?;
        apply_conditional_segments(conn)?;
        Ok(())
    })();

    // 无论迁移成功与否都要把 FK 恢复到进入前的状态（该切换必须在事务外）。
    // 先执行恢复再传播原始结果：迁移错误优先于恢复错误。
    let restore = set_fk(conn, fk_before);
    result?;
    restore?;
    Ok(())
}

/// 读取库内 user_version。
fn current_user_version(conn: &Connection) -> Result<i64, anyhow::Error> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// 读取当前 foreign_keys 开关状态（0/1）。
fn fk_enabled(conn: &Connection) -> Result<bool, anyhow::Error> {
    let v: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
    Ok(v != 0)
}

/// 设置 foreign_keys。必须在无活动事务时调用——SQLite 规定事务内切换是 no-op。
fn set_fk(conn: &Connection, on: bool) -> Result<(), anyhow::Error> {
    conn.pragma_update(None, "foreign_keys", if on { 1 } else { 0 })?;
    Ok(())
}

/// 逐条应用版本化迁移，每条在独立事务中原子提交。
/// 某版本失败则其事务回滚，user_version 停在上一已提交版本，重跑从失败版本续起。
fn apply_versions(
    conn: &Connection,
    migrations: &[(&str, &str)],
    from_version: i64,
) -> Result<(), anyhow::Error> {
    let floor = current_user_version(conn)?.max(from_version);
    for (version, sql) in migrations {
        let v: i64 = version
            .parse()
            .map_err(|e| anyhow::anyhow!("非法迁移版本号 {version}: {e}"))?;
        if v > floor {
            apply_migration_tx(conn, sql, v)?;
            log::info!("Migration v{v} applied");
        }
    }
    Ok(())
}

/// 在单个事务内执行一条迁移 SQL 并把 user_version 原子推进到 new_version。
/// DDL 与 user_version 同事务提交：成功一起落盘，失败一起回滚。
fn apply_migration_tx(conn: &Connection, sql: &str, new_version: i64) -> Result<(), anyhow::Error> {
    // 仅拿得到 &Connection，故用 unchecked_transaction；入口保证无活动事务。
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(sql)?;
    tx.pragma_update(None, "user_version", new_version)?;
    tx.commit()?;
    Ok(())
}

fn table_columns(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
) -> Result<Vec<String>, anyhow::Error> {
    let mut stmt = tx.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(cols)
}

fn has_table_sql_containing(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    needle: &str,
) -> Result<bool, anyhow::Error> {
    let sql: Option<String> = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name=?1",
            [table],
            |r| r.get(0),
        )
        .ok();
    Ok(sql.as_deref().is_some_and(|value| value.contains(needle)))
}

fn rebuild_cases_for_route_v25(tx: &rusqlite::Transaction<'_>) -> Result<(), anyhow::Error> {
    if has_table_sql_containing(tx, "cases", "'民事诉讼+行政诉讼'")?
        && has_table_sql_containing(tx, "cases", "'其他'")?
    {
        return Ok(());
    }

    let old_columns: std::collections::HashSet<String> =
        table_columns(tx, "cases")?.into_iter().collect();
    let new_columns = [
        "id",
        "track",
        "raw_track",
        "case_name",
        "case_no",
        "internal_no",
        "cause_action",
        "client_name",
        "our_role",
        "opponent_name",
        "opponent_role",
        "opponent_firm",
        "opponent_agent",
        "court",
        "judge_panel",
        "clerk",
        "attorneys",
        "case_level",
        "case_status",
        "case_progress",
        "case_result",
        "case_goal",
        "patent_name",
        "patent_app_no",
        "procedure_type",
        "filing_date",
        "complaint_received_date",
        "trial_date",
        "trial2_date",
        "trial3_date",
        "verdict_type",
        "verdict_date",
        "stay_date",
        "relief_deadline",
        "petitioner_first_invalid",
        "petitioner_supp_deadline",
        "petitioner_submit_date",
        "petitioner_received_date",
        "petitioner_reply_deadline",
        "patentee_received_date",
        "patentee_statement_deadline",
        "patentee_received_supp_date",
        "patentee_supp_deadline",
        "patentee_submit_supp_date",
        "folder_name",
        "display_name",
        "folder_path",
        "folder_template_id",
        "last_doc_path",
        "last_doc_at",
        "completed_text",
        "notes",
        "formula_case_status",
        "formula_defense_deadline",
        "formula_estimated_trial_limit",
        "formula_petitioner_first",
        "formula_petitioner_supp",
        "formula_petitioner_reply",
        "formula_patentee_statement",
        "formula_patentee_supp",
        "related_case_ids",
        "case_route",
        "civil_status",
        "invalidation_status",
        "admin_status",
        "invalidation_decision_date",
        "invalidation_decision_type",
        "admin_filing_date",
        "admin_verdict_date",
        "admin_trial2_date",
        "sequential",
        "next_action_id",
        "overdue_task_count",
        "remaining_task_count",
        "next_review_date",
        "client_id",
        "area_id",
        "case_type",
        "due_date",
        "created_at",
        "updated_at",
    ];
    let copy_columns: Vec<&str> = new_columns
        .iter()
        .copied()
        .filter(|column| old_columns.contains(*column))
        .collect();
    if !copy_columns.contains(&"id") || !copy_columns.contains(&"case_name") {
        anyhow::bail!("cases 表结构异常，无法重建 case_route 约束");
    }
    let columns_sql = copy_columns.join(", ");

    tx.execute_batch(
        r#"
DROP TRIGGER IF EXISTS trg_cases_status_insert;
DROP TRIGGER IF EXISTS trg_cases_status_update;
DROP TRIGGER IF EXISTS trg_cases_updated;
DROP TRIGGER IF EXISTS trg_cases_ai;
DROP TRIGGER IF EXISTS trg_cases_ad;
DROP TRIGGER IF EXISTS trg_cases_au;
DROP TRIGGER IF EXISTS trg_cases_to_proj_ins;
DROP TRIGGER IF EXISTS trg_cases_to_proj_upd;
DROP TRIGGER IF EXISTS trg_cases_to_proj_del;
DROP VIEW IF EXISTS v_case_unified;
DROP TABLE IF EXISTS cases_fts;
DROP TABLE IF EXISTS cases_v25;

CREATE TABLE cases_v25 (
  id              TEXT PRIMARY KEY,
  track           TEXT NOT NULL DEFAULT 'patent_invalidation'
                  CHECK(track IN ('patent_invalidation','admin_litigation','civil_tort','other')),
  raw_track       TEXT,
  case_name       TEXT NOT NULL,
  case_no         TEXT,
  internal_no     TEXT,
  cause_action    TEXT,
  client_name     TEXT NOT NULL DEFAULT '',
  our_role        TEXT,
  opponent_name   TEXT NOT NULL DEFAULT '',
  opponent_role   TEXT,
  opponent_firm   TEXT,
  opponent_agent  TEXT,
  court           TEXT,
  judge_panel     TEXT,
  clerk           TEXT,
  attorneys       TEXT,
  case_level      TEXT CHECK(case_level IN ('一审','二审','再审','结案',NULL)),
  case_status     TEXT,
  case_progress   TEXT,
  case_result     TEXT,
  case_goal       TEXT,
  patent_name     TEXT,
  patent_app_no   TEXT,
  procedure_type  TEXT CHECK(procedure_type IN ('普通','简易',NULL)),
  filing_date     TEXT,
  complaint_received_date TEXT,
  trial_date      TEXT,
  trial2_date     TEXT,
  trial3_date     TEXT,
  verdict_type    TEXT,
  verdict_date    TEXT,
  stay_date       TEXT,
  relief_deadline TEXT,
  petitioner_first_invalid TEXT,
  petitioner_supp_deadline TEXT,
  petitioner_submit_date   TEXT,
  petitioner_received_date TEXT,
  petitioner_reply_deadline TEXT,
  patentee_received_date   TEXT,
  patentee_statement_deadline TEXT,
  patentee_received_supp_date TEXT,
  patentee_supp_deadline TEXT,
  patentee_submit_supp_date TEXT,
  folder_name     TEXT,
  display_name    TEXT,
  folder_path     TEXT,
  folder_template_id TEXT,
  last_doc_path   TEXT,
  last_doc_at     TEXT,
  completed_text  TEXT,
  notes           TEXT,
  formula_case_status TEXT,
  formula_defense_deadline TEXT,
  formula_estimated_trial_limit TEXT,
  formula_petitioner_first TEXT,
  formula_petitioner_supp TEXT,
  formula_petitioner_reply TEXT,
  formula_patentee_statement TEXT,
  formula_patentee_supp TEXT,
  related_case_ids TEXT,
  case_route TEXT NOT NULL DEFAULT '民事诉讼'
    CHECK(case_route IN ('民事诉讼','专利无效','行政诉讼','民事诉讼+专利无效','民事诉讼+行政诉讼','专利无效+行政诉讼','三轨并行','其他')),
  civil_status TEXT DEFAULT 'intake'
    CHECK(civil_status IN ('intake','filed','pre_hearing','in_trial','settled','awaiting_verdict','verdict_issued','appeal_period','second_instance','second_verdict','retrial','enforcement','suspended','closed')),
  invalidation_status TEXT
    CHECK(invalidation_status IN ('preparing','filed','pre_oral','oral_done','awaiting_decision','decision_issued')),
  admin_status TEXT
    CHECK(admin_status IN ('filed','pre_hearing','in_trial','awaiting_verdict','verdict_issued','second_instance','closed')),
  invalidation_decision_date TEXT,
  invalidation_decision_type TEXT,
  admin_filing_date TEXT,
  admin_verdict_date TEXT,
  admin_trial2_date TEXT,
  sequential INTEGER DEFAULT 1 CHECK(sequential IN (0,1)),
  next_action_id TEXT REFERENCES tasks(id),
  overdue_task_count INTEGER DEFAULT 0,
  remaining_task_count INTEGER DEFAULT 0,
  next_review_date TEXT,
  client_id TEXT REFERENCES clients(id),
  area_id TEXT REFERENCES areas(id),
  case_type TEXT DEFAULT 'exploratory' CHECK(case_type IN ('computational','exploratory','growth')),
  due_date TEXT,
  created_at TEXT DEFAULT (datetime('now','localtime')),
  updated_at TEXT DEFAULT (datetime('now','localtime'))
);
"#,
    )?;
    tx.execute_batch(&format!(
        "INSERT INTO cases_v25 ({columns_sql}) SELECT {columns_sql} FROM cases;"
    ))?;
    tx.execute_batch(
        r#"
DROP TABLE cases;
ALTER TABLE cases_v25 RENAME TO cases;

CREATE INDEX IF NOT EXISTS idx_cases_track ON cases(track);
CREATE INDEX IF NOT EXISTS idx_cases_client ON cases(client_name);
CREATE INDEX IF NOT EXISTS idx_cases_court ON cases(court);
CREATE INDEX IF NOT EXISTS idx_cases_status ON cases(case_status);
CREATE INDEX IF NOT EXISTS idx_cases_filing ON cases(filing_date);
CREATE INDEX IF NOT EXISTS idx_cases_progress ON cases(case_progress);
CREATE INDEX IF NOT EXISTS idx_cases_route ON cases(case_route);
CREATE INDEX IF NOT EXISTS idx_cases_civil_status ON cases(civil_status);
CREATE INDEX IF NOT EXISTS idx_cases_invalidation_status ON cases(invalidation_status);
CREATE INDEX IF NOT EXISTS idx_cases_admin_status ON cases(admin_status);
CREATE INDEX IF NOT EXISTS idx_cases_sequential ON cases(sequential);
CREATE INDEX IF NOT EXISTS idx_cases_next_action ON cases(next_action_id);
CREATE INDEX IF NOT EXISTS idx_cases_review_date ON cases(next_review_date);
CREATE INDEX IF NOT EXISTS idx_cases_client_id ON cases(client_id);
CREATE INDEX IF NOT EXISTS idx_cases_area_id ON cases(area_id);
CREATE INDEX IF NOT EXISTS idx_cases_case_type ON cases(case_type);

CREATE TRIGGER IF NOT EXISTS trg_cases_status_insert
AFTER INSERT ON cases FOR EACH ROW WHEN NEW.case_status IS NULL
BEGIN
  UPDATE cases SET case_status = CASE
    WHEN NEW.case_result IN ('结案','对方撤案','撤诉','解除委托') THEN '已完结'
    WHEN NEW.case_result IS NOT NULL AND NEW.case_result != '' THEN '进行中'
    ELSE '未知'
  END WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_cases_status_update
AFTER UPDATE OF case_result ON cases FOR EACH ROW
BEGIN
  UPDATE cases SET case_status = CASE
    WHEN NEW.case_result IN ('结案','对方撤案','撤诉','解除委托') THEN '已完结'
    WHEN NEW.case_result IS NOT NULL AND NEW.case_result != '' THEN '进行中'
    ELSE '未知'
  END WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_cases_updated
AFTER UPDATE ON cases FOR EACH ROW
BEGIN
  UPDATE cases SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;

CREATE VIRTUAL TABLE cases_fts USING fts5(
  case_name, case_no, client_name, opponent_name,
  patent_name, notes, content=cases, content_rowid=rowid
);
INSERT INTO cases_fts(cases_fts) VALUES('rebuild');

CREATE TRIGGER IF NOT EXISTS trg_cases_ai AFTER INSERT ON cases BEGIN
  INSERT INTO cases_fts(rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES (new.rowid, new.case_name, new.case_no, new.client_name, new.opponent_name, new.patent_name, new.notes);
END;
CREATE TRIGGER IF NOT EXISTS trg_cases_ad AFTER DELETE ON cases BEGIN
  INSERT INTO cases_fts(cases_fts, rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES ('delete', old.rowid, old.case_name, old.case_no, old.client_name, old.opponent_name, old.patent_name, old.notes);
END;
CREATE TRIGGER IF NOT EXISTS trg_cases_au AFTER UPDATE OF case_name, case_no, client_name, opponent_name, patent_name, notes ON cases
WHEN old.case_name IS NOT new.case_name OR old.case_no IS NOT new.case_no
 OR old.client_name IS NOT new.client_name OR old.opponent_name IS NOT new.opponent_name
 OR old.patent_name IS NOT new.patent_name OR old.notes IS NOT new.notes
BEGIN
  INSERT INTO cases_fts(cases_fts, rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES ('delete', old.rowid, old.case_name, old.case_no, old.client_name, old.opponent_name, old.patent_name, old.notes);
  INSERT INTO cases_fts(rowid, case_name, case_no, client_name, opponent_name, patent_name, notes)
  VALUES (new.rowid, new.case_name, new.case_no, new.client_name, new.opponent_name, new.patent_name, new.notes);
END;

CREATE VIEW IF NOT EXISTS v_case_unified AS
SELECT
    c.id, c.case_name, c.case_no, c.client_name, c.cause_action, c.track,
    c.case_status AS status, c.court, c.case_level, c.attorneys AS operator,
    c.trial_date, c.filing_date,
    COALESCE(
        CASE WHEN c.cause_action LIKE '%无效%' THEN c.formula_petitioner_supp END,
        CASE WHEN c.cause_action LIKE '%侵权%' OR c.cause_action LIKE '%侵害%' THEN c.formula_defense_deadline END,
        CASE WHEN c.cause_action LIKE '%行政%' THEN c.relief_deadline END,
        c.formula_estimated_trial_limit
    ) AS next_deadline,
    CASE WHEN EXISTS(SELECT 1 FROM hearings h WHERE h.case_id=c.id OR EXISTS(SELECT 1 FROM case_hearing_links l WHERE l.hearing_id=h.id AND l.case_id=c.id)) THEN
      (SELECT MIN(h.hearing_date) FROM hearings h WHERE (h.case_id=c.id OR EXISTS(SELECT 1 FROM case_hearing_links l WHERE l.hearing_id=h.id AND l.case_id=c.id)) AND h.lifecycle_status='scheduled' AND COALESCE(h.actual_status,'未开')!='已开' AND substr(h.hearing_date,1,10)>=date('now','localtime'))
    ELSE c.trial_date END AS next_hearing,
    c.updated_at
FROM cases c;
"#,
    )?;
    tx.execute_batch(
        r#"
CREATE TRIGGER IF NOT EXISTS trg_cases_to_proj_ins
AFTER INSERT ON cases FOR EACH ROW
BEGIN
  INSERT INTO projects (id,name,kind,status,area_id,created_at,updated_at)
  VALUES (NEW.id, NEW.case_name,'legal', COALESCE(NULLIF(NEW.case_status,''),'active'), NEW.area_id, NEW.created_at, NEW.updated_at)
  ON CONFLICT(id) DO UPDATE SET name=excluded.name, status=excluded.status, area_id=excluded.area_id, updated_at=excluded.updated_at;
  INSERT INTO case_legal_details (project_id,track,case_no,internal_no,cause_action,
    client_name,our_role,opponent_name,opponent_role,opponent_firm,opponent_agent,
    court,judge_panel,clerk,attorneys,case_level,case_progress,case_result,
    patent_name,patent_app_no,procedure_type,filing_date,complaint_received_date,
    trial_date,trial2_date,trial3_date,verdict_type,verdict_date,stay_date,relief_deadline,
    petitioner_first_invalid,petitioner_supp_deadline,petitioner_submit_date,
    petitioner_received_date,petitioner_reply_deadline,
    patentee_received_date,patentee_statement_deadline,patentee_received_supp_date,
    patentee_supp_deadline,patentee_submit_supp_date,
    folder_path,last_doc_path,last_doc_at,completed_text,notes)
  VALUES (NEW.id,COALESCE(NEW.raw_track, NEW.track),NEW.case_no,NEW.internal_no,NEW.cause_action,
    NEW.client_name,NEW.our_role,NEW.opponent_name,NEW.opponent_role,NEW.opponent_firm,NEW.opponent_agent,
    NEW.court,NEW.judge_panel,NEW.clerk,NEW.attorneys,NEW.case_level,NEW.case_progress,NEW.case_result,
    NEW.patent_name,NEW.patent_app_no,NEW.procedure_type,NEW.filing_date,NEW.complaint_received_date,
    NEW.trial_date,NEW.trial2_date,NEW.trial3_date,NEW.verdict_type,NEW.verdict_date,NEW.stay_date,NEW.relief_deadline,
    NEW.petitioner_first_invalid,NEW.petitioner_supp_deadline,NEW.petitioner_submit_date,
    NEW.petitioner_received_date,NEW.petitioner_reply_deadline,
    NEW.patentee_received_date,NEW.patentee_statement_deadline,NEW.patentee_received_supp_date,
    NEW.patentee_supp_deadline,NEW.patentee_submit_supp_date,
    NEW.folder_path,NEW.last_doc_path,NEW.last_doc_at,NEW.completed_text,NEW.notes)
  ON CONFLICT(project_id) DO UPDATE SET
    track=excluded.track, case_no=excluded.case_no, internal_no=excluded.internal_no,
    cause_action=excluded.cause_action, client_name=excluded.client_name, our_role=excluded.our_role,
    opponent_name=excluded.opponent_name, opponent_role=excluded.opponent_role,
    opponent_firm=excluded.opponent_firm, opponent_agent=excluded.opponent_agent,
    court=excluded.court, judge_panel=excluded.judge_panel, clerk=excluded.clerk,
    attorneys=excluded.attorneys, case_level=excluded.case_level,
    case_progress=excluded.case_progress, case_result=excluded.case_result,
    patent_name=excluded.patent_name, patent_app_no=excluded.patent_app_no,
    procedure_type=excluded.procedure_type, filing_date=excluded.filing_date,
    complaint_received_date=excluded.complaint_received_date,
    trial_date=excluded.trial_date, trial2_date=excluded.trial2_date, trial3_date=excluded.trial3_date,
    verdict_type=excluded.verdict_type, verdict_date=excluded.verdict_date,
    stay_date=excluded.stay_date, relief_deadline=excluded.relief_deadline,
    petitioner_first_invalid=excluded.petitioner_first_invalid,
    petitioner_supp_deadline=excluded.petitioner_supp_deadline,
    petitioner_submit_date=excluded.petitioner_submit_date,
    petitioner_received_date=excluded.petitioner_received_date,
    petitioner_reply_deadline=excluded.petitioner_reply_deadline,
    patentee_received_date=excluded.patentee_received_date,
    patentee_statement_deadline=excluded.patentee_statement_deadline,
    patentee_received_supp_date=excluded.patentee_received_supp_date,
    patentee_supp_deadline=excluded.patentee_supp_deadline,
    patentee_submit_supp_date=excluded.patentee_submit_supp_date,
    folder_path=excluded.folder_path, last_doc_path=excluded.last_doc_path,
    last_doc_at=excluded.last_doc_at, completed_text=excluded.completed_text, notes=excluded.notes;
END;

CREATE TRIGGER IF NOT EXISTS trg_cases_to_proj_upd
AFTER UPDATE ON cases FOR EACH ROW
BEGIN
  UPDATE projects SET name=NEW.case_name,
    status=COALESCE(NULLIF(NEW.case_status,''),'active'),
    area_id=NEW.area_id, updated_at=NEW.updated_at
  WHERE id=NEW.id;
  UPDATE case_legal_details SET
    track=COALESCE(NEW.raw_track, NEW.track), case_no=NEW.case_no, internal_no=NEW.internal_no,
    cause_action=NEW.cause_action, client_name=NEW.client_name, our_role=NEW.our_role,
    opponent_name=NEW.opponent_name, opponent_role=NEW.opponent_role,
    opponent_firm=NEW.opponent_firm, opponent_agent=NEW.opponent_agent,
    court=NEW.court, judge_panel=NEW.judge_panel, clerk=NEW.clerk,
    attorneys=NEW.attorneys, case_level=NEW.case_level,
    case_progress=NEW.case_progress, case_result=NEW.case_result,
    patent_name=NEW.patent_name, patent_app_no=NEW.patent_app_no,
    procedure_type=NEW.procedure_type, filing_date=NEW.filing_date,
    complaint_received_date=NEW.complaint_received_date,
    trial_date=NEW.trial_date, trial2_date=NEW.trial2_date, trial3_date=NEW.trial3_date,
    verdict_type=NEW.verdict_type, verdict_date=NEW.verdict_date,
    stay_date=NEW.stay_date, relief_deadline=NEW.relief_deadline,
    petitioner_first_invalid=NEW.petitioner_first_invalid,
    petitioner_supp_deadline=NEW.petitioner_supp_deadline,
    petitioner_submit_date=NEW.petitioner_submit_date,
    petitioner_received_date=NEW.petitioner_received_date,
    petitioner_reply_deadline=NEW.petitioner_reply_deadline,
    patentee_received_date=NEW.patentee_received_date,
    patentee_statement_deadline=NEW.patentee_statement_deadline,
    patentee_received_supp_date=NEW.patentee_received_supp_date,
    patentee_supp_deadline=NEW.patentee_supp_deadline,
    patentee_submit_supp_date=NEW.patentee_submit_supp_date,
    folder_path=NEW.folder_path, last_doc_path=NEW.last_doc_path,
    last_doc_at=NEW.last_doc_at, completed_text=NEW.completed_text, notes=NEW.notes
  WHERE project_id=NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_cases_to_proj_del
AFTER DELETE ON cases FOR EACH ROW
BEGIN
  DELETE FROM case_legal_details WHERE project_id = OLD.id;
  DELETE FROM projects WHERE id = OLD.id;
END;
"#,
    )?;

    Ok(())
}

fn ensure_document_pages_fts_v26(tx: &rusqlite::Transaction<'_>) -> Result<(), anyhow::Error> {
    let existing: i64 = tx.query_row(
        "SELECT count(*) FROM sqlite_master WHERE (type='table' AND name='document_pages_fts') OR (type='trigger' AND name IN ('trg_document_pages_ai','trg_document_pages_ad','trg_document_pages_au'))",
        [], |row| row.get(0),
    )?;
    tx.execute_batch(
        r#"
CREATE VIRTUAL TABLE IF NOT EXISTS document_pages_fts USING fts5(
  plain_text,
  markdown,
  content=document_pages,
  content_rowid=rowid,
  tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS trg_document_pages_ai AFTER INSERT ON document_pages BEGIN
  INSERT INTO document_pages_fts(rowid, plain_text, markdown)
  VALUES (new.rowid, new.plain_text, new.markdown);
END;
CREATE TRIGGER IF NOT EXISTS trg_document_pages_ad AFTER DELETE ON document_pages BEGIN
  INSERT INTO document_pages_fts(document_pages_fts, rowid, plain_text, markdown)
  VALUES ('delete', old.rowid, old.plain_text, old.markdown);
END;
CREATE TRIGGER IF NOT EXISTS trg_document_pages_au AFTER UPDATE ON document_pages BEGIN
  INSERT INTO document_pages_fts(document_pages_fts, rowid, plain_text, markdown)
  VALUES ('delete', old.rowid, old.plain_text, old.markdown);
  INSERT INTO document_pages_fts(rowid, plain_text, markdown)
  VALUES (new.rowid, new.plain_text, new.markdown);
END;
"#,
    )?;
    if existing != 4 {
        tx.execute_batch("INSERT INTO document_pages_fts(document_pages_fts) VALUES('rebuild');")?;
    }
    Ok(())
}

/// 条件执行段（幂等：PRAGMA 探测后按需 ALTER/重建），在单个事务内整体执行。
/// 任一步骤失败则整体回滚（`?` 提前返回会 Drop `tx` 触发回滚），重跑幂等自愈。
fn apply_conditional_segments(conn: &Connection) -> Result<(), anyhow::Error> {
    // 仅拿得到 &Connection，故用 unchecked_transaction；入口保证无活动事务。
    let tx = conn.unchecked_transaction()?;

    // 条件补列：cases.raw_track (v19 幂等增加)
    let has_raw_track: bool = tx
        .prepare("PRAGMA table_info(cases)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter().any(|col| col == "raw_track");
    if !has_raw_track {
        tx.execute_batch("ALTER TABLE cases ADD COLUMN raw_track TEXT;")?;
    }

    // 条件补列 + 索引：document_processing_jobs.pinned（O5 校订版本链）
    let job_columns: Vec<String> = tx
        .prepare("PRAGMA table_info(document_processing_jobs)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !job_columns.iter().any(|col| col == "pinned") {
        tx.execute_batch(
            "ALTER TABLE document_processing_jobs ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;",
        )?;
        log::info!("Added pinned column to document_processing_jobs (OCR revision pinning)");
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS idx_document_jobs_pinned ON document_processing_jobs(file_id, pinned);")?;

    // 条件补列 + 索引：knowledge_items.law_name（旧 DB 可能缺少该列）
    let has_law_name: bool = tx
        .prepare("PRAGMA table_info(knowledge_items)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter().any(|col| col == "law_name");
    if !has_law_name {
        tx.execute_batch("ALTER TABLE knowledge_items ADD COLUMN law_name TEXT;")?;
        tx.execute_batch("ALTER TABLE knowledge_items ADD COLUMN article_no TEXT;")?;
        tx.execute_batch("ALTER TABLE knowledge_items ADD COLUMN effective_date TEXT;")?;
        tx.execute_batch("ALTER TABLE knowledge_items ADD COLUMN status TEXT DEFAULT 'current';")?;
        log::info!("Added law_name/article_no/effective_date/status columns to knowledge_items");
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS idx_knowledge_law ON knowledge_items(law_name);")?;

    // 条件补列：document_pages.orientation_degrees（v46 页面方向校正）
    let page_columns: Vec<String> = tx
        .prepare("PRAGMA table_info(document_pages)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !page_columns.iter().any(|col| col == "orientation_degrees") {
        tx.execute_batch("ALTER TABLE document_pages ADD COLUMN orientation_degrees INTEGER;")?;
    }

    // 条件补列：sync_map.attempts / last_attempt_at（v44 飞书推送退避）
    let sync_map_columns: Vec<String> = tx
        .prepare("PRAGMA table_info(sync_map)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !sync_map_columns.iter().any(|col| col == "attempts") {
        tx.execute_batch("ALTER TABLE sync_map ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;")?;
    }
    if !sync_map_columns.iter().any(|col| col == "last_attempt_at") {
        tx.execute_batch("ALTER TABLE sync_map ADD COLUMN last_attempt_at TEXT;")?;
    }

    // 条件补列：reminder_log.level（R1-R4 分级，旧 DB 可能缺少该列）
    let has_reminder_level: bool = tx
        .prepare("PRAGMA table_info(reminder_log)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter().any(|col| col == "level");
    if !has_reminder_level {
        tx.execute_batch(
            "ALTER TABLE reminder_log ADD COLUMN level TEXT CHECK(level IN ('R1','R2','R3','R4'));",
        )?;
        log::info!("Added level column to reminder_log (R1-R4 classification)");
    }

    // 条件补列：ai_runs / ai_context_items 等表的索引（旧 DB 可能缺少）
    tx.execute_batch("CREATE INDEX IF NOT EXISTS idx_ai_runs_created ON ai_runs(created_at);")?;

    // ── v11 条件执行段（幂等：PRAGMA 探测后按需变更）────────────────

    // 知识块级化（§8.2）：knowledge_items.parent_id / block_type
    let ki_cols: Vec<String> = tx
        .prepare("PRAGMA table_info(knowledge_items)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    if !ki_cols.iter().any(|c| c == "parent_id") {
        tx.execute_batch("ALTER TABLE knowledge_items ADD COLUMN parent_id TEXT;")?;
        log::info!("Added parent_id column to knowledge_items (block hierarchy)");
    }
    if !ki_cols.iter().any(|c| c == "block_type") {
        tx.execute_batch("ALTER TABLE knowledge_items ADD COLUMN block_type TEXT DEFAULT 'page';")?;
        log::info!("Added block_type column to knowledge_items (page/block/reference)");
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_knowledge_parent ON knowledge_items(parent_id);",
    )?;

    // 报表叙事层（§11.3）：smart_summaries.narrative_source（'rule'/'ai'）
    let ss_cols: Vec<String> = tx
        .prepare("PRAGMA table_info(smart_summaries)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    if !ss_cols.iter().any(|c| c == "narrative_source") {
        tx.execute_batch(
            "ALTER TABLE smart_summaries ADD COLUMN narrative_source TEXT DEFAULT 'rule';",
        )?;
        log::info!("Added narrative_source column to smart_summaries (rule/ai)");
    }

    // v13：tasks.due_time（具体时间点，旧库保护）
    let task_cols: Vec<String> = tx
        .prepare("PRAGMA table_info(tasks)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    if !task_cols.iter().any(|c| c == "due_time") {
        tx.execute_batch("ALTER TABLE tasks ADD COLUMN due_time TEXT;")?;
        tx.execute_batch("CREATE INDEX IF NOT EXISTS idx_tasks_due_time ON tasks(due_time);")?;
        log::info!("Added due_time column to tasks (v13 time model)");
    }

    // v15：tasks.time_block（时间块排程，设计哲学 §7.2）
    if !task_cols.iter().any(|c| c == "time_block") {
        tx.execute_batch("ALTER TABLE tasks ADD COLUMN time_block TEXT CHECK(time_block IN ('morning','afternoon','evening','night','flex',NULL));")?;
        tx.execute_batch("CREATE INDEX IF NOT EXISTS idx_tasks_time_block ON tasks(time_block);")?;
        log::info!("Added time_block column to tasks (v15 time block scheduling)");
    }

    // L3 递归确认（§11.5）：task_events.event_type CHECK 扩展 'recursion_gap'，task_id 可空
    let te_sql: Option<String> = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'task_events'",
            [],
            |r| r.get(0),
        )
        .ok();
    if let Some(sql) = te_sql {
        if !sql.contains("recursion_gap") {
            tx.execute_batch(TASK_EVENTS_REBUILD_V11_SQL)?;
            log::info!("Rebuilt task_events with recursion_gap event type (v11)");
        }
    }

    // AI 授权提案表（阶段 1 P0-2）
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_proposals (
            id                 TEXT PRIMARY KEY,
            tool_name          TEXT NOT NULL,
            target_entity_type TEXT NOT NULL,
            target_entity_id   TEXT,
            pre_state_hash     TEXT,
            payload_json       TEXT NOT NULL,
            auth_token         TEXT NOT NULL UNIQUE,
            expires_at         TEXT NOT NULL,
            status             TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','executed','rejected','expired')),
            created_at         TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            executed_at        TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_ai_proposals_token ON ai_proposals(auth_token);
        CREATE INDEX IF NOT EXISTS idx_ai_proposals_status ON ai_proposals(status);"
    )?;

    // Phase 3: 扩展 case_files 增加 ocr_status, index_status
    let case_files_cols: Vec<String> = tx
        .prepare("PRAGMA table_info(case_files)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    if !case_files_cols.iter().any(|c| c == "ocr_status") {
        tx.execute_batch(
            "ALTER TABLE case_files ADD COLUMN ocr_status TEXT DEFAULT 'pending' CHECK(ocr_status IN ('pending','processing','completed','failed'));"
        )?;
        log::info!("Added ocr_status column to case_files (Phase 3)");
    }
    if !case_files_cols.iter().any(|c| c == "index_status") {
        tx.execute_batch(
            "ALTER TABLE case_files ADD COLUMN index_status TEXT DEFAULT 'pending' CHECK(index_status IN ('pending','processing','completed','failed'));"
        )?;
        log::info!("Added index_status column to case_files (Phase 3)");
    }

    // Phase 3: page_index_nodes 检索树
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS page_index_nodes (
            id              TEXT PRIMARY KEY,
            file_id         TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
            parent_id       TEXT REFERENCES page_index_nodes(id) ON DELETE CASCADE,
            title           TEXT NOT NULL,
            summary         TEXT,
            content         TEXT,
            level           INTEGER NOT NULL DEFAULT 0,
            page_start      INTEGER,
            page_end        INTEGER,
            created_at      TEXT DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_page_index_file ON page_index_nodes(file_id);
        CREATE INDEX IF NOT EXISTS idx_page_index_parent ON page_index_nodes(parent_id);",
    )?;

    // ── v20 条件补列段（幂等：PRAGMA 探测后按需 ALTER；裸 ALTER 进 MIGRATIONS 会在
    //    迁移中途失败重试时 duplicate column 永久卡死，遵循 v11/v13/v15 惯例）──
    let tasks_cols: Vec<String> = tx
        .prepare("PRAGMA table_info(tasks)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    if !tasks_cols.iter().any(|c| c == "defer_until") {
        tx.execute_batch("ALTER TABLE tasks ADD COLUMN defer_until TEXT;")?;
        log::info!("Added defer_until column to tasks (v20)");
    }
    if !case_files_cols.iter().any(|c| c == "ocr_text") {
        tx.execute_batch("ALTER TABLE case_files ADD COLUMN ocr_text TEXT;")?;
        log::info!("Added ocr_text column to case_files (v20)");
    }

    // v21：衍生文档指针与可诊断状态。逐列探测保证中断后重试仍幂等。
    for (column, definition) in [
        ("source_sha256", "TEXT"),
        ("searchable_pdf_path", "TEXT"),
        ("document_ir_path", "TEXT"),
        ("ocr_markdown_path", "TEXT"),
        ("ocr_engine", "TEXT"),
        ("ocr_error", "TEXT"),
    ] {
        if !case_files_cols.iter().any(|existing| existing == column) {
            tx.execute_batch(&format!(
                "ALTER TABLE case_files ADD COLUMN {} {};",
                column, definition
            ))?;
        }
    }

    // Backfill legacy index stages only after optional case-file columns exist.
    tx.execute_batch(r#"UPDATE document_processing_jobs SET index_status=COALESCE((SELECT CASE f.index_status
 WHEN 'processing' THEN 'running' WHEN 'pending' THEN 'running' WHEN 'completed' THEN 'completed'
 WHEN 'failed' THEN 'failed' ELSE 'none' END FROM case_files f WHERE f.id=file_id),'none'),
 index_error=(SELECT ocr_error FROM case_files WHERE id=file_id)
 WHERE index_status='none' AND status='completed' AND rowid=(SELECT max(j.rowid) FROM document_processing_jobs j WHERE j.file_id=document_processing_jobs.file_id);
"#)?;

    // v23：knowledge_items.category 旧 CHECK 枚举条件重建（sqlite_master 探测，幂等）。
    // 必须排在全部 knowledge_items 条件补列（law_name/parent_id/block_type）之后，
    // 保证 INSERT SELECT 的列清单在旧库上也已齐整。
    let ki_table_sql: Option<String> = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'knowledge_items'",
            [],
            |r| r.get(0),
        )
        .ok();
    if let Some(sql) = ki_table_sql {
        if sql.contains("CHECK(category") {
            tx.execute_batch(KNOWLEDGE_ITEMS_REBUILD_V23_SQL)?;
            log::info!("Rebuilt knowledge_items without category CHECK (v23)");
        }
    }

    // v23b：decisions.entity_type 旧 CHECK 缺 'recommendation' 条件重建（幂等）
    let dec_table_sql: Option<String> = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'decisions'",
            [],
            |r| r.get(0),
        )
        .ok();
    if let Some(sql) = dec_table_sql {
        if sql.contains("CHECK(entity_type IN") && !sql.contains("'recommendation'") {
            tx.execute_batch(DECISIONS_REBUILD_V23B_SQL)?;
            log::info!("Rebuilt decisions with recommendation entity_type (v23b)");
        }
    }

    // ── v24 条件补列 + 重建段（软删除落地；幂等：PRAGMA 探测后按需变更）──
    // tasks.deleted_at：软删除标记。所有任务读取默认 WHERE deleted_at IS NULL，
    // delete_task 改为 UPDATE deleted_at（而非 DELETE），restore_task 改回 NULL。
    let tasks_cols_v24: Vec<String> = tx
        .prepare("PRAGMA table_info(tasks)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    if !tasks_cols_v24.iter().any(|c| c == "deleted_at") {
        tx.execute_batch("ALTER TABLE tasks ADD COLUMN deleted_at TEXT;")?;
        log::info!("Added deleted_at column to tasks (v24 soft delete)");
    }
    // 必要索引：活跃任务（deleted_at IS NULL）是最常见的过滤谓词，普通索引足够支撑。
    tx.execute_batch("CREATE INDEX IF NOT EXISTS idx_tasks_deleted_at ON tasks(deleted_at);")?;

    // task_events.event_type CHECK 扩展 'deleted'/'restored'（v24 软删除审计留痕）。
    // 仅在旧表 CHECK 不含 'deleted' 时重建（幂等）；task_id 保持可空（继承 v11 形态）。
    let te_table_sql_v24: Option<String> = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'task_events'",
            [],
            |r| r.get(0),
        )
        .ok();
    if let Some(sql) = te_table_sql_v24 {
        if !sql.contains("'deleted'") {
            tx.execute_batch(TASK_EVENTS_REBUILD_V24_SQL)?;
            log::info!("Rebuilt task_events with deleted/restored event types (v24)");
        }
    }

    rebuild_cases_for_route_v25(&tx)?;
    ensure_document_pages_fts_v26(&tx)?;
    tx.execute_batch(r#"
CREATE TRIGGER IF NOT EXISTS trg_cases_preserve_shared_nodes
BEFORE DELETE ON cases BEGIN
  UPDATE tasks SET case_id=(SELECT min(case_id) FROM case_task_links WHERE task_id=tasks.id AND case_id!=OLD.id)
    WHERE case_id=OLD.id AND EXISTS(SELECT 1 FROM case_task_links WHERE task_id=tasks.id AND case_id!=OLD.id);
  UPDATE hearings SET case_id=(SELECT min(case_id) FROM case_hearing_links WHERE hearing_id=hearings.id AND case_id!=OLD.id)
    WHERE case_id=OLD.id AND EXISTS(SELECT 1 FROM case_hearing_links WHERE hearing_id=hearings.id AND case_id!=OLD.id);
  UPDATE case_logs SET case_id=(SELECT min(case_id) FROM case_log_links WHERE log_id=case_logs.id AND case_id!=OLD.id)
    WHERE case_id=OLD.id AND EXISTS(SELECT 1 FROM case_log_links WHERE log_id=case_logs.id AND case_id!=OLD.id);
END;
"#)?;

    let intake_columns: Vec<String> = tx
        .prepare("PRAGMA table_info(cases)")?
        .query_map([], |row| row.get(1))?
        .collect::<rusqlite::Result<_>>()?;
    for column in [
        "third_parties",
        "case_amount",
        "legal_fees",
        "fee_payment",
        "claims",
        "jurisdiction_objection",
        "external_case_no",
        "defense_deadline",
        "estimated_trial_end",
    ] {
        if !intake_columns.iter().any(|name| name == column) {
            tx.execute_batch(&format!("ALTER TABLE cases ADD COLUMN {column} TEXT;"))?;
        }
    }

    tx.commit()?;
    Ok(())
}

/// 种子数据：法定期限规则
pub fn seed_deadline_rules(conn: &Connection) -> Result<(), anyhow::Error> {
    /// 内置期限规则种子行类型
    type DeadlineRuleSeed = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        i64,
        &'static str,
        &'static str,
        &'static str,
        i32,
        Option<&'static str>,
    );

    let rules: Vec<DeadlineRuleSeed> = vec![
        // ── 专利无效（专利法实施细则算法）──
        (
            "rule-pi-001",
            "patent_invalidation",
            "专利权人陈述意见期限",
            "专利法实施细则第58条",
            "patentee_received_date",
            1,
            "calendar_month",
            "patent",
            "statutory",
            10,
            None,
        ),
        (
            "rule-pi-002",
            "patent_invalidation",
            "请求人答复意见期限",
            "专利法实施细则第58条",
            "petitioner_received_date",
            1,
            "calendar_month",
            "patent",
            "statutory",
            10,
            None,
        ),
        (
            "rule-pi-003",
            "patent_invalidation",
            "专利权人补充意见期限",
            "专利法实施细则第58条",
            "patentee_received_supp_date",
            1,
            "calendar_month",
            "patent",
            "statutory",
            10,
            None,
        ),
        (
            "rule-pi-004",
            "patent_invalidation",
            "请求人补充意见期限",
            "专利法实施细则第58条",
            "petitioner_submit_date",
            1,
            "calendar_month",
            "patent",
            "statutory",
            10,
            None,
        ),
        (
            "rule-pi-005",
            "patent_invalidation",
            "预估审限（无效）",
            "专利审查指南第4部分第3章",
            "filing_date",
            5,
            "calendar_month",
            "patent",
            "recommended",
            0,
            None,
        ),
        // ── 行政诉讼（诉讼法算法）──
        (
            "rule-al-001",
            "admin_litigation",
            "提交答辩状期间",
            "行政诉讼法第67条",
            "complaint_received_date",
            15,
            "day",
            "civil",
            "statutory",
            10,
            None,
        ),
        (
            "rule-al-002",
            "admin_litigation",
            "预估审限（简易）",
            "行政诉讼法第83条",
            "filing_date",
            45,
            "day",
            "civil",
            "recommended",
            5,
            Some("简易"),
        ),
        (
            "rule-al-003",
            "admin_litigation",
            "预估审限（普通）",
            "行政诉讼法第81条",
            "filing_date",
            6,
            "calendar_month",
            "civil",
            "recommended",
            5,
            Some("普通"),
        ),
        (
            "rule-al-004",
            "admin_litigation",
            "判决上诉期",
            "行政诉讼法第85条",
            "verdict_date",
            15,
            "day",
            "civil",
            "statutory",
            10,
            Some(r#"{"verdict_type":"判决"}"#),
        ),
        (
            "rule-al-005",
            "admin_litigation",
            "裁定上诉期",
            "行政诉讼法第85条",
            "verdict_date",
            10,
            "day",
            "civil",
            "statutory",
            10,
            Some(r#"{"verdict_type":"裁定"}"#),
        ),
        // ── 民事侵权（诉讼法算法）──
        (
            "rule-ct-001",
            "civil_tort",
            "提交答辩状期间",
            "民事诉讼法第128条",
            "complaint_received_date",
            15,
            "day",
            "civil",
            "statutory",
            10,
            None,
        ),
        (
            "rule-ct-002",
            "civil_tort",
            "预估审限（简易）",
            "民事诉讼法第164条",
            "filing_date",
            3,
            "calendar_month",
            "civil",
            "recommended",
            5,
            Some("简易"),
        ),
        (
            "rule-ct-003",
            "civil_tort",
            "预估审限（普通）",
            "民事诉讼法第152条",
            "filing_date",
            6,
            "calendar_month",
            "civil",
            "recommended",
            5,
            Some("普通"),
        ),
        (
            "rule-ct-004",
            "civil_tort",
            "判决上诉期",
            "民事诉讼法第171条",
            "verdict_date",
            15,
            "day",
            "civil",
            "statutory",
            10,
            Some(r#"{"verdict_type":"判决"}"#),
        ),
        (
            "rule-ct-005",
            "civil_tort",
            "裁定上诉期",
            "民事诉讼法第171条",
            "verdict_date",
            10,
            "day",
            "civil",
            "statutory",
            10,
            Some(r#"{"verdict_type":"裁定"}"#),
        ),
    ];

    for (id, track, name, basis, field, offset, unit, calc, source, priority, proc_type) in rules {
        conn.execute(
            "INSERT INTO deadline_rules (id, track, rule_name, legal_basis, trigger_field, offset_value, offset_unit, calc_method, deadline_source, auto_calculate, priority, procedure_types)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10, ?11)",
            params![id, track, name, basis, field, offset, unit, calc, source, priority,
                proc_type.map(|p| if p.starts_with('{') { p.to_string() } else { format!(r#"["{}"]"#, p) })],
        )?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_status_migration_keeps_fts_consistent_on_insert_update_delete() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        run_migrations(&conn, 1).unwrap();
        // Reapply just the latest migration to exercise trigger order on an existing DB.
        conn.execute_batch(MIGRATION_V37_SQL).unwrap();
        conn.execute_batch("INSERT INTO cases(id,case_name,client_name,case_result) VALUES('fts-check','Alpha','测试客户','胜诉');
            UPDATE cases SET case_result='败诉' WHERE id='fts-check';
            UPDATE cases SET case_name='Beta',notes='evidence' WHERE id='fts-check';").unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM cases_fts WHERE cases_fts MATCH 'Beta'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 1);
        conn.execute_batch("INSERT INTO cases_fts(cases_fts,rank) VALUES('integrity-check',1);
            DELETE FROM cases WHERE id='fts-check';
            INSERT INTO cases_fts(cases_fts,rank) VALUES('integrity-check',1);").unwrap();
    }

    // ---------- 事务边界 / 失败回滚 / 幂等 ----------

    /// 表是否存在（用于断言迁移回滚后未留下半迁移表）。
    fn table_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
            > 0
    }

    /// 单条迁移在事务内原子执行：失败时 schema 与 user_version 一起回滚。
    #[test]
    fn test_apply_migration_tx_rolls_back_on_failure() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();

        // 批次第一条语句成功后第二条失败 → 整个事务应回滚。
        let sql = "CREATE TABLE t (id INTEGER PRIMARY KEY);
                   INSERT INTO t (id) VALUES (1);
                   INSERT INTO t (id) VALUES (2, 'boom');"; // 列数不匹配 → 失败
        let res = apply_migration_tx(&conn, sql, 2);

        assert!(res.is_err(), "含失败语句的迁移应返回 Err");
        assert!(!table_exists(&conn, "t"), "失败迁移应整体回滚，不留下 t 表");
        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, 1, "失败迁移不应推进 user_version");
        // 连接应回到可用状态（无残留活动事务）。
        let ok: i64 = conn.query_row("SELECT 1", [], |r| r.get(0)).unwrap();
        assert_eq!(ok, 1);
    }

    /// 版本化迁移逐条事务提交：前一版本已提交，失败版本整体回滚，重跑可从失败版本续起。
    #[test]
    fn test_apply_versions_resumes_after_failed_version() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();

        let migrations: &[(&str, &str)] = &[
            ("2", "CREATE TABLE t2 (id INTEGER PRIMARY KEY);"),
            (
                "3",
                "CREATE TABLE t3 (id INTEGER PRIMARY KEY);
                 INSERT INTO t3 (id) VALUES (1);
                 INSERT INTO t3 (id) VALUES (2, 'boom');",
            ),
        ];
        // v2 提交、v3 失败。
        let res = apply_versions(&conn, migrations, 1);
        assert!(res.is_err(), "v3 应失败");
        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, 2, "user_version 应停在已提交的 v2");
        assert!(table_exists(&conn, "t2"), "v2 应已提交");
        assert!(!table_exists(&conn, "t3"), "v3 应整体回滚");

        // 重跑：仍在 v2，v3 再次失败；v2 不重复执行，v3 不留下半迁移。
        let res2 = apply_versions(&conn, migrations, 1);
        assert!(res2.is_err());
        let ver2: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver2, 2);
        assert!(table_exists(&conn, "t2"));
        assert!(!table_exists(&conn, "t3"));
    }

    /// run_migrations 应把 foreign_keys 恢复到进入前的状态（现 ON 与 OFF 均需正确）。
    #[test]
    fn test_run_migrations_restores_foreign_keys_state() {
        // 进入时 FK=ON → 迁移后仍为 ON
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        run_migrations(&conn, 1).unwrap();
        let fk_on: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk_on, 1, "进入时 FK=ON，迁移后应恢复为 ON");

        // 进入时 FK=OFF → 迁移后仍为 OFF（显式设置，不依赖库默认值）
        let conn2 = Connection::open_in_memory().unwrap();
        conn2.execute_batch(SCHEMA_SQL).unwrap();
        conn2.execute_batch("PRAGMA user_version = 1;").unwrap();
        conn2.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        let fk2_before: i64 = conn2
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk2_before, 0, "进入时应为 FK=OFF");
        run_migrations(&conn2, 1).unwrap();
        let fk2: i64 = conn2
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk2, 0, "进入时 FK=OFF，迁移后应保持 OFF");
    }

    /// 全量迁移幂等：从 v1 起跑并重复执行，最终达到目标版本且条件列就位、不重复。
    #[test]
    fn test_full_migration_idempotent_reaches_target() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();

        run_migrations(&conn, 1).unwrap();
        run_migrations(&conn, 1).unwrap();
        run_migrations(&conn, 1).unwrap();

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);

        let tasks_cols: Vec<String> = conn
            .prepare("PRAGMA table_info(tasks)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>().unwrap();
        // v13/v15/v20 条件补列在重复迁移下应存在（幂等，不因重复执行而缺失）。
        assert!(tasks_cols.iter().any(|c| c == "due_time"));
        assert!(tasks_cols.iter().any(|c| c == "time_block"));
        assert!(tasks_cols.iter().any(|c| c == "defer_until"));
    }

    /// v11 迁移幂等性：从 v1 全量迁移两次，结果一致且新列/新约束就位
    #[test]
    fn test_v11_migration_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();

        run_migrations(&conn, 1).unwrap();
        // v11 条件段幂等：从 v11 边界重复执行，条件段每次都会跑，必须安全
        run_migrations(&conn, 11).unwrap();
        run_migrations(&conn, 11).unwrap();

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);

        let ki_cols: Vec<String> = conn
            .prepare("PRAGMA table_info(knowledge_items)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>().unwrap();
        assert!(ki_cols.iter().any(|c| c == "parent_id"));
        assert!(ki_cols.iter().any(|c| c == "block_type"));

        let ss_cols: Vec<String> = conn
            .prepare("PRAGMA table_info(smart_summaries)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>().unwrap();
        assert!(ss_cols.iter().any(|c| c == "narrative_source"));

        // task_events：recursion_gap 可写、task_id 可空
        conn.execute(
            "INSERT INTO task_events (id, task_id, event_type, payload, actor)
             VALUES ('te-v11', NULL, 'recursion_gap', '{}', 'system')",
            [],
        )
        .unwrap();
    }

    /// v12 迁移幂等性：mcp_pending_writes 表存在且可重复迁移
    #[test]
    fn test_v12_migration_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();

        run_migrations(&conn, 1).unwrap();
        run_migrations(&conn, 12).unwrap();
        run_migrations(&conn, 12).unwrap();

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);

        // 表结构：status CHECK 生效，默认 pending
        conn.execute(
            "INSERT INTO mcp_pending_writes (id, tool, arguments)
             VALUES ('w1', 'case_create_task', '{}')",
            [],
        )
        .unwrap();
        let status: String = conn
            .query_row(
                "SELECT status FROM mcp_pending_writes WHERE id='w1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "pending");

        let bad = conn.execute(
            "INSERT INTO mcp_pending_writes (id, tool, arguments, status)
             VALUES ('w2', 'case_create_task', '{}', 'bogus')",
            [],
        );
        assert!(bad.is_err(), "非法 status 应被 CHECK 拒绝");
    }

    /// v23：全新 schema 的 knowledge_items 接受笔记本分类（不再被 category CHECK 拒绝）
    #[test]
    fn test_v23_fresh_schema_accepts_notebook_categories() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();

        for cat in [
            "reference",
            "inspiration",
            "method",
            "question",
            "experience",
            "log",
            "document_summary",
        ] {
            conn.execute(
                "INSERT INTO knowledge_items (id, title, category, content) VALUES (?1, 't', ?2, 'c')",
                rusqlite::params![format!("ki-{cat}"), cat],
            )
            .unwrap_or_else(|e| panic!("分类 {cat} 应被接受: {e}"));
        }
    }

    /// v23：带旧 category CHECK 的遗留库被条件重建，数据与级联子表（knowledge_versions）存活
    #[test]
    fn test_v23_rebuild_removes_legacy_category_check() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        // 模拟遗留库：带旧 CHECK 的 knowledge_items + 级联子表一行版本数据
        conn.execute_batch(
            "CREATE TABLE cases (id TEXT PRIMARY KEY, case_name TEXT);
             CREATE TABLE knowledge_items (
               id TEXT PRIMARY KEY, title TEXT NOT NULL,
               category TEXT NOT NULL DEFAULT 'other' CHECK(category IN ('legal_provision','other')),
               content TEXT NOT NULL, tags TEXT, source_type TEXT, source_id TEXT,
               linked_case_id TEXT, law_name TEXT, article_no TEXT, effective_date TEXT,
               status TEXT DEFAULT 'current', parent_id TEXT, block_type TEXT DEFAULT 'page',
               created_at TEXT DEFAULT (datetime('now','localtime')),
               updated_at TEXT DEFAULT (datetime('now','localtime'))
             );
             CREATE VIRTUAL TABLE knowledge_fts USING fts5(
               title, content, tags, content=knowledge_items, content_rowid=rowid);
             CREATE TABLE knowledge_versions (
               id TEXT PRIMARY KEY,
               item_id TEXT NOT NULL REFERENCES knowledge_items(id) ON DELETE CASCADE,
               content TEXT NOT NULL, changed_at TEXT DEFAULT (datetime('now','localtime')),
               change_reason TEXT);
             INSERT INTO knowledge_items (id, title, category, content)
               VALUES ('n1', '旧笔记', 'other', '正文');
             INSERT INTO knowledge_fts(rowid, title, content, tags)
               SELECT rowid, title, content, tags FROM knowledge_items;
             INSERT INTO knowledge_versions (id, item_id, content) VALUES ('v1', 'n1', '旧正文');",
        )
        .unwrap();

        conn.execute_batch(KNOWLEDGE_ITEMS_REBUILD_V23_SQL).unwrap();

        // 新分类可写
        conn.execute(
            "UPDATE knowledge_items SET category='reference' WHERE id='n1'",
            [],
        )
        .unwrap();
        // 数据与 rowid 保留（FTS external-content 依赖 rowid 不变）
        let (title, cat): (String, String) = conn
            .query_row(
                "SELECT title, category FROM knowledge_items WHERE id='n1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((title.as_str(), cat.as_str()), ("旧笔记", "reference"));
        // FK 关闭期间 DROP 未级联清空版本表
        let versions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM knowledge_versions WHERE item_id='n1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(versions, 1, "重建不应丢失 knowledge_versions 数据");
        // 旧索引内容在 FTS 重灌后仍可检索
        let old_hit: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM knowledge_fts WHERE knowledge_fts MATCH '旧笔记'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(old_hit, 1, "重建后旧 FTS 索引应被重灌");
        // FTS 触发器重建后仍工作
        conn.execute(
            "INSERT INTO knowledge_items (id, title, category, content) VALUES ('n2', '检索词甲乙', 'log', '正文')",
            [],
        )
        .unwrap();
        let hit: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM knowledge_fts WHERE knowledge_fts MATCH '检索词甲乙'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hit, 1, "重建后 FTS 触发器应继续索引");
    }

    /// v24：软删除落地 —— tasks.deleted_at 列+索引、task_events 'deleted'/'restored' 可写、
    /// 迁移幂等（重复执行安全）；软删行保留且关联行不被级联删除。
    #[test]
    fn test_v24_soft_delete_migration_adds_column_index_event_types() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();

        run_migrations(&conn, 1).unwrap();
        // v24 条件段幂等：重复迁移两次仍安全
        run_migrations(&conn, 24).unwrap();
        run_migrations(&conn, 24).unwrap();

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);

        // tasks.deleted_at 列 + 索引就位
        let has_deleted_at: bool = conn
            .prepare("PRAGMA table_info(tasks)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>().unwrap()
            .into_iter().any(|c| c == "deleted_at");
        assert!(has_deleted_at, "tasks 应有 deleted_at 列");
        let idx_cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_tasks_deleted_at'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(idx_cnt, 1, "应有 idx_tasks_deleted_at 索引");

        // task_events 支持 'deleted'/'restored'
        conn.execute(
            "INSERT INTO task_events (id, task_id, event_type, payload, actor)
             VALUES ('te-del', NULL, 'deleted', '{}', 'system')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, event_type, payload, actor)
             VALUES ('te-res', NULL, 'restored', '{}', 'system')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn document_fts_backfills_and_skips_repeated_rebuilds() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE document_pages(plain_text TEXT, markdown TEXT);
            INSERT INTO document_pages VALUES('升级前行政裁决','原始正文');",
        )
        .unwrap();
        for pass in 0..3 {
            if pass == 2 {
                conn.execute_batch(
                    "DROP TRIGGER trg_document_pages_au;
                    UPDATE document_pages SET plain_text='更新后民事侵权';",
                )
                .unwrap();
            }
            let before = conn.total_changes();
            let tx = conn.transaction().unwrap();
            ensure_document_pages_fts_v26(&tx).unwrap();
            tx.commit().unwrap();
            if pass == 1 {
                assert_eq!(
                    conn.total_changes(),
                    before,
                    "healthy indexes must not be rewritten"
                );
            }
            let term = if pass == 2 {
                "民事侵权"
            } else {
                "行政裁决"
            };
            let hits: i64 = conn
                .query_row(
                    "SELECT count(*) FROM document_pages_fts WHERE document_pages_fts MATCH ?1",
                    [term],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(hits, 1);
            conn.execute_batch("INSERT INTO document_pages_fts(document_pages_fts,rank) VALUES('integrity-check',1);").unwrap();
        }
    }

    /// v25：旧 case_route CHECK 不含“民事诉讼+行政诉讼”时，迁移重建 cases 并保留搜索能力。
    #[test]
    fn test_v25_case_route_accepts_civil_admin_parallel() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        // Build an actual pre-v25 constraint instead of only changing user_version.
        for (version, sql) in MIGRATIONS
            .iter()
            .filter(|(version, _)| version.parse::<i64>().unwrap() <= 24)
        {
            let old_sql = if *version == "8" {
                sql.replace("'民事诉讼+行政诉讼',", "")
                    .replace("'三轨并行','其他'", "'三轨并行'")
            } else {
                sql.to_string()
            };
            apply_migration_tx(&conn, &old_sql, version.parse().unwrap()).unwrap();
        }
        conn.execute_batch("ALTER TABLE cases ADD COLUMN raw_track TEXT;")
            .unwrap();
        conn.execute(
            "INSERT INTO cases (id, case_name, client_name, opponent_name, case_route, notes)
             VALUES ('c-old', '旧并行案件', '委托人', '相对方', '民事诉讼', '旧检索词')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO tasks(id,task_name,case_id,created_date) VALUES('old-task','升级前任务','c-old','2026-09-06')", []).unwrap();
        assert!(conn
            .execute(
                "UPDATE cases SET case_route='民事诉讼+行政诉讼' WHERE id='c-old'",
                []
            )
            .is_err());
        conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();

        run_migrations(&conn, 24).unwrap();
        run_migrations(&conn, 25).unwrap();

        conn.execute(
            "INSERT INTO cases (id, case_name, client_name, opponent_name, case_route)
             VALUES ('c-new', '民事行政并行案件', '委托人', '行政机关', '民事诉讼+行政诉讼')",
            [],
        )
        .unwrap();
        let old_route: String = conn
            .query_row("SELECT case_route FROM cases WHERE id='c-old'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(old_route, "民事诉讼");
        let fts_hit: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM cases_fts WHERE cases_fts MATCH '旧检索词'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fts_hit, 1, "重建后 cases_fts 应继续可检索旧案件");
        let task_case: String = conn
            .query_row("SELECT case_id FROM tasks WHERE id='old-task'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(task_case, "c-old");
        assert_eq!(
            conn.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
            0
        );
        assert!(fk_enabled(&conn).unwrap());
    }
}

#[cfg(test)]
mod fact_history_tests {
    use super::*;
    #[test]
    fn fact_history_preserves_revisions_ignores_moves_and_rolls_back() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE case_files(id TEXT,file_name TEXT); INSERT INTO case_files VALUES('f','evidence.pdf'); CREATE TABLE fact_nodes(id TEXT PRIMARY KEY,whiteboard_id TEXT,file_id TEXT,page INTEGER,excerpt TEXT,note TEXT,x REAL,y REAL); CREATE TABLE audit_events(id TEXT PRIMARY KEY,aggregate_type TEXT,aggregate_id TEXT,event_type TEXT,payload TEXT,actor TEXT,created_at TEXT);").unwrap();
        conn.execute_batch(MIGRATION_V34_SQL).unwrap();
        conn.execute_batch(MIGRATION_V34_SQL).unwrap();
        conn.execute_batch("INSERT INTO fact_nodes VALUES('n','b','f',1,'original',NULL,0,0); UPDATE fact_nodes SET x=20,y=30; UPDATE fact_nodes SET excerpt='revised',note='reviewed',page=2;").unwrap();
        let count = || conn.query_row("SELECT count(*) FROM audit_events", [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count(), 2);
        let payload: String = conn.query_row("SELECT payload FROM audit_events WHERE event_type='fact_updated'", [], |r| r.get(0)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["before"]["excerpt"], "original");
        assert_eq!(payload["after"]["excerpt"], "revised");
        assert_eq!(payload["after"]["page"], 2);
        assert_eq!(payload["after"]["fileId"], "f");
        conn.execute_batch("BEGIN; UPDATE fact_nodes SET excerpt='rollback'; ROLLBACK;").unwrap();
        assert_eq!(count(), 2);
        conn.execute_batch("DELETE FROM fact_nodes;").unwrap();
        assert_eq!(count(), 3);
        let preserved: String = conn.query_row("SELECT json_extract(payload,'$.before.excerpt') FROM audit_events WHERE event_type='fact_deleted'", [], |r| r.get(0)).unwrap();
        assert_eq!(preserved, "revised");
    }
}

/// Global processing history; existing durable queues remain their own source of truth.
pub const MIGRATION_V38_SQL: &str = r#"
ALTER TABLE document_processing_jobs ADD COLUMN index_status TEXT NOT NULL DEFAULT 'none';
ALTER TABLE document_processing_jobs ADD COLUMN index_error TEXT;
CREATE TABLE processing_activities (
 id TEXT PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('queued','running','completed','failed','cancelled','waiting','disabled')),
 stage TEXT NOT NULL DEFAULT '', source_path TEXT, output_path TEXT,
 current INTEGER NOT NULL DEFAULT 0, total INTEGER NOT NULL DEFAULT 0,
 error TEXT, is_service INTEGER NOT NULL DEFAULT 0,
 created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
 updated_at TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX idx_processing_activities_status ON processing_activities(is_service,status,updated_at);
"#;

/// Facts remain the canonical data behind the drawing editor.
pub const MIGRATION_V39_SQL: &str = r#"
ALTER TABLE fact_nodes ADD COLUMN knowledge_id TEXT REFERENCES knowledge_items(id) ON DELETE SET NULL;
ALTER TABLE fact_nodes ADD COLUMN source_title TEXT;
DROP TRIGGER IF EXISTS fact_history_insert;
DROP TRIGGER IF EXISTS fact_history_update;
DROP TRIGGER IF EXISTS fact_history_delete;

CREATE TRIGGER IF NOT EXISTS fact_history_insert AFTER INSERT ON fact_nodes BEGIN
 INSERT INTO audit_events(id,aggregate_type,aggregate_id,event_type,payload,actor,created_at)
 VALUES(lower(hex(randomblob(16))),'whiteboard',NEW.whiteboard_id,'fact_created',
 json_object('nodeId',NEW.id,'before',NULL,'after',json_object('excerpt',NEW.excerpt,'note',NEW.note,'page',NEW.page,'knowledgeId',NEW.knowledge_id,'sourceTitle',NEW.source_title,'fileId',NEW.file_id,'fileName',(SELECT file_name FROM case_files WHERE id=NEW.file_id))),
 'system',strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;
CREATE TRIGGER IF NOT EXISTS fact_history_update AFTER UPDATE ON fact_nodes
WHEN OLD.excerpt IS NOT NEW.excerpt OR OLD.note IS NOT NEW.note OR OLD.page IS NOT NEW.page OR OLD.file_id IS NOT NEW.file_id OR OLD.knowledge_id IS NOT NEW.knowledge_id OR OLD.source_title IS NOT NEW.source_title
BEGIN
 INSERT INTO audit_events(id,aggregate_type,aggregate_id,event_type,payload,actor,created_at)
 VALUES(lower(hex(randomblob(16))),'whiteboard',NEW.whiteboard_id,'fact_updated',
 json_object('nodeId',NEW.id,'before',json_object('excerpt',OLD.excerpt,'note',OLD.note,'page',OLD.page,'knowledgeId',OLD.knowledge_id,'sourceTitle',OLD.source_title,'fileId',OLD.file_id,'fileName',(SELECT file_name FROM case_files WHERE id=OLD.file_id)),
 'after',json_object('excerpt',NEW.excerpt,'note',NEW.note,'page',NEW.page,'knowledgeId',NEW.knowledge_id,'sourceTitle',NEW.source_title,'fileId',NEW.file_id,'fileName',(SELECT file_name FROM case_files WHERE id=NEW.file_id))),
 'system',strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;
CREATE TRIGGER IF NOT EXISTS fact_history_delete AFTER DELETE ON fact_nodes BEGIN
 INSERT INTO audit_events(id,aggregate_type,aggregate_id,event_type,payload,actor,created_at)
 VALUES(lower(hex(randomblob(16))),'whiteboard',OLD.whiteboard_id,'fact_deleted',
 json_object('nodeId',OLD.id,'before',json_object('excerpt',OLD.excerpt,'note',OLD.note,'page',OLD.page,'knowledgeId',OLD.knowledge_id,'sourceTitle',OLD.source_title,'fileId',OLD.file_id,'fileName',(SELECT file_name FROM case_files WHERE id=OLD.file_id)),'after',NULL),
 'system',strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;
"#;

/// Preserve structured Paddle layout output and use one timing source for storage and live UI.
pub const MIGRATION_V40_SQL: &str = r#"
ALTER TABLE document_processing_jobs ADD COLUMN phase TEXT NOT NULL DEFAULT 'preparing';
ALTER TABLE document_processing_jobs ADD COLUMN elapsed_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE document_processing_jobs ADD COLUMN remaining_ms INTEGER;
ALTER TABLE document_processing_jobs ADD COLUMN timing_json TEXT;
ALTER TABLE document_pages ADD COLUMN layout_json TEXT;
ALTER TABLE document_pages ADD COLUMN timing_json TEXT;
ALTER TABLE processing_activities ADD COLUMN elapsed_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE processing_activities ADD COLUMN remaining_ms INTEGER;
ALTER TABLE processing_activities ADD COLUMN timing_json TEXT;
"#;

/// Preserve independent records when removing their optional owner, without rebuilding legacy tables.
pub const MIGRATION_V41_SQL: &str = r#"
CREATE TRIGGER IF NOT EXISTS unlink_case_calendar BEFORE DELETE ON cases BEGIN
 UPDATE calendar_events SET case_id=NULL WHERE case_id=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS unlink_knowledge_tasks BEFORE DELETE ON knowledge_items BEGIN
 UPDATE tasks SET knowledge_id=NULL WHERE knowledge_id=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS unlink_task_calendar BEFORE DELETE ON tasks BEGIN
 DELETE FROM calendar_events WHERE task_id=OLD.id;
END;
CREATE TABLE IF NOT EXISTS whiteboard_tombstones (id TEXT PRIMARY KEY, case_id TEXT, name TEXT NOT NULL, deleted_at TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS remember_whiteboard BEFORE DELETE ON whiteboards BEGIN
 INSERT OR REPLACE INTO whiteboard_tombstones(id,case_id,name,deleted_at) VALUES(OLD.id,OLD.case_id,OLD.name,datetime('now','localtime'));
 INSERT INTO audit_events(id,aggregate_type,aggregate_id,event_type,payload,actor,created_at)
 VALUES(lower(hex(randomblob(16))),'whiteboard',OLD.id,'whiteboard_deleted',json_object('name',OLD.name,'caseId',OLD.case_id),'system',datetime('now','localtime'));
END;
CREATE INDEX IF NOT EXISTS idx_tasks_knowledge ON tasks(knowledge_id);
CREATE INDEX IF NOT EXISTS idx_calendar_events_task ON calendar_events(task_id);
"#;

/// Task planning is separate from task due dates and statutory deadlines.
pub const MIGRATION_V42_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS task_plans (
  task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
  start_date TEXT,
  end_date TEXT,
  revision INTEGER NOT NULL CHECK(revision > 0),
  CHECK((start_date IS NULL AND end_date IS NULL) OR
        (start_date IS NOT NULL AND end_date IS NOT NULL AND start_date <= end_date))
);
"#;

/// Preserve document content before every substantive update, including restores.
/// Version numbers identify immutable snapshots; no-op/metadata-only saves add no history.
pub const MIGRATION_V43_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS draft_versions (
    draft_id TEXT NOT NULL REFERENCES drafts(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    title TEXT NOT NULL,
    content TEXT,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (draft_id, version)
);
CREATE TRIGGER IF NOT EXISTS draft_content_history
BEFORE UPDATE OF title, content ON drafts
WHEN OLD.title IS NOT NEW.title OR OLD.content IS NOT NEW.content
BEGIN
    INSERT OR IGNORE INTO draft_versions(draft_id, version, title, content, saved_at)
    VALUES(OLD.id, OLD.version, OLD.title, OLD.content, COALESCE(OLD.updated_at, datetime('now', 'localtime')));
END;
"#;

/// R-06：持久化文档任务完整产物清单与结果摘要，窗口断开后可查询，重试可幂等复用。
pub const MIGRATION_V45_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS document_job_results (
  job_id          TEXT PRIMARY KEY,
  file_id         TEXT NOT NULL,
  source_sha256   TEXT NOT NULL,
  page_count      INTEGER NOT NULL,
  engine          TEXT,
  model_version   TEXT,
  outputs_json    TEXT NOT NULL,
  markdown_sha256 TEXT,
  created_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_job_results_file ON document_job_results(file_id, source_sha256);
"#;

/// R-06：页面级方向校正角（当前仅 180）。幂等补列在 apply_conditional_segments。
pub const MIGRATION_V46_SQL: &str = r#"
-- document_pages.orientation_degrees 由 apply_conditional_segments 幂等补列
SELECT 1;
"#;

// O5：document_processing_jobs.pinned 的补列在 apply_conditional_segments 中条件执行
// （SQLite 无 ADD COLUMN IF NOT EXISTS；无条件执行会在"旧版本号 + 新结构"的测试库上
// 报 duplicate column）。
const MIGRATION_V47_SQL: &str = r#"
SELECT 1;
"#;

// T3：重复任务"跳过下一次"——按 (任务, 原定日期) 记录跳过，生成时命中即消耗。
const MIGRATION_V48_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS task_recurrence_skips (
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  occurrence_date TEXT NOT NULL,
  created_at TEXT DEFAULT (datetime('now','localtime')),
  PRIMARY KEY (task_id, occurrence_date)
);
CREATE INDEX IF NOT EXISTS idx_task_recurrence_skips_date ON task_recurrence_skips(task_id, occurrence_date);
"#;

// UPDATE_PLAN 0.2.0 Phase 1：文书语义抽取结果（含每条开庭事实的页码出处）。
// ref_type = 'case_file' | 'inbox_item'；UNIQUE(ref_type, ref_id) 保证幂等重跑覆盖。
const MIGRATION_V49_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS document_facts (
  id TEXT PRIMARY KEY,
  ref_type TEXT NOT NULL,
  ref_id TEXT NOT NULL,
  doc_type TEXT NOT NULL,
  court TEXT,
  case_no TEXT,
  parties_json TEXT,
  hearings_json TEXT,
  deadlines_json TEXT,
  overall_confidence REAL NOT NULL DEFAULT 0,
  extractor_version TEXT NOT NULL,
  created_at TEXT DEFAULT (datetime('now','localtime')),
  UNIQUE(ref_type, ref_id)
);
CREATE INDEX IF NOT EXISTS idx_document_facts_ref ON document_facts(ref_type, ref_id);
CREATE INDEX IF NOT EXISTS idx_document_facts_case ON document_facts(case_no);
"#;

// UPDATE_PLAN 0.2.0 Phase 1：待确认建议 + 日程/期限变更留痕。
// 铁律：低于置信度阈值只进待确认，绝不自动建日程；任何确认/改判都留痕。
const MIGRATION_V50_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS intake_proposals (
  id TEXT PRIMARY KEY,
  ref_type TEXT NOT NULL,
  ref_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  evidence_json TEXT,
  confidence REAL NOT NULL DEFAULT 0,
  conflict_json TEXT,
  status TEXT NOT NULL DEFAULT 'pending',
  resolution_json TEXT,
  created_at TEXT DEFAULT (datetime('now','localtime')),
  resolved_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_intake_proposals_status ON intake_proposals(status, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_intake_proposals_ref ON intake_proposals(ref_type, ref_id);

CREATE TABLE IF NOT EXISTS schedule_change_log (
  id TEXT PRIMARY KEY,
  entity_type TEXT NOT NULL,
  entity_id TEXT NOT NULL,
  change_kind TEXT NOT NULL,
  old_value_json TEXT,
  new_value_json TEXT,
  reason TEXT,
  evidence_ref_type TEXT,
  evidence_ref_id TEXT,
  proposal_id TEXT,
  created_at TEXT DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_schedule_change_log_entity ON schedule_change_log(entity_type, entity_id, created_at DESC);
"#;

// UPDATE_PLAN 0.2.0 Phase 2 ⑤：收件箱批量队列。单行状态机（idle/running/paused/
// completed/cancelled）+ 已处理计数；处理逻辑幂等（抽取 upsert、建议 supersede），
// 所以进程被杀后重跑只是从剩余 pending 项继续，不丢已完成的进度。
const MIGRATION_V51_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS inbox_batch (
  id TEXT PRIMARY KEY,
  status TEXT NOT NULL DEFAULT 'idle',
  total INTEGER NOT NULL DEFAULT 0,
  processed INTEGER NOT NULL DEFAULT 0,
  failed INTEGER NOT NULL DEFAULT 0,
  current_item_id TEXT,
  created_at TEXT DEFAULT (datetime('now','localtime')),
  updated_at TEXT DEFAULT (datetime('now','localtime'))
);
"#;






/// 同步推送重试计数：失败记录按 attempts 指数退避，达上限才写 push_failed。
/// 幂等补列在 apply_conditional_segments 中完成（ALTER TABLE 无 IF NOT EXISTS，
/// 且版本化迁移可能被降级 user_version 的回归测试重放）。
pub const MIGRATION_V44_SQL: &str = r#"
-- sync_map.attempts / last_attempt_at 由 apply_conditional_segments 幂等补列
SELECT 1;
"#;
