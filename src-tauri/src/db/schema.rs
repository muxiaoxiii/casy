use rusqlite::{params, Connection};

/// 当前 Schema 版本号
#[allow(dead_code)]
pub const CURRENT_SCHEMA_VERSION: i64 = 68;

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
    ("52", MIGRATION_V52_SQL),
    ("53", MIGRATION_V53_SQL),
    ("54", MIGRATION_V54_SQL),
    ("55", MIGRATION_V55_SQL),
    ("56", MIGRATION_V56_SQL),
    ("57", MIGRATION_V57_SQL),
    ("58", MIGRATION_V58_SQL),
    ("59", MIGRATION_V59_SQL),
    ("60", MIGRATION_V60_SQL),
    ("61", MIGRATION_V61_SQL),
    ("62", MIGRATION_V62_SQL),
    ("63", MIGRATION_V63_SQL),
    ("64", MIGRATION_V64_SQL),
    ("65", MIGRATION_V65_SQL),
    ("66", MIGRATION_V66_SQL),
    ("67", MIGRATION_V67_SQL),
    ("68", MIGRATION_V68_SQL),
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
///   中途失败同样整体回滚，重跑自愈。v52 的 `case_files` 重建也放在这一段：
///   它要按名拷贝由条件段补齐的 OCR 三列，且以 `case_id` 是否仍为 NOT NULL 为守卫。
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
        // v53 起的内置命名策略种子。放在这里而不是 init_db 的 version==0 分支：
        // 一是 db/mod.rs 不在 dossier 命名空间隔离的允许改动清单里；二是升级路径
        // （v52 → v53）同样需要这两套策略，只在新库分支播种会让老库升完级没有策略可用。
        // INSERT OR IGNORE 保证幂等，也不会覆盖用户改过的模板。
        seed_dossier_naming_policies(conn)?;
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

/// 条件补列：`case_files` 的 ocr_status / index_status / ocr_text。
///
/// 这三列历史上只在 `apply_conditional_segments`（迁移后段）补齐，而 v52 的
/// `case_files` 表重建需要按名拷贝它们（`ocr_text` 存的是已抽取正文，丢了就是数据丢失）。
/// 版本化迁移跑在条件段之前，所以重建前必须先补列；抽取成独立函数后在
/// `run_migrations` 入口与条件补列段各调用一次，两边都是 PRAGMA 探测后按需 ALTER，
/// 重复调用安全。裸 ALTER 进 MIGRATIONS 会在失败重试时 duplicate column 永久卡死，
/// 因此保持条件式（v11/v13/v15 惯例）。
fn ensure_case_files_ocr_columns(conn: &Connection) -> Result<(), anyhow::Error> {
    let cols: Vec<String> = conn
        .prepare("PRAGMA table_info(case_files)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    if !cols.iter().any(|c| c == "ocr_status") {
        conn.execute_batch(
            "ALTER TABLE case_files ADD COLUMN ocr_status TEXT DEFAULT 'pending' CHECK(ocr_status IN ('pending','processing','completed','failed'));",
        )?;
        log::info!("Added ocr_status column to case_files (Phase 3)");
    }
    if !cols.iter().any(|c| c == "index_status") {
        conn.execute_batch(
            "ALTER TABLE case_files ADD COLUMN index_status TEXT DEFAULT 'pending' CHECK(index_status IN ('pending','processing','completed','failed'));",
        )?;
        log::info!("Added index_status column to case_files (Phase 3)");
    }
    if !cols.iter().any(|c| c == "ocr_text") {
        conn.execute_batch("ALTER TABLE case_files ADD COLUMN ocr_text TEXT;")?;
        log::info!("Added ocr_text column to case_files (v20)");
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

    // 条件补列：dossier_exports.error / created_target_dir（v55，M1.4 恢复协议）
    // 失败原因与"目标目录是否本批所建"决定恢复时该续跑还是该回滚，缺了就只能猜。
    // 先确认表在：条件段在 v52 之前的库上也会跑，那时 dossier_exports 还不存在。
    let export_tables: Vec<String> = tx
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'dossier_exports'")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let export_columns: Vec<String> = if export_tables.is_empty() {
        Vec::new()
    } else {
        tx.prepare("PRAGMA table_info(dossier_exports)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    if !export_tables.is_empty() && !export_columns.iter().any(|col| col == "error") {
        tx.execute_batch("ALTER TABLE dossier_exports ADD COLUMN error TEXT;")?;
        log::info!("Added error column to dossier_exports (M1.4 export recovery)");
    }
    if !export_tables.is_empty() && !export_columns.iter().any(|col| col == "created_target_dir") {
        tx.execute_batch(
            "ALTER TABLE dossier_exports ADD COLUMN created_target_dir INTEGER NOT NULL DEFAULT 0
             CHECK(created_target_dir IN (0,1));",
        )?;
        log::info!("Added created_target_dir column to dossier_exports (M1.4 export rollback)");
    }

    // 条件补列：dossier_export_specs.disclosure_json / output_options_json（v56，M1.5/M1.6）
    //
    // - `disclosure_json`：导出即披露事件（M1.5）。规格必须自己说清"这次导出是发给谁的"，
    //   `recipient_kind` 决定 `dossier_process_events.type` 取 export_client / export_court /
    //   export_opposing / export_internal 四个中的哪一个。不猜：没有声明就不建事件，
    //   而不是默认塞一个"客户"进去——那会把一次内部备份记成对外披露。
    // - `output_options_json`：ZIP 产出选项（M1.6）——压缩级别、是否在包内放 manifest。
    //   不塞进 `attachments_json`：那一列管"附带来什么文件"，压缩级别不是附件。
    //
    // 分包上限（每包文件数/字节数）仍走 `attachments_json.max_files_per_part` /
    // `max_bytes_per_part`：这两列从 v53 起就叫"per_part"，语义就是分包，不另开一套。
    //
    // 先确认表在：条件段在 v52 之前的库上也会跑，那时 dossier_export_specs 还不存在。
    let spec_tables: Vec<String> = tx
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'dossier_export_specs'")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let spec_columns: Vec<String> = if spec_tables.is_empty() {
        Vec::new()
    } else {
        tx.prepare("PRAGMA table_info(dossier_export_specs)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    if !spec_tables.is_empty() && !spec_columns.iter().any(|col| col == "disclosure_json") {
        tx.execute_batch("ALTER TABLE dossier_export_specs ADD COLUMN disclosure_json TEXT;")?;
        log::info!("Added disclosure_json column to dossier_export_specs (M1.5 export as disclosure)");
    }
    if !spec_tables.is_empty() && !spec_columns.iter().any(|col| col == "output_options_json") {
        tx.execute_batch("ALTER TABLE dossier_export_specs ADD COLUMN output_options_json TEXT;")?;
        log::info!("Added output_options_json column to dossier_export_specs (M1.6 zip output)");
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

    // Phase 3: 扩展 case_files 增加 ocr_status, index_status（与 v20 的 ocr_text
    // 一起由 ensure_case_files_ocr_columns 在迁移入口提前补齐，v52 重建要按名拷贝）
    ensure_case_files_ocr_columns(conn)?;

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

    // ── v62 条件补列段：calendar_events.event_type / reminder_date ─────────────
    //    幂等理由同 v20。这两列让 `CalendarEventInput` 里一直声明、前端也一直在填的
    //    eventType / reminderDate 真正落地（此前 create 静默丢弃、update 硬拒）。
    let ce_cols: Vec<String> = tx
        .prepare("PRAGMA table_info(calendar_events)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    if !ce_cols.iter().any(|c| c == "event_type") {
        tx.execute_batch("ALTER TABLE calendar_events ADD COLUMN event_type TEXT;")?;
        log::info!("Added event_type column to calendar_events (v62)");
    }
    if !ce_cols.iter().any(|c| c == "reminder_date") {
        tx.execute_batch("ALTER TABLE calendar_events ADD COLUMN reminder_date TEXT;")?;
        log::info!("Added reminder_date column to calendar_events (v62)");
    }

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
    // ── v63 条件补列段（tasks.blocked_reason，理由见 MIGRATION_V63_SQL 上的长注释）──
    //    PRAGMA 探测后按需 ALTER，与 v11/v13/v15/v19/v20/v52/v62 同一惯例：
    //    `UpdateTaskPatch.blocked_reason` 从第一天起就在写这一列，而表里从来没有它
    //    → 任何带 blockedReason 的更新整条失败，报原始的 "no such column: blocked_reason"。
    if !tasks_cols.iter().any(|c| c == "blocked_reason") {
        tx.execute_batch("ALTER TABLE tasks ADD COLUMN blocked_reason TEXT;")?;
        log::info!("Added blocked_reason column to tasks (v63)");
    }
    // case_files.ocr_text 已在入口由 ensure_case_files_ocr_columns 补齐（v52 重建依赖）

    // v21：衍生文档指针与可诊断状态。逐列探测保证中断后重试仍幂等。
    let case_files_cols: Vec<String> = tx
        .prepare("PRAGMA table_info(case_files)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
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

    // ── v52 · dossier M0：case_files 落入 dossier 扩展列 + case_id 放宽为可空 ──
    // 守卫：case_id 仍带 NOT NULL 说明本库还没重建过（重建成功后该位自然清零），
    // 因此重复执行安全；必须在 ensure_case_files_ocr_columns 之后，因为重建要
    // 按名拷贝 ocr_status / index_status / ocr_text。
    let case_files_case_id_not_null: bool = tx
        .prepare("PRAGMA table_info(case_files)")?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .any(|(name, not_null)| name == "case_id" && not_null != 0);
    // dossier_roots 由 v52 建；它不在说明版本化迁移还没跑到 v52，此时不能重建
    // （新表的外键指向 dossier_roots / dossier_blobs）。
    let dossier_roots_ready: bool = tx
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='dossier_roots'",
            [],
            |r| r.get::<_, i64>(0),
        )?
        > 0;
    if case_files_case_id_not_null && dossier_roots_ready {
        tx.execute_batch(CASE_FILES_DOSSIER_EXTENSION_V52_SQL)?;
        log::info!("Rebuilt case_files for dossier M0 (nullable case_id + dossier columns)");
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

/// 种子数据：内置 zh / en 两套命名策略（M1.1 / §6.5）。
///
/// **只建策略，不建术语，不预填任何翻译。** 术语表留空但结构就绪，由人工逐条核定；
/// `confirmed_by` / `confirmed_at` 为空的术语在渲染时一律不用、回退原词。预填翻译等于
/// 把未经核定的译名塞进用户的案卷文件名，而案卷名是对外交付物。
///
/// 两套策略的差别不只是语言：
/// - **token 顺序**：中文卷宗惯例以案号起头（案号是中文案件的第一标识），英文卷以日期起头；
/// - **日期渲染**：zh 出 `20260410`，en 出 `2026-04-10`（由 `language` 决定，见 `dossier/naming.rs`）；
/// - **术语**：`{doc_type}` / `{stage}` 的字面值各自查本策略的术语表。
///
/// 用 `INSERT OR IGNORE` 而不是 `INSERT OR REPLACE`：用户改过内置策略的模板后，
/// 重跑迁移/初始化不得把他的改动覆盖回默认值。想恢复默认只能显式删掉再初始化。
pub fn seed_dossier_naming_policies(conn: &Connection) -> Result<(), anyhow::Error> {
    // (id, name, language, filename_template, directory_template, notes)
    let policies: [(&str, &str, &str, &str, &str, &str); 2] = [
        (
            "naming-builtin-zh",
            "内置中文案卷命名",
            "zh",
            "{case_no}_{doc_date}_{doc_type}_{subject}_{version}_{original_name}",
            "{case_short}/{stage}",
            "中文卷宗惯例：案号起头，日期 YYYYMMDD。{doc_type}/{stage} 查本策略术语表。",
        ),
        (
            "naming-builtin-en",
            "Built-in English dossier naming",
            "en",
            "{doc_date}_{case_no}_{doc_type}_{subject}_{version}_{original_name}",
            "{case_short}/{stage}",
            "English convention: date first (YYYY-MM-DD), then case number. \
             {doc_type}/{stage} resolve against this policy's glossary.",
        ),
    ];
    for (id, name, language, filename, directory, notes) in policies {
        conn.execute(
            "INSERT OR IGNORE INTO dossier_naming_policies
               (id, name, language, filename_template, directory_template,
                glossary_version, is_builtin, notes)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, 1, ?6)",
            params![id, name, language, filename, directory, notes],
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

    // ---------- v52 · dossier M0 ----------

    fn v52_table_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
            > 0
    }

    /// 取一张表的列名清单（PRAGMA table_info 第一列之后的名字列）。
    fn table_columns_of(conn: &Connection, table: &str) -> Vec<String> {
        conn.prepare(&format!("PRAGMA table_info({table})"))
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// 只应用 <= ceiling 的版本化迁移（不含条件补列段），用于观察升级前状态。
    fn apply_versions_up_to(conn: &Connection, ceiling: i64) {
        let subset: Vec<(&str, &str)> = MIGRATIONS
            .iter()
            .copied()
            .filter(|(version, _)| version.parse::<i64>().unwrap() <= ceiling)
            .collect();
        apply_versions(conn, &subset, 0).unwrap();
    }

    /// v52：升级前后 user_version、表存在性、CHECK 约束、可空列语义。
    /// 完成判据（实施计划 §5 M0.1）：新建的迁移测试验证升级前后 PRAGMA user_version
    /// 与表存在性。
    #[test]
    fn test_v52_dossier_m0_tables_and_version() {
        // 升级前：把库推到 v51，dossier 表尚不存在
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        apply_versions_up_to(&conn, 51);
        apply_conditional_segments(&conn).unwrap();

        let before: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(before, 51, "升级前 user_version 应为 51");
        assert!(!v52_table_exists(&conn, "dossier_roots"));
        assert!(!v52_table_exists(&conn, "dossier_intake"));

        run_migrations(&conn, 51).unwrap();

        let after: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(after, CURRENT_SCHEMA_VERSION, "升级后 user_version 应到当前版本");
        assert_eq!(
            after, CURRENT_SCHEMA_VERSION,
            "把库推到 v52 后跑全量迁移，应一路到当前版本（v55）"
        );

        for table in [
            "dossier_blobs",
            "dossier_roots",
            "dossier_documents",
            "dossier_collections",
            "dossier_collection_items",
            "dossier_collection_links",
            "dossier_field_observations",
            "dossier_evidence_assignments",
            "dossier_derivations",
            "dossier_intake",
            "dossier_proposals",
            "dossier_operations",
            "dossier_operation_items",
        ] {
            assert!(v52_table_exists(&conn, table), "v52 应建表 {table}");
        }
    }

    /// v55：`dossier_exports` 补 `error` / `created_target_dir`。
    ///
    /// 这两列不是"顺手加的元数据"：M1.4 的恢复协议要靠 `error` 判断该续跑还是该
    /// 回滚，靠 `created_target_dir` 判断回滚时能不能删目标目录。缺列时恢复协议
    /// 只能猜，所以这里连"列真的在"都要断言。
    #[test]
    fn test_v55_export_columns_support_recovery() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn, 0).unwrap();

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(dossier_exports)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(columns.contains(&"error".to_string()), "缺 error 列：{columns:?}");
        assert!(
            columns.contains(&"created_target_dir".to_string()),
            "缺 created_target_dir 列：{columns:?}"
        );

        // 从 v54 升到 v55 也必须有这两列（升级路径与新建路径都要覆盖）。
        let upgraded = Connection::open_in_memory().unwrap();
        upgraded.execute_batch(SCHEMA_SQL).unwrap();
        upgraded.execute_batch("PRAGMA user_version = 1;").unwrap();
        apply_versions_up_to(&upgraded, 54);
        apply_conditional_segments(&upgraded).unwrap();
        run_migrations(&upgraded, 54).unwrap();
        let version: i64 = upgraded
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        upgraded
            .execute(
                "INSERT INTO dossier_export_specs (id, name, target_path_template)
                 VALUES ('s-v55', '规格', '/tmp/out')",
                [],
            )
            .unwrap();
        upgraded
            .execute(
                "INSERT INTO dossier_exports (id, spec_id, state, error, created_target_dir)
                 VALUES ('e-v55', 's-v55', 'failed', '测试原因', 1)",
                [],
            )
            .unwrap();
        let (error, created): (Option<String>, i64) = upgraded
            .query_row(
                "SELECT error, created_target_dir FROM dossier_exports WHERE id = 'e-v55'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(error.as_deref(), Some("测试原因"));
        assert_eq!(created, 1);
    }

    /// v56：披露事件两张表 + **manifest 不可清理**（M1.5 完成判据第 3 条）。
    ///
    /// 这一条测的是"数据库层约束真的在"，不是"Rust 代码记得排除"——
    /// 清理路径将来会越加越多，靠人记不如靠约束。
    #[test]
    fn test_v56_process_events_and_manifest_is_undeletable() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn, 0).unwrap();

        for table in ["dossier_process_events", "dossier_process_event_items"] {
            let exists: bool = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    params![table],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
                > 0;
            assert!(exists, "v56 应建表 {table}");
        }
        // 两条保护触发器都要在。
        for trigger in [
            "trg_dossier_exports_manifest_kept",
            "trg_dossier_exports_completed_kept",
        ] {
            let exists: bool = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
                    params![trigger],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
                > 0;
            assert!(exists, "v56 应建触发器 {trigger}");
        }
        // 规格两列（M1.5 披露意图 / M1.6 ZIP 选项）。
        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(dossier_export_specs)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(columns.contains(&"disclosure_json".to_string()), "缺 disclosure_json：{columns:?}");
        assert!(
            columns.contains(&"output_options_json".to_string()),
            "缺 output_options_json：{columns:?}"
        );

        // 造一条已完成导出，然后试着清它的 manifest / 删它的行——两条都必须被拒。
        conn.execute(
            "INSERT INTO dossier_export_specs (id, name, target_path_template)
             VALUES ('s-v56', '规格', '/tmp/out')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_exports (id, spec_id, state, manifest_json)
             VALUES ('e-v56', 's-v56', 'completed', '{\"items\":[]}')",
            [],
        )
        .unwrap();
        let cleared = conn.execute(
            "UPDATE dossier_exports SET manifest_json = NULL WHERE id = 'e-v56'",
            [],
        );
        assert!(cleared.is_err(), "清空 manifest 必须被触发器拒绝");
        let blanked = conn.execute(
            "UPDATE dossier_exports SET manifest_json = '   ' WHERE id = 'e-v56'",
            [],
        );
        assert!(blanked.is_err(), "把 manifest 换成空白必须被触发器拒绝");
        let deleted = conn.execute("DELETE FROM dossier_exports WHERE id = 'e-v56'", []);
        assert!(deleted.is_err(), "删除已完成的导出批次必须被触发器拒绝");
        // 行与 manifest 都还在。
        let kept: String = conn
            .query_row(
                "SELECT manifest_json FROM dossier_exports WHERE id = 'e-v56'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, "{\"items\":[]}");
        // 未完成的批次照样可以删（回滚/废弃不该被这条约束卡住）。
        conn.execute(
            "INSERT INTO dossier_exports (id, spec_id, state, manifest_json)
             VALUES ('e-v56-failed', 's-v56', 'failed', '{\"items\":[]}')",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM dossier_exports WHERE id = 'e-v56-failed'", [])
            .unwrap();

        // 事件表真的能记一条披露，且逐项按 blob 反查可用。
        conn.execute(
            "INSERT INTO dossier_process_events
               (id, type, export_id, recipient, recipient_kind, occurred_at, actor, subject, payload_json)
             VALUES ('p-1', 'export_client', 'e-v56', '请求方甲', 'client',
                     '2026-11-14 10:00:00', '界面操作', '中文卷', '{}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_process_event_items (event_id, file_id, blob_sha256, destination)
             VALUES ('p-1', NULL, 'abc', '404号/甲意见陈述.pdf')",
            [],
        )
        .unwrap();
        let found: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_process_event_items WHERE blob_sha256 = 'abc'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(found, 1);
        // type 的 CHECK 要拦住瞎写的类型。
        let bad = conn.execute(
            "INSERT INTO dossier_process_events (id, type) VALUES ('p-bad', 'export_everyone')",
            [],
        );
        assert!(bad.is_err(), "未知披露类型应被 CHECK 拒绝");

        // 升级路径：从 v55 升上来同样要有这些表、列与触发器。
        let upgraded = Connection::open_in_memory().unwrap();
        upgraded.execute_batch(SCHEMA_SQL).unwrap();
        upgraded.execute_batch("PRAGMA user_version = 1;").unwrap();
        apply_versions_up_to(&upgraded, 55);
        apply_conditional_segments(&upgraded).unwrap();
        run_migrations(&upgraded, 55).unwrap();
        let version: i64 = upgraded
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        upgraded
            .execute(
                "INSERT INTO dossier_process_events (id, type, recipient_kind)
                 VALUES ('p-up', 'export_internal', 'internal')",
                [],
            )
            .unwrap();
    }

    /// v57：版本四分离与定稿保护的五张表 + 两个独立开关（M2.1 / M2.3）。
    ///
    /// 任务 05 写的是「Schema v54」，实际用 v57——v54/v55/v56 已分别被
    /// M1.3 保存视图、M1.4 导出补列、M1.5 披露事件占掉。已登记到 DOSSIER_ISSUES.md H-1。
    #[test]
    fn test_v57_revisions_locks_and_the_two_independent_protection_switches() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();

        for table in [
            "dossier_revisions",
            "dossier_locks",
            "dossier_retention_policies",
            "dossier_retention_pins",
            "dossier_retention_holds",
        ] {
            assert!(v53_table_exists(&conn, table), "v57 应建表 {table}");
        }
        for trigger in [
            "trg_dossier_revisions_final_kept",
            "trg_dossier_revisions_regulatory_immutable",
            "trg_dossier_locks_release_is_final",
        ] {
            let exists: bool = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
                    params![trigger],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
                > 0;
            assert!(exists, "v57 应建触发器 {trigger}");
        }
        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(dossier_revisions)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for column in [
            "author",
            "change_note",
            "source",
            "protection",
            "metadata_version",
            // §3.2 的基表列：这次是连基表一起建，不是 ALTER。
            "document_id",
            "file_id",
            "blob_sha256",
            "version_major",
            "version_minor",
            "version_label_raw",
            "version_sort",
            "order_basis",
            "scope_hash",
            "supersedes_id",
            "reverted_from_id",
        ] {
            assert!(columns.contains(&column.to_string()), "缺 {column}：{columns:?}");
        }

        // ── 锁必须有过期时间（Perforce 的教训）──
        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category)
             VALUES ('f-v57', 'a.pdf', '/nas/a.pdf', 'evidence')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_blobs (sha256, size) VALUES ('b-v57', 12)",
            [],
        )
        .unwrap();
        let no_expiry = conn.execute(
            "INSERT INTO dossier_locks (id, file_id, holder, expires_at)
             VALUES ('l-bad', 'f-v57', '甲', NULL)",
            [],
        );
        assert!(no_expiry.is_err(), "expires_at 是 NOT NULL：无超时的锁必须建不出来");
        conn.execute(
            "INSERT INTO dossier_locks (id, file_id, holder, expires_at, released_at)
             VALUES ('l-1', 'f-v57', '甲', '2026-11-14 12:00:00', '2026-11-14 11:00:00')",
            [],
        )
        .unwrap();
        let unrelease = conn.execute(
            "UPDATE dossier_locks SET released_at = NULL WHERE id = 'l-1'",
            [],
        );
        assert!(unrelease.is_err(), "已释放的锁不许改回未释放：释放是事实");

        // ── 两个独立开关 ──
        conn.execute(
            "INSERT INTO dossier_revisions
               (id, file_id, blob_sha256, version_major, version_minor, source, protection, metadata_version)
             VALUES ('r-final', 'f-v57', 'b-v57', 1, 0, 'manual', 'final', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_revisions
               (id, file_id, blob_sha256, version_major, version_minor, source, protection, metadata_version)
             VALUES ('r-reg', 'f-v57', 'b-v57', 2, 0, 'manual', 'regulatory', 1)",
            [],
        )
        .unwrap();

        // 不可删除：final 与 regulatory 都拦。
        for id in ["r-final", "r-reg"] {
            let deleted = conn.execute("DELETE FROM dossier_revisions WHERE id = ?1", params![id]);
            assert!(deleted.is_err(), "{id} 是定稿档，不可删除（不可删除开关）");
        }
        // 不可篡改：只有 regulatory 拦。final 允许 UPDATE——它的"内容可继续编辑"
        // 由 Rust 侧走 check-in 实现，DB 层不替它做这个决定。
        let final_update = conn.execute(
            "UPDATE dossier_revisions SET change_note = 'x' WHERE id = 'r-final'",
            [],
        );
        assert!(final_update.is_ok(), "final 档不拦 UPDATE：两个开关是独立的");
        let reg_update = conn.execute(
            "UPDATE dossier_revisions SET change_note = 'x' WHERE id = 'r-reg'",
            [],
        );
        assert!(reg_update.is_err(), "regulatory 档元数据也不可改（不可篡改开关）");
        // 两行都还在。
        let kept: i64 = conn
            .query_row("SELECT COUNT(*) FROM dossier_revisions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 2);

        // 非法枚举一律被 CHECK 拒。
        for sql in [
            "INSERT INTO dossier_revisions (id, source) VALUES ('r-bad', 'teleport')",
            "INSERT INTO dossier_revisions (id, protection) VALUES ('r-bad2', 'locked')",
            "INSERT INTO dossier_retention_pins (id, target_type, target_id, reason)
             VALUES ('p-bad', 'universe', 'x', 'y')",
        ] {
            assert!(conn.execute(sql, []).is_err(), "非法枚举应被 CHECK 拒绝：{sql}");
        }

        // 同一对象同时只能有一个生效的 pin（部分唯一索引）。
        conn.execute(
            "INSERT INTO dossier_retention_pins (id, target_type, target_id, reason)
             VALUES ('p-1', 'revision', 'r-final', '诉讼进行中')",
            [],
        )
        .unwrap();
        assert!(
            conn.execute(
                "INSERT INTO dossier_retention_pins (id, target_type, target_id, reason)
                 VALUES ('p-2', 'revision', 'r-final', '又一个理由')",
                [],
            )
            .is_err(),
            "同一对象生效中的 pin 只能有一个"
        );
        conn.execute(
            "INSERT INTO dossier_retention_pins (id, target_type, target_id, reason, released_at)
             VALUES ('p-3', 'revision', 'r-final', '旧的', '2026-11-14 09:00:00')",
            [],
        )
        .unwrap();

        // ── 升级路径：从 v56 升上来同样齐全 ──
        let upgraded = Connection::open_in_memory().unwrap();
        upgraded.execute_batch(SCHEMA_SQL).unwrap();
        upgraded.execute_batch("PRAGMA user_version = 1;").unwrap();
        apply_versions_up_to(&upgraded, 56);
        apply_conditional_segments(&upgraded).unwrap();
        run_migrations(&upgraded, 56).unwrap();
        let version: i64 = upgraded
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        upgraded
            .execute(
                "INSERT INTO case_files (id, file_name, file_path, category)
                 VALUES ('f-up', 'a.pdf', '/nas/a.pdf', 'evidence')",
                [],
            )
            .unwrap();
        upgraded
            .execute(
                "INSERT INTO dossier_revisions (id, file_id, version_major, version_minor, protection)
                 VALUES ('r-up', 'f-up', 1, 0, 'regulatory')",
                [],
            )
            .unwrap();
        assert!(upgraded
            .execute("DELETE FROM dossier_revisions WHERE id = 'r-up'", [])
            .is_err());
    }

    /// v58：pin 的数据库层防线（M2.5）。
    ///
    /// 这条测试要证明的是"pin 不在清理路径里查也一样管用"——把 Rust 侧全绕开，
    /// 直接 `DELETE`，照样被拒。少这一层，任何一条新写的清理路径漏查 pin，
    /// 被 pin 的版本就真的没了。
    #[test]
    fn test_v58_a_pinned_revision_and_blob_cannot_be_deleted_at_the_db_layer() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();
        // 本测试关心的是触发器，不是版本号；但迁移必须真的跑完，
        // 否则后面 INSERT 会缺表。写 CURRENT_SCHEMA_VERSION 而不是字面量——
        // 每加一个里程碑就改一次这些数字，等于给「忘了改」留门。
        assert_eq!(
            conn.query_row::<i64, _, _>("PRAGMA user_version", [], |r| r.get(0))
                .unwrap(),
            CURRENT_SCHEMA_VERSION
        );

        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category)
             VALUES ('f-pin', '甲意见.pdf', '/nas/甲意见.pdf', 'evidence')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_blobs (sha256, size) VALUES ('sha-pinned', 32)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_revisions (id, file_id, blob_sha256, version_major, version_minor)
             VALUES ('r-pin', 'f-pin', 'sha-pinned', 1, 0)",
            [],
        )
        .unwrap();

        // 没 pin：删得掉（证明触发器不是无差别拦截）。
        assert!(conn
            .execute("DELETE FROM dossier_revisions WHERE id = 'r-pin'", [])
            .is_ok());

        // pin 版本之后：同样的 DELETE 被 ABORT。
        conn.execute(
            "INSERT INTO dossier_revisions (id, file_id, blob_sha256, version_major, version_minor)
             VALUES ('r-pin2', 'f-pin', 'sha-pinned', 2, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_retention_pins (id, target_type, target_id, reason)
             VALUES ('p-1', 'revision', 'r-pin2', '客户指定保留')",
            [],
        )
        .unwrap();
        let revision_delete = conn.execute("DELETE FROM dossier_revisions WHERE id = 'r-pin2'", []);
        assert!(revision_delete.is_err(), "被 pin 的版本在 DB 层就不可删");
        assert!(conn
            .execute(
                "DELETE FROM dossier_revisions WHERE id = 'r-pin2' AND protection = 'none'",
                []
            )
            .is_err());

        // pin 内容之后：内容行也不可物理删。
        conn.execute(
            "INSERT INTO dossier_retention_pins (id, target_type, target_id, reason)
             VALUES ('p-2', 'blob', 'sha-pinned', '证据保全')",
            [],
        )
        .unwrap();
        assert!(conn.execute("DELETE FROM dossier_blobs WHERE sha256 = 'sha-pinned'", []).is_err());

        // 释放 pin 之后：又能删了——pin 是生效中的事实，不是永久烙印。
        conn.execute(
            "UPDATE dossier_retention_pins SET released_at = datetime('now','localtime')
             WHERE id IN ('p-1', 'p-2')",
            [],
        )
        .unwrap();
        assert!(conn.execute("DELETE FROM dossier_revisions WHERE id = 'r-pin2'", []).is_ok());
        assert!(conn.execute("DELETE FROM dossier_blobs WHERE sha256 = 'sha-pinned'", []).is_ok());
    }

    /// v59：远程同步三表 + 两个把「不虚构修改者」「隔离区恢复要留痕」写进 DB 的触发器。
    #[test]
    fn test_v59_remote_sync_tables_and_the_two_attribution_triggers() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();
        // 本测试关心的是触发器，不是版本号；但迁移必须真的跑完，
        // 否则后面 INSERT 会缺表。写 CURRENT_SCHEMA_VERSION 而不是字面量——
        // 每加一个里程碑就改一次这些数字，等于给「忘了改」留门。
        assert_eq!(
            conn.query_row::<i64, _, _>("PRAGMA user_version", [], |r| r.get(0))
                .unwrap(),
            CURRENT_SCHEMA_VERSION
        );

        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category)
             VALUES ('f-sync', '甲意见.pdf', '/nas/甲意见.pdf', 'evidence')",
            [],
        )
        .unwrap();
        // M3.1：kind 的 remote 取值开始真正被使用（此前只是 CHECK 里允许）。
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind) VALUES ('r-remote', '/mnt/mirror', 'remote')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_operations (id, state, actor) VALUES ('op-1', 'planned', '界面操作')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_sync_jobs (id, root_id, operation_id, direction, actor)
             VALUES ('j-1', 'r-remote', 'op-1', 'both', '界面操作')",
            [],
        )
        .unwrap();

        // 远程观测：一条路径一个当前观测（PK 保证）。
        conn.execute(
            "INSERT INTO dossier_remote_state (root_id, path, blob_sha256, size)
             VALUES ('r-remote', '甲案/a.pdf', 'sha-a', 10)",
            [],
        )
        .unwrap();
        let clash = conn.execute(
            "INSERT INTO dossier_remote_state (root_id, path, blob_sha256, size)
             VALUES ('r-remote', '甲案/a.pdf', 'sha-b', 11)",
            [],
        );
        assert!(clash.is_err(), "同一根同一路径只能有一条当前观测");

        // casy 介入的项必须有 actor。
        conn.execute(
            "INSERT INTO dossier_sync_items
               (job_id, seq, kind, side, path, attribution, actor)
             VALUES ('j-1', 1, 'push_only_local', 'local', '甲案/a.pdf', 'casy', '界面操作')",
            [],
        )
        .unwrap();
        assert!(conn
            .execute(
                "INSERT INTO dossier_sync_items
                   (job_id, seq, kind, side, path, attribution, actor)
                 VALUES ('j-1', 2, 'push_only_local', 'local', '甲案/b.pdf', 'casy', NULL)",
                [],
            )
            .is_err());

        // 远程手改的项**不许**有 actor：这一层直接不允许，否则「不虚构修改者」
        // 只剩一句口号。
        conn.execute(
            "INSERT INTO dossier_sync_items
               (job_id, seq, kind, side, path, attribution, evidence_json)
             VALUES ('j-1', 3, 'same_path_two_blobs', 'remote', '甲案/a.pdf', 'remote_unknown',
                     '{\"remoteMtimeMs\":1}')",
            [],
        )
        .unwrap();
        assert!(conn
            .execute(
                "INSERT INTO dossier_sync_items
                   (job_id, seq, kind, side, path, attribution, actor)
                 VALUES ('j-1', 4, 'same_path_two_blobs', 'remote', '甲案/c.pdf',
                         'remote_unknown', '界面操作')",
                [],
            )
            .is_err());

        // 隔离区记录不能靠一句 UPDATE 悄悄回到 present：必须写 restored_at。
        conn.execute(
            "UPDATE dossier_remote_state SET state = 'quarantined'
             WHERE root_id = 'r-remote' AND path = '甲案/a.pdf'",
            [],
        )
        .unwrap();
        assert!(conn
            .execute(
                "UPDATE dossier_remote_state SET state = 'present'
                 WHERE root_id = 'r-remote' AND path = '甲案/a.pdf'",
                [],
            )
            .is_err());
        conn.execute(
            "UPDATE dossier_remote_state
             SET state = 'present', restored_at = datetime('now','localtime')
             WHERE root_id = 'r-remote' AND path = '甲案/a.pdf'",
            [],
        )
        .unwrap();
    }

    /// v60：结构快照三组表 + 归档副本回收必须留痕的触发器。
    ///
    /// 两个能力分表，不合成「备份」：结构快照只存内容身份与变更，不存字节；
    /// 归档副本存物理位置与复核实测哈希。混在一张表里就没法分别回答
    /// 「这次整理改了什么」和「这个内容还有没有可恢复的副本」。
    #[test]
    fn test_v60_structure_snapshots_and_archive_copies_are_two_capabilities() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();

        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind, protection_policy)
             VALUES ('r-arch', '/mnt/archive', 'managed', 'append_only')",
            [],
        )
        .unwrap();

        // 第一版结构快照：parent 为 NULL，所有条目都是 added。
        conn.execute(
            "INSERT INTO dossier_structure_snapshots
               (id, root_id, kind, parent_id, actor, note, blob_set_fingerprint,
                entry_count, total_size)
             VALUES ('s-1', 'r-arch', 'structure', NULL, '张三', '整理前', 'fp-1', 1, 10)",
            [],
        )
        .unwrap();
        // 第二版：相对第一版，一条 unchanged、一条 moved（带 from_path）。
        conn.execute(
            "INSERT INTO dossier_structure_snapshots
               (id, root_id, kind, parent_id, actor, note, blob_set_fingerprint,
                entry_count, total_size)
             VALUES ('s-2', 'r-arch', 'structure', 's-1', '张三', '整理后', 'fp-1', 2, 20)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_snapshot_entries
               (snapshot_id, path, blob_sha256, size, change, from_path)
             VALUES ('s-2', '甲案/a.pdf', 'sha-a', 10, 'unchanged', NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_snapshot_entries
               (snapshot_id, path, blob_sha256, size, change, from_path)
             VALUES ('s-2', '甲案/b.pdf', 'sha-a', 10, 'moved', '乙案/b.pdf')",
            [],
        )
        .unwrap();
        // 指纹相同 = 内容集合一致，差异只在路径。
        let same: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_structure_snapshots
                 WHERE blob_set_fingerprint = 'fp-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(same, 2);

        // 归档副本：复核实测哈希与内容身份一致才是可用副本。
        conn.execute(
            "INSERT INTO dossier_archive_copies
               (blob_sha256, root_id, location, transport, size, copied_by, verified_sha256, state)
             VALUES ('sha-a', 'r-arch', 'archive/甲案/a.pdf', 'local_share', 10, '张三', 'sha-a', 'present')",
            [],
        )
        .unwrap();
        // 逻辑删除可以。
        conn.execute(
            "UPDATE dossier_archive_copies SET state = 'logically_deleted',
               logically_deleted_at = datetime('now','localtime')
             WHERE blob_sha256 = 'sha-a' AND root_id = 'r-arch'",
            [],
        )
        .unwrap();
        // 传完复核算不过的副本记 damaged，不是 present。
        // 记成 present 的话，界面上会显示成「在」——一个坏副本装成可用备份，
        // 比没有备份更难发现。
        conn.execute(
            "INSERT INTO dossier_archive_copies
               (blob_sha256, root_id, location, transport, size, verified_sha256, state)
             VALUES ('sha-bad', 'r-arch', 'archive/坏/b.pdf', 'local_share', 10, 'sha-of-something-else', 'damaged')",
            [],
        )
        .unwrap();
        // 物理回收必须写 reclaimed_at，否则是绕过了更高权限的那条路。
        assert!(conn
            .execute(
                "UPDATE dossier_archive_copies SET state = 'reclaimed'
                 WHERE blob_sha256 = 'sha-a' AND root_id = 'r-arch'",
                [],
            )
            .is_err());
        conn.execute(
            "UPDATE dossier_archive_copies SET state = 'reclaimed',
               reclaimed_at = datetime('now','localtime')
             WHERE blob_sha256 = 'sha-a' AND root_id = 'r-arch'",
            [],
        )
        .unwrap();
    }

    /// v52：CHECK 约束限定根五种 / 集合八种 kind；resolved_at 可空且 NULL 是正常状态。
    #[test]
    fn test_v52_check_constraints_and_nullable_intake() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();

        // dossier_roots.kind 五种取值
        for kind in ["registered", "managed", "intake", "protected", "remote"] {
            conn.execute(
                "INSERT INTO dossier_roots (id, uri, kind) VALUES (?1, ?2, ?3)",
                rusqlite::params![format!("r-{kind}"), format!("/nas/{kind}"), kind],
            )
            .unwrap();
        }
        let bad_kind = conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind) VALUES ('r-bad', '/x', 'bogus')",
            [],
        );
        assert!(bad_kind.is_err(), "非法 root kind 应被 CHECK 拒绝");

        // dossier_collections.kind：export / rendered_view 已预留（M1 才使用）
        conn.execute(
            "INSERT INTO dossier_collections (id, kind, source_path) VALUES ('c1', 'directory', '/nas/a')",
            [],
        )
        .unwrap();
        let bad_collection = conn.execute(
            "INSERT INTO dossier_collections (id, kind) VALUES ('c2', 'bogus')",
            [],
        );
        assert!(bad_collection.is_err(), "非法 collection kind 应被 CHECK 拒绝");

        // dossier_intake.resolved_at 可空：NULL 是正常状态（未裁决）
        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category)
             VALUES ('f-v52', 'a.pdf', '/nas/a.pdf', 'evidence')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_intake (id, file_id, resolution, resolved_at)
             VALUES ('i-v52', 'f-v52', NULL, NULL)",
            [],
        )
        .unwrap();
        let unresolved: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_intake WHERE resolution IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unresolved, 1, "resolution=NULL 的行必须可查（部分索引覆盖）");

        // unclassified 是默认且永远合法
        conn.execute(
            "INSERT INTO dossier_intake (id, file_id, resolution, confidence, resolved_by, resolved_at)
             VALUES ('i-v52b', 'f-v52', 'unclassified', 'no_evidence', 'rule', datetime('now','localtime'))",
            [],
        )
        .unwrap();
        let bad_resolution = conn.execute(
            "INSERT INTO dossier_intake (id, file_id, resolution) VALUES ('i-v52c', 'f-v52', 'bogus')",
            [],
        );
        assert!(bad_resolution.is_err(), "非法 resolution 应被 CHECK 拒绝");
    }

    /// v52：case_files 重建后既有数据/rowid/FTS/触发器全部保留，case_id 放宽为可空，
    /// dossier 扩展列就位（实施计划 §3.2「case_files 扩展」）。
    #[test]
    fn test_v52_case_files_rebuild_preserves_rows_and_relaxes_case_id() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        apply_versions_up_to(&conn, 51);
        apply_conditional_segments(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO cases (id, case_name, client_name) VALUES ('c-v52', '测试案件', '测试客户');
             INSERT INTO case_files (id, case_id, file_name, file_path, file_size, category, knowledge_summary)
               VALUES ('f-v52', 'c-v52', '证据一.pdf', '/vault/证据一.pdf', 12, 'evidence', '摘要甲');
             INSERT INTO document_processing_jobs (id, file_id, status, source_sha256) VALUES ('j-v52', 'f-v52', 'queued', 'aa');",
        )
        .unwrap();
        let rowid_before: i64 = conn
            .query_row("SELECT rowid FROM case_files WHERE id='f-v52'", [], |r| {
                r.get(0)
            })
            .unwrap();
        // 重建前的完整列集合：重建后必须一列不少（v21/v29/条件补列的列都在这里）
        let columns_before = table_columns_of(&conn, "case_files");
        assert!(
            columns_before.iter().any(|c| c == "source_sha256"),
            "前置条件：v21 条件补列应已就位"
        );

        run_migrations(&conn, 51).unwrap();

        let columns_after = table_columns_of(&conn, "case_files");
        for column in &columns_before {
            assert!(
                columns_after.iter().any(|c| c == column),
                "重建后不得丢列 {column}（既有列：{columns_before:?}，重建后：{columns_after:?}）"
            );
        }
        for column in [
            "root_id",
            "relative_path",
            "blob_sha256",
            "original_name",
            "original_path",
            "management_mode",
            "path_state",
        ] {
            assert!(columns_after.iter().any(|c| c == column), "应新增 {column}");
        }

        // 既有行、rowid、字段全部保留
        let (name, size, summary, case_id): (String, i64, String, Option<String>) = conn
            .query_row(
                "SELECT file_name, file_size, knowledge_summary, case_id FROM case_files WHERE id='f-v52'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(name, "证据一.pdf");
        assert_eq!(size, 12);
        assert_eq!(summary, "摘要甲");
        assert_eq!(case_id.as_deref(), Some("c-v52"), "既有案件归属不得丢失");
        let rowid_after: i64 = conn
            .query_row("SELECT rowid FROM case_files WHERE id='f-v52'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(rowid_before, rowid_after, "rowid 必须保留（files_fts 依赖）");

        // FTS external-content 索引重建后仍可检索
        let fts_hits: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM files_fts WHERE files_fts MATCH '证据一'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fts_hits, 1, "重建后 files_fts 应仍可检索既有行");
        // FTS 插入触发器重建后仍工作
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, category, knowledge_summary)
             VALUES ('f-v52b', 'c-v52', '新检索词.pdf', '/vault/新检索词.pdf', 'evidence', '新检索词')",
            [],
        )
        .unwrap();
        let fts_new: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM files_fts WHERE files_fts MATCH '新检索词'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fts_new, 1, "重建后 FTS 插入触发器应继续索引");

        // 子表未被级联清空
        let jobs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM document_processing_jobs WHERE file_id='f-v52'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(jobs, 1, "重建不应级联清空 document_processing_jobs");

        // case_id 放宽为可空：项目级/待归类文件可以没有案件归属
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, category)
             VALUES ('f-v52c', NULL, '待归类.pdf', '/nas/待归类.pdf', 'evidence')",
            [],
        )
        .unwrap();
        // 原有 NOT NULL 列仍然生效
        let missing_name = conn.execute(
            "INSERT INTO case_files (id, file_path, category) VALUES ('f-v52d', '/x.pdf', 'evidence')",
            [],
        );
        assert!(missing_name.is_err(), "file_name NOT NULL 应仍然生效");

        // dossier 扩展列就位
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind) VALUES ('root-v52', '/nas/pohang', 'protected')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_blobs (sha256, size) VALUES (?1, 12)",
            rusqlite::params!["ab".repeat(32)],
        )
        .unwrap();
        conn.execute(
            "UPDATE case_files SET root_id='root-v52', relative_path='01-专利无效/a.pdf',
             blob_sha256=?1, original_name='证据一.pdf', original_path='/vault/证据一.pdf',
             management_mode='registered', path_state='stable' WHERE id='f-v52'",
            rusqlite::params!["ab".repeat(32)],
        )
        .unwrap();
        let (root_id, rel, path_state): (String, String, String) = conn
            .query_row(
                "SELECT root_id, relative_path, path_state FROM case_files WHERE id='f-v52'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(root_id, "root-v52");
        assert_eq!(rel, "01-专利无效/a.pdf");
        assert_eq!(path_state, "stable");

        // M0.1 要求的索引全部就位
        for index in [
            "idx_dossier_blobs_size",
            "idx_files_root_path",
            "idx_files_blob",
            "idx_dossier_collection_items_collection",
            "idx_dossier_field_observations_file_field",
            "idx_dossier_intake_unresolved",
        ] {
            let found: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name=?1",
                    [index],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            assert!(found > 0, "M0.1 要求索引 {index}");
        }
    }

    /// v52 幂等：从 v1 全量跑三遍仍停在 52，且 dossier 表不重复、数据不丢。
    #[test]
    fn test_v52_full_migration_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();
        run_migrations(&conn, 1).unwrap();
        run_migrations(&conn, 1).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        // 幂等判据是"停在当前版本且数据不丢"，不写死 52——v53 起每加一个里程碑
        // 这个数字就要改一次，写成 CURRENT_SCHEMA_VERSION 才是真的幂等断言。
        // 版本号只在这里出现一次，且必须是 CURRENT_SCHEMA_VERSION。
        // 曾经下面还有一条 `assert_eq!(version, 62, "...")` 把数字写死在文案里——
        // 每加一个迁移就要同步改一次，漏改就红，而这个文件上面的注释
        // （"不写死 52——v53 起每加一个里程碑这个数字就要改一次"）说的正是这件事。
        // 里程碑清单搬到 message 里当文档，不再承担判据。
        assert_eq!(
            version, CURRENT_SCHEMA_VERSION,
            "幂等重跑必须停在当前版本 v{}（v59 远程同步三表 + v60 结构快照与归档副本 + \
             v61 标准案卷核心骨架批次与条目 + v62 日程事件类型与提醒日期 + \
             v63 tasks.blocked_reason 补列）",
            CURRENT_SCHEMA_VERSION
        );
        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category)
             VALUES ('f-idem', 'a.pdf', '/nas/a.pdf', 'evidence')",
            [],
        )
        .unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    // ---------- v53 · dossier M1.1 命名策略与导出规格 ----------

    fn v53_table_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
            > 0
    }

    /// v52 → v53：user_version、四张表、v52 数据不丢、种子策略就位。
    /// 完成判据（实施计划 §6 M1.1）：迁移测试断言升级后 user_version == 53 且 v52 数据不丢。
    #[test]
    fn test_v53_naming_and_export_tables_keep_v52_data() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        // 先推到 v52 并塞入 v52 的数据（一个根 + 一个 blob + 一条 intake）。
        apply_versions_up_to(&conn, 52);
        apply_conditional_segments(&conn).unwrap();
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind) VALUES ('r-v53', '/nas/pu', 'protected')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_blobs (sha256, size) VALUES ('abc', 12)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files (id, file_name, file_path, category, root_id, relative_path, blob_sha256)
             VALUES ('f-v53', 'a.pdf', '/nas/pu/a.pdf', 'evidence', 'r-v53', 'a.pdf', 'abc')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_intake (id, file_id) VALUES ('i-v53', 'f-v53')",
            [],
        )
        .unwrap();
        let before: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(before, 52, "升级前 user_version 应为 52");
        assert!(!v53_table_exists(&conn, "dossier_naming_policies"));

        run_migrations(&conn, 52).unwrap();

        let after: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        // 同上：版本号不写死，里程碑清单只在 message 里当文档。
        assert_eq!(
            after, CURRENT_SCHEMA_VERSION,
            "v52 → 全量迁移应一路到当前版本 v{}（v54 视图表 + v55 导出补列 + v56 过程事件 + \
             v57 版本与保护 + v58 pin 的 DB 防线 + v59 远程同步三表 + \
             v60 结构快照与归档副本 + v61 标准案卷核心骨架批次与条目 + \
             v62 日程事件类型与提醒日期 + v63 tasks.blocked_reason 补列）",
            CURRENT_SCHEMA_VERSION
        );

        for table in [
            "dossier_naming_policies",
            "dossier_term_glossary",
            "dossier_export_specs",
            "dossier_exports",
        ] {
            assert!(v53_table_exists(&conn, table), "v53 应建表 {table}");
        }

        // v52 的数据一条不丢（M1.1 完成判据的另一半）。
        let roots: i64 = conn
            .query_row("SELECT COUNT(*) FROM dossier_roots", [], |r| r.get(0))
            .unwrap();
        assert_eq!(roots, 1);
        let files: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_files WHERE root_id = 'r-v53'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(files, 1);
        let intake: i64 = conn
            .query_row("SELECT COUNT(*) FROM dossier_intake WHERE resolution IS NULL", [], |r| r.get(0))
            .unwrap();
        assert_eq!(intake, 1, "resolution IS NULL 的待归类行必须仍在");
        let blobs: i64 = conn
            .query_row("SELECT COUNT(*) FROM dossier_blobs WHERE sha256 = 'abc'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(blobs, 1);

        // 种子策略：内置 zh / en 两套，且每语言唯一。
        let builtin: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_naming_policies WHERE is_builtin = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(builtin, 2, "内置策略应有 zh / en 两套");
        for language in ["zh", "en"] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM dossier_naming_policies WHERE language = ?1 AND is_builtin = 1",
                    [language],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "每语言只能有一套内置策略（部分唯一索引）");
        }
        // 术语表建结构但不预填翻译：空表才是对的（§6.5 人工核定）。
        let glossary: i64 = conn
            .query_row("SELECT COUNT(*) FROM dossier_term_glossary", [], |r| r.get(0))
            .unwrap();
        assert_eq!(glossary, 0, "术语表不得预填翻译");
    }

    /// v53：CHECK 约束与"未核定术语不得使用"的 schema 层保障。
    #[test]
    fn test_v53_check_constraints_and_glossary_confirmation() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();

        // 非法语言 / 投影 / 输出格式 / 冲突策略一律被 CHECK 拒绝。
        let bad_language = conn.execute(
            "INSERT INTO dossier_naming_policies (id, name, language, filename_template, directory_template)
             VALUES ('p-bad', 'x', 'fr', 'a', 'b')",
            [],
        );
        assert!(bad_language.is_err(), "非法 language 应被 CHECK 拒绝");

        let bad_projection = conn.execute(
            "INSERT INTO dossier_export_specs (id, name, projection, target_path_template)
             VALUES ('s-bad', 'x', 'by_mood', '/tmp/x')",
            [],
        );
        assert!(bad_projection.is_err(), "非法 projection 应被 CHECK 拒绝");

        let bad_format = conn.execute(
            "INSERT INTO dossier_export_specs (id, name, output_format, target_path_template)
             VALUES ('s-bad2', 'x', 'tar.gz', '/tmp/x')",
            [],
        );
        assert!(bad_format.is_err(), "非法 output_format 应被 CHECK 拒绝");

        // 铁律 4：conflict_policy 只有 fail。'overwrite' / 'rename' 在 schema 层就不存在，
        // 从根上杜绝"以后有人加一个自动覆盖策略"。
        for policy in ["overwrite", "rename", "suffix"] {
            let result = conn.execute(
                "INSERT INTO dossier_export_specs (id, name, conflict_policy, target_path_template)
                 VALUES (?1, 'x', ?2, '/tmp/x')",
                rusqlite::params![format!("s-{policy}"), policy],
            );
            assert!(result.is_err(), "conflict_policy={policy} 必须被拒绝");
        }
        conn.execute(
            "INSERT INTO dossier_export_specs (id, name, conflict_policy, target_path_template)
             VALUES ('s-ok', 'x', 'fail', '/tmp/x')",
            [],
        )
        .unwrap();

        // 导出批次状态机十态（§11）。
        for state in [
            "draft", "planned", "validating", "fs_prepared", "fs_moved",
            "db_committed", "verified", "completed", "needs_recovery", "failed",
        ] {
            conn.execute(
                "INSERT INTO dossier_exports (id, spec_id, state) VALUES (?1, 's-ok', ?2)",
                rusqlite::params![format!("e-{state}"), state],
            )
            .unwrap();
        }
        let bad_state = conn.execute(
            "INSERT INTO dossier_exports (id, spec_id, state) VALUES ('e-bad', 's-ok', 'half_done')",
            [],
        );
        assert!(bad_state.is_err(), "非法导出状态应被 CHECK 拒绝");

        // 术语表：未核定（confirmed_by/confirmed_at 为空）的行必须能被单独查出来，
        // 因为渲染引擎要跳过它们（M1.2「未核定的术语不用，回退到原词」）。
        conn.execute(
            "INSERT INTO dossier_term_glossary (id, policy_id, source_term, target_term)
             VALUES ('g-1', 'naming-builtin-zh', '起诉状', 'Complaint')",
            [],
        )
        .unwrap();
        let unconfirmed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_term_glossary WHERE confirmed_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unconfirmed, 1, "未核定条目必须可枚举");
        conn.execute(
            "UPDATE dossier_term_glossary SET confirmed_by = '律师', confirmed_at = datetime('now','localtime')
             WHERE id = 'g-1'",
            [],
        )
        .unwrap();
        let confirmed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_term_glossary WHERE confirmed_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(confirmed, 0);
    }

    /// v53 种子幂等：重跑迁移不覆盖用户改过的内置模板，也不重复建术语。
    #[test]
    fn test_v53_seed_is_idempotent_and_never_overwrites_user_edits() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        run_migrations(&conn, 1).unwrap();
        run_migrations(&conn, 1).unwrap();
        run_migrations(&conn, 1).unwrap();

        let policies: i64 = conn
            .query_row("SELECT COUNT(*) FROM dossier_naming_policies", [], |r| r.get(0))
            .unwrap();
        assert_eq!(policies, 2, "重跑不得产生第三套策略");

        // 用户改掉内置 zh 的模板后再跑迁移，改动必须保留。
        conn.execute(
            "UPDATE dossier_naming_policies SET filename_template = '{case_no}_{original_name}'
             WHERE id = 'naming-builtin-zh'",
            [],
        )
        .unwrap();
        run_migrations(&conn, 1).unwrap();
        let template: String = conn
            .query_row(
                "SELECT filename_template FROM dossier_naming_policies WHERE id = 'naming-builtin-zh'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(template, "{case_no}_{original_name}", "种子不得覆盖用户改过的模板");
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

// ============================================================
// v52 · dossier（案卷库）M0：身份、根、登记地基
// 依据 DOSSIER_IMPLEMENTATION_PLAN_2026-11-13.md §3.2「M0 建立」与 §5 M0.1。
// 只建表、约束、索引；不含任何业务逻辑。
// 两段必须同事务：case_files 的外键指向 dossier_roots / dossier_blobs，
// 这些表必须先在本迁移内建成，否则外键解析失败。
// ============================================================
pub const MIGRATION_V52_SQL: &str = r#"
-- ── dossier_blobs：内容身份。SHA-256 只证明字节相同，不证明同一材料或可删除。
CREATE TABLE IF NOT EXISTS dossier_blobs (
  sha256           TEXT PRIMARY KEY,
  size             INTEGER NOT NULL,
  first_seen_at    TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  last_verified_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_dossier_blobs_size ON dossier_blobs(size);

-- ── dossier_roots：存储根。uri 唯一（同一物理根不重复登记）。
--    kind 五种：registered 原地登记 / managed 经计划整理 / intake 受控收件 /
--    protected 只读校验 / remote 远程镜像（M3 才使用）。
--    online_state 与单文件缺失是不同状态（不变量 9：离线不是删除）。
CREATE TABLE IF NOT EXISTS dossier_roots (
  id                 TEXT PRIMARY KEY,
  workspace_id       TEXT,
  uri                TEXT NOT NULL UNIQUE,
  kind               TEXT NOT NULL CHECK(kind IN ('registered','managed','intake','protected','remote')),
  online_state       TEXT NOT NULL DEFAULT 'unknown'
                       CHECK(online_state IN ('unknown','online','offline','unmounted','degraded')),
  fingerprint        TEXT,
  protection_policy  TEXT NOT NULL DEFAULT 'readonly'
                       CHECK(protection_policy IN ('readonly','append_only','managed','custom')),
  sync_policy_json   TEXT,
  capabilities_json  TEXT,
  last_seen_at       TEXT,
  created_at         TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at         TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_roots_kind ON dossier_roots(kind);

-- ── dossier_documents：逻辑材料族。metadata_status 标记哪些字段仍是未知
--    （不变量 5：未知就是未知，不用 mtime/当前位置/模型常识补齐）。
CREATE TABLE IF NOT EXISTS dossier_documents (
  id              TEXT PRIMARY KEY,
  workspace_id    TEXT,
  display_title   TEXT,
  doc_type        TEXT,
  document_date   TEXT,
  metadata_status TEXT NOT NULL DEFAULT 'unknown'
                    CHECK(metadata_status IN ('unknown','partial','complete','conflicted')),
  notes           TEXT,
  created_at      TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at      TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_documents_type ON dossier_documents(doc_type);

-- ── dossier_collections：目录/快照/汇总/分发/邮件话题/原始包集合。
--    kind 取值来自 §3.2 枚举（共八种）；export / rendered_view 为 M1 预留，
--    M0 不得使用（见 DOSSIER_ISSUES.md：计划 §5 M0.1 写「七种」与 §3.2 枚举不一致）。
--    protection_policy 的继承是单向只读的（§3.3：修改集合策略不静默覆盖成员保护）。
CREATE TABLE IF NOT EXISTS dossier_collections (
  id                TEXT PRIMARY KEY,
  workspace_id      TEXT,
  kind              TEXT NOT NULL
                     CHECK(kind IN ('directory','snapshot','summary','distribution','mail_topic','package','export','rendered_view')),
  source_path       TEXT,
  parent_id         TEXT REFERENCES dossier_collections(id) ON DELETE SET NULL,
  captured_at       TEXT,
  protection_policy TEXT NOT NULL DEFAULT 'inherit'
                     CHECK(protection_policy IN ('inherit','readonly','append_only','managed','custom')),
  view_spec_json    TEXT,
  created_at        TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_collections_kind ON dossier_collections(kind);
CREATE INDEX IF NOT EXISTS idx_dossier_collections_parent ON dossier_collections(parent_id);

-- ── dossier_collection_items：集合成员及其当时路径/角色。
--    entry_path 是历史事实；文件改名不改变这份成员记录。
CREATE TABLE IF NOT EXISTS dossier_collection_items (
  collection_id TEXT NOT NULL REFERENCES dossier_collections(id) ON DELETE CASCADE,
  file_id       TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
  entry_path    TEXT,
  blob_sha256   TEXT REFERENCES dossier_blobs(sha256) ON DELETE SET NULL,
  role          TEXT,
  created_at    TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY (collection_id, file_id, entry_path)
);
CREATE INDEX IF NOT EXISTS idx_dossier_collection_items_collection ON dossier_collection_items(collection_id);

-- ── dossier_collection_links：集合间关系候选（mirror/snapshot/distribution/unpacked/summary）。
--    高覆盖率只是候选，不等于可删除（§5.4）。
CREATE TABLE IF NOT EXISTS dossier_collection_links (
  source_collection_id TEXT NOT NULL REFERENCES dossier_collections(id) ON DELETE CASCADE,
  target_collection_id TEXT NOT NULL REFERENCES dossier_collections(id) ON DELETE CASCADE,
  type                 TEXT NOT NULL
                         CHECK(type IN ('mirror','snapshot','distribution','unpacked','summary','unknown')),
  coverage_json        TEXT,
  evidence_json        TEXT,
  status               TEXT NOT NULL DEFAULT 'candidate'
                         CHECK(status IN ('candidate','confirmed','rejected')),
  created_at           TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY (source_collection_id, target_collection_id, type)
);
CREATE INDEX IF NOT EXISTS idx_dossier_collection_links_target ON dossier_collection_links(target_collection_id);

-- ── dossier_field_observations：字段候选与冲突，不直接冒充事实。
--    路径说 404、文件名说 405、正文指向另一专利时三项都保留并显示冲突。
CREATE TABLE IF NOT EXISTS dossier_field_observations (
  id               TEXT PRIMARY KEY,
  file_id          TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
  field            TEXT NOT NULL,
  raw_value        TEXT,
  normalized_value TEXT,
  source_type      TEXT NOT NULL
                     CHECK(source_type IN ('path','filename','content','scan','user','rule','ai','manifest')),
  source_locator   TEXT,
  extractor        TEXT,
  status           TEXT NOT NULL DEFAULT 'current'
                     CHECK(status IN ('current','superseded','conflicted','confirmed','rejected')),
  created_at       TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_field_observations_file_field
  ON dossier_field_observations(file_id, field);

-- ── dossier_evidence_assignments：证据/附件编号是分配关系，不是文件固有属性。
--    编号只在 案件 + 提交方 + 批次 作用域内有意义。
CREATE TABLE IF NOT EXISTS dossier_evidence_assignments (
  id               TEXT PRIMARY KEY,
  case_id          TEXT REFERENCES cases(id) ON DELETE CASCADE,
  process_event_id TEXT,
  party_role       TEXT,
  evidence_label   TEXT,
  document_id      TEXT REFERENCES dossier_documents(id) ON DELETE SET NULL,
  file_id          TEXT REFERENCES case_files(id) ON DELETE CASCADE,
  evidence_json    TEXT,
  created_at       TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_evidence_case ON dossier_evidence_assignments(case_id);
CREATE INDEX IF NOT EXISTS idx_dossier_evidence_file ON dossier_evidence_assignments(file_id);

-- ── dossier_derivations：节选/合并/翻译/签署/扫描/OCR 谱系。
--    dossier_representations 尚未建立（不在 M0 表清单内），故此处不建外键；
--    mapping_json 的节选页码映射语义见设计文档 §10.1（M0.7 已补稿）。
CREATE TABLE IF NOT EXISTS dossier_derivations (
  id                        TEXT PRIMARY KEY,
  source_representation_id  TEXT,
  derived_representation_id TEXT,
  kind                      TEXT NOT NULL
                              CHECK(kind IN ('excerpt','merge','translation','signature','scan','ocr','unlock','compress','rerender','unknown')),
  mapping_json              TEXT,
  status                    TEXT NOT NULL DEFAULT 'candidate'
                              CHECK(status IN ('candidate','confirmed','rejected')),
  evidence_json             TEXT,
  created_at                TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_derivations_source ON dossier_derivations(source_representation_id);
CREATE INDEX IF NOT EXISTS idx_dossier_derivations_derived ON dossier_derivations(derived_representation_id);

-- ── dossier_intake：新增文件 triage。
--    resolved_at 可空，且 NULL 是正常状态：未裁决不等于缺失，「先放着」是合法终态，
--    不设期限、不因无法归类而拒绝或隐藏文件（不变量 13）。
--    resolution 的 NULL 与 'unclassified' 是两种状态：
--      NULL         = 尚未跑过 triage（索引 idx_dossier_intake_unresolved 的覆盖对象）
--      unclassified = 已跑过 triage 但没有任何证据，默认且永远合法
CREATE TABLE IF NOT EXISTS dossier_intake (
  id             TEXT PRIMARY KEY,
  file_id        TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
  source_kind    TEXT NOT NULL DEFAULT 'unknown'
                   CHECK(source_kind IN ('registered_dir','managed_dir','intake_root','download','mail_attachment','clipboard','unknown')),
  source_uri     TEXT,
  observed_at    TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  candidates_json TEXT,
  confidence     TEXT CHECK(confidence IN ('certain','likely','multiple_candidates','no_evidence')),
  resolution     TEXT CHECK(resolution IN ('unclassified','case_stage','existing_document','existing_collection','new_document','duplicate')),
  resolved_by    TEXT,
  resolved_at    TEXT,
  created_at     TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at     TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_intake_file ON dossier_intake(file_id);
CREATE INDEX IF NOT EXISTS idx_dossier_intake_unresolved ON dossier_intake(resolution) WHERE resolution IS NULL;

-- ── dossier_proposals：提案。规则与用户裁决都只写候选，物理执行另走操作计划。
CREATE TABLE IF NOT EXISTS dossier_proposals (
  id                   TEXT PRIMARY KEY,
  kind                 TEXT NOT NULL,
  target_id            TEXT,
  payload_json         TEXT NOT NULL,
  evidence_json        TEXT,
  field_confidence_json TEXT,
  input_fingerprint    TEXT,
  status               TEXT NOT NULL DEFAULT 'pending'
                         CHECK(status IN ('pending','confirmed','rejected','superseded')),
  created_at           TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  resolved_at          TEXT
);
CREATE INDEX IF NOT EXISTS idx_dossier_proposals_status ON dossier_proposals(status, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_dossier_proposals_target ON dossier_proposals(kind, target_id);

-- ── dossier_operations / dossier_operation_items：操作批次与逐项恢复（§11 状态机）。
--    M0 只建表；执行器在后续里程碑（见 DOSSIER_ISSUES.md）。
CREATE TABLE IF NOT EXISTS dossier_operations (
  id         TEXT PRIMARY KEY,
  plan_hash  TEXT,
  state      TEXT NOT NULL DEFAULT 'draft'
               CHECK(state IN ('draft','planned','validating','fs_prepared','fs_moved','db_committed','verified','completed','needs_recovery','failed')),
  actor      TEXT,
  reason     TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_operations_state ON dossier_operations(state, created_at DESC);

CREATE TABLE IF NOT EXISTS dossier_operation_items (
  operation_id   TEXT NOT NULL REFERENCES dossier_operations(id) ON DELETE CASCADE,
  file_id        TEXT REFERENCES case_files(id) ON DELETE SET NULL,
  expected_sha256 TEXT,
  source         TEXT,
  destination    TEXT,
  phase          TEXT NOT NULL DEFAULT 'planned'
                  CHECK(phase IN ('planned','validated','prepared','moved','committed','verified','failed','skipped')),
  error          TEXT,
  created_at     TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY (operation_id, file_id, source)
);

"#;
/// v52 第二段：`case_files` 落入 dossier 扩展列并把 `case_id` 放宽为可空。
///
/// 放在条件执行段而不是 MIGRATION_V52_SQL，原因有三：
/// 1. 本仓库惯例：`ALTER TABLE` 无 IF NOT EXISTS，裸进版本化迁移会在失败重试时
///    duplicate column 永久卡死，故列级变更一律走条件段（v11/v13/v15/v20 同）；
/// 2. 重建要按名拷贝 `ocr_status` / `index_status` / `ocr_text`（`ocr_text` 存已抽取正文，
///    丢了就是数据丢失），而这三列由条件段补齐，只有条件段能保证它们就位；
/// 3. 以 `case_id` 是否仍为 NOT NULL 为守卫天然幂等：重建成功后不再重跑。
///
/// SQLite 无法原地去掉列的 NOT NULL，必须走「建新表 → 带 rowid 拷数据 → 换名 →
/// 重建 FTS/索引/触发器」的标准重建。约束：
/// - rowid 显式拷贝：files_fts 是 external-content 表，rowid 一变索引即错位；
/// - 既有列名、类型、默认值、CHECK 全部保持原样，只是 case_id 变为可空；
/// - 重建期间 run_migrations 已把 foreign_keys 置 OFF，DROP 不会级联清空
///   document_pages / fact_nodes 等子表；换名后这些表按名重新解析外键；
/// - FTS 表在内容表被 DROP 后内部状态会损坏（v23 实测），必须一并丢弃重建并重灌；
/// - 换名必须开 legacy_alter_table：RENAME 在 SQLCipher 3.45.3 上会重解析库内全部
///   触发器并校验其引用的列，而 fact_history_* 引用 case_files、trg_cases_to_proj_*
///   引用 cases.raw_track（后者也由条件段补齐），在 case_files 缺席的窗口必然报错。
///   legacy 模式下 RENAME 只改表名、不动其它对象，这些触发器按名继续解析到
///   重建后的 case_files。本仓库运行期没有任何 ALTER TABLE RENAME，该连接级开关
///   无外溢影响。
pub const CASE_FILES_DOSSIER_EXTENSION_V52_SQL: &str = r#"

-- ── case_files 扩展（§3.2「case_files 扩展）：file instance 权威表继续沿用现有 ID。
--    root_id + relative_path 是逻辑定位；绝对挂载路径只是根当前的连接属性。
--    case_id 同时放宽为可空：项目级/待归类文件没有案件归属，
--    不得为它们制造假的「共享案件」（设计文档 §3.3 兼容策略）。
--    SQLite 无法原地去掉列的 NOT NULL，必须走标准重建：
--    建新表 → 带 rowid 拷数据 → 换名 → 重建 FTS/索引/触发器。约束：
--    - rowid 显式拷贝：files_fts 是 external-content 表，rowid 一变索引即错位；
--    - 既有列名、类型、默认值、CHECK 全部保持原样，只是 case_id 变为可空；
--    - 重建期间 run_migrations 已把 foreign_keys 置 OFF，DROP 不会级联清空
--      document_pages / fact_nodes 等子表；换名后这些表按名重新解析外键；
--    - FTS 表在内容表被 DROP 后内部状态会损坏（v23 实测），必须一并丢弃重建并重灌；
--    - 换名必须开 legacy_alter_table：RENAME 在 SQLCipher 3.45.3 上会重解析库内
--      全部触发器并校验其引用的列，而 fact_history_* 引用 case_files、
--      trg_cases_to_proj_* 引用 cases.raw_track（后者要到条件补列段才补齐），
--      在 case_files 缺席的窗口必然报错。legacy 模式下 RENAME 只改表名、
--      不动其它对象，这些触发器按名继续解析到重建后的 case_files。
--      本仓库运行期没有任何 ALTER TABLE RENAME，故该连接级开关无外溢影响。

PRAGMA legacy_alter_table=ON;

DROP TABLE IF EXISTS case_files_v52;
CREATE TABLE case_files_v52 (
  id              TEXT PRIMARY KEY,
  case_id         TEXT REFERENCES cases(id) ON DELETE CASCADE,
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
  updated_at      TEXT DEFAULT (datetime('now','localtime')),
  deleted_at      TEXT,
  ocr_status      TEXT DEFAULT 'pending' CHECK(ocr_status IN ('pending','processing','completed','failed')),
  index_status    TEXT DEFAULT 'pending' CHECK(index_status IN ('pending','processing','completed','failed')),
  ocr_text        TEXT,
  source_sha256       TEXT,
  searchable_pdf_path TEXT,
  document_ir_path    TEXT,
  ocr_markdown_path   TEXT,
  ocr_engine          TEXT,
  ocr_error           TEXT,
  root_id         TEXT REFERENCES dossier_roots(id) ON DELETE SET NULL,
  relative_path   TEXT,
  blob_sha256     TEXT REFERENCES dossier_blobs(sha256) ON DELETE SET NULL,
  original_name   TEXT,
  original_path   TEXT,
  management_mode TEXT CHECK(management_mode IN ('registered','managed','intake')),
  path_state      TEXT NOT NULL DEFAULT 'unknown'
    CHECK(path_state IN ('unknown','stable','unstable','missing','moved','hash_mismatch','offline')),
  scan_size       INTEGER,
  scan_mtime_ms   INTEGER,
  scan_inode      INTEGER,
  scan_checked_at TEXT
);

INSERT INTO case_files_v52 (rowid, id, case_id, file_name, file_path, file_size, file_type,
  category, sub_category, source_inbox_id, source_type, knowledge_mark, knowledge_summary,
  knowledge_keywords, document_date, created_at, updated_at, deleted_at, ocr_status, index_status, ocr_text,
  source_sha256, searchable_pdf_path, document_ir_path, ocr_markdown_path, ocr_engine, ocr_error)
SELECT rowid, id, case_id, file_name, file_path, file_size, file_type,
  category, sub_category, source_inbox_id, source_type, knowledge_mark, knowledge_summary,
  knowledge_keywords, document_date, created_at, updated_at, deleted_at, ocr_status, index_status, ocr_text,
  source_sha256, searchable_pdf_path, document_ir_path, ocr_markdown_path, ocr_engine, ocr_error
FROM case_files;

DROP TABLE case_files;
ALTER TABLE case_files_v52 RENAME TO case_files;

PRAGMA legacy_alter_table=OFF;

-- files_fts 随内容表重建丢弃后重建，避免 external-content 状态损坏
DROP TABLE IF EXISTS files_fts;
CREATE VIRTUAL TABLE files_fts USING fts5(
  file_name, knowledge_summary, knowledge_keywords,
  content=case_files, content_rowid=rowid
);
INSERT INTO files_fts(files_fts) VALUES('rebuild');

CREATE INDEX IF NOT EXISTS idx_files_case ON case_files(case_id);
CREATE INDEX IF NOT EXISTS idx_files_category ON case_files(category);
CREATE INDEX IF NOT EXISTS idx_files_knowledge ON case_files(knowledge_mark);
CREATE INDEX IF NOT EXISTS idx_files_live ON case_files(case_id, deleted_at);
CREATE INDEX IF NOT EXISTS idx_files_root_path ON case_files(root_id, relative_path);
CREATE INDEX IF NOT EXISTS idx_files_blob ON case_files(blob_sha256);

CREATE TRIGGER IF NOT EXISTS trg_files_ai AFTER INSERT ON case_files BEGIN
  INSERT INTO files_fts(rowid, file_name, knowledge_summary, knowledge_keywords)
  VALUES (new.rowid, new.file_name, new.knowledge_summary, new.knowledge_keywords);
END;
CREATE TRIGGER IF NOT EXISTS trg_files_ad AFTER DELETE ON case_files BEGIN
  INSERT INTO files_fts(files_fts, rowid, file_name, knowledge_summary, knowledge_keywords)
  VALUES ('delete', old.rowid, old.file_name, old.knowledge_summary, old.knowledge_keywords);
END;
CREATE TRIGGER IF NOT EXISTS trg_files_updated
AFTER UPDATE ON case_files FOR EACH ROW
BEGIN
  UPDATE case_files SET updated_at = datetime('now','localtime') WHERE id = NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS trg_files_au AFTER UPDATE OF file_name,knowledge_summary,knowledge_keywords ON case_files
WHEN OLD.file_name IS NOT NEW.file_name OR OLD.knowledge_summary IS NOT NEW.knowledge_summary OR OLD.knowledge_keywords IS NOT NEW.knowledge_keywords
BEGIN
  INSERT INTO files_fts(files_fts,rowid,file_name,knowledge_summary,knowledge_keywords)
    VALUES('delete',OLD.rowid,OLD.file_name,OLD.knowledge_summary,OLD.knowledge_keywords);
  INSERT INTO files_fts(rowid,file_name,knowledge_summary,knowledge_keywords)
    VALUES(NEW.rowid,NEW.file_name,NEW.knowledge_summary,NEW.knowledge_keywords);
END;
CREATE TRIGGER IF NOT EXISTS trg_files_remove AFTER UPDATE OF deleted_at ON case_files
WHEN OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL
BEGIN
  UPDATE document_processing_jobs SET status='cancelled',error_code='FILE_REMOVED',
    error_message='文件登记已移除',updated_at=datetime('now','localtime')
    WHERE file_id=NEW.id AND status IN ('queued','running');
END;

"#;

/// v53：M1 呈现与导出地基（§3.2「M1 建立」）。
///
/// 四张表一次建齐：命名策略、术语表、导出规格、导出批次。
///
/// 设计要点：
/// - `dossier_naming_policies` 的 `is_builtin` 区分内置 zh/en 与用户自定义；
///   内置行的 id 固定（`naming-builtin-zh` / `naming-builtin-en`），种子数据用
///   `INSERT OR IGNORE`，用户改过模板后不会被下一次迁移覆盖回默认值。
/// - `dossier_term_glossary.confirmed_by` / `confirmed_at` 是**人工核定**的凭据。
///   二者为空的术语一律不得使用（回退原词），所以这里不预填任何翻译——
///   预填等于把未经核定的翻译塞进用户的案卷名（§6.5「术语表人工核定界面」）。
/// - `dossier_export_specs.conflict_policy` 只有 `fail` 一个合法值：目标已存在即停止该项
///   并报错，绝不自动追加 `-1`（铁律 4）。不提供 `overwrite` / `rename` 选项，
///   是从 schema 上杜绝"以后有人加一个覆盖策略"。
/// - `dossier_exports.state` 复用 §11 操作状态机的十个状态，导出批次与
///   `dossier_operations` 一一对应（M1.4 接线，M1.1 只建表）。
pub const MIGRATION_V53_SQL: &str = r#"

-- ── dossier_naming_policies：每语言一套命名策略（§3.2 / §6.5）。
--    glossary_version 单调递增：术语表每次被人工核定都升一次，导出批次据此证明
--    "这批文件名是用哪一版术语渲染的"（M1.5 manifest 不可清理的原因之一）。
CREATE TABLE IF NOT EXISTS dossier_naming_policies (
  id                 TEXT PRIMARY KEY,
  name               TEXT NOT NULL,
  language           TEXT NOT NULL CHECK(language IN ('zh','en','other')),
  filename_template  TEXT NOT NULL,
  directory_template TEXT NOT NULL,
  glossary_version   INTEGER NOT NULL DEFAULT 0,
  is_builtin         INTEGER NOT NULL DEFAULT 0 CHECK(is_builtin IN (0,1)),
  notes              TEXT,
  created_at         TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at         TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_dossier_naming_policy_builtin
  ON dossier_naming_policies(language) WHERE is_builtin = 1;

-- ── dossier_term_glossary：中英术语对照，人工核定后才生效。
--    confirmed_by / confirmed_at 为空 = 未核定 = 渲染时不用这个词，回退原词。
CREATE TABLE IF NOT EXISTS dossier_term_glossary (
  id            TEXT PRIMARY KEY,
  policy_id     TEXT NOT NULL REFERENCES dossier_naming_policies(id) ON DELETE CASCADE,
  source_term   TEXT NOT NULL,
  target_term   TEXT NOT NULL,
  domain        TEXT,
  confirmed_by  TEXT,
  confirmed_at  TEXT,
  notes         TEXT,
  created_at    TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at    TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_glossary_policy ON dossier_term_glossary(policy_id);
-- 未核定条目要能被界面单独列出（"还有 N 条等你核定"）。
CREATE INDEX IF NOT EXISTS idx_dossier_glossary_unconfirmed
  ON dossier_term_glossary(policy_id) WHERE confirmed_at IS NULL;

-- ── dossier_export_specs：导出规格，全维度（§3.2 / M1.4）。
--    scope_query_json / form_filter_json / exclusion_rules_json / attachments_json
--    四个 JSON 列分别是：范围查询、形态取舍、排除规则、附加生成物。
--    exclusion_rules_json 不是可选项：内部批注、分析稿、报价信息必须可配置排除
--    （律所保密义务，设计文档 §6.5 / 实施计划 M1.4）。
CREATE TABLE IF NOT EXISTS dossier_export_specs (
  id                    TEXT PRIMARY KEY,
  name                  TEXT NOT NULL,
  scope_query_json      TEXT NOT NULL DEFAULT '{}',
  projection            TEXT NOT NULL DEFAULT 'by_case'
                          CHECK(projection IN ('by_case','by_stage','by_evidence','by_batch')),
  language              TEXT NOT NULL DEFAULT 'zh' CHECK(language IN ('zh','en','other')),
  naming_policy_id      TEXT REFERENCES dossier_naming_policies(id) ON DELETE SET NULL,
  form_filter_json      TEXT,
  exclusion_rules_json  TEXT,
  attachments_json      TEXT,
  output_format         TEXT NOT NULL DEFAULT 'directory'
                          CHECK(output_format IN ('directory','zip','both')),
  target_path_template  TEXT NOT NULL,
  conflict_policy       TEXT NOT NULL DEFAULT 'fail' CHECK(conflict_policy IN ('fail')),
  created_at            TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at            TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_export_specs_policy ON dossier_export_specs(naming_policy_id);

-- ── dossier_exports：导出批次与回执（§3.2 / M1.4–M1.5）。
--    manifest_json 永久保留：字节可按保留策略清理，manifest 不可清理
--    （"什么时间把哪些文件的哪些版本发给了谁"是披露历史的唯一凭据）。
--    blob_set_fingerprint + coverage_json 是导出的可信度证明：源选择集与
--    导出产物集合的比对结果，100% 覆盖才算导全了。
CREATE TABLE IF NOT EXISTS dossier_exports (
  id                   TEXT PRIMARY KEY,
  spec_id              TEXT NOT NULL REFERENCES dossier_export_specs(id) ON DELETE CASCADE,
  spec_version         INTEGER NOT NULL DEFAULT 1,
  state                TEXT NOT NULL DEFAULT 'draft'
                         CHECK(state IN ('draft','planned','validating','fs_prepared','fs_moved',
                                         'db_committed','verified','completed','needs_recovery','failed')),
  target_path          TEXT,
  manifest_json        TEXT,
  blob_set_fingerprint TEXT,
  coverage_json        TEXT,
  process_event_id     TEXT,
  actor                TEXT,
  created_at           TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  completed_at         TEXT
);
CREATE INDEX IF NOT EXISTS idx_dossier_exports_spec ON dossier_exports(spec_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_dossier_exports_state ON dossier_exports(state) WHERE state NOT IN ('completed');

"#;

/// v54：`dossier_saved_views`（M1.3 视图规格与投影）。
///
/// 设计文档 §3.3 把它列为**基表**（`id, name, query_json, sort_json`，职责"虚拟资料库和
/// 保存搜索"），但 M0 的表清单里没有它，M0.6 的五个内置视图是即时 SQL 查询、不需要持久化。
/// 到 M1.3 才第一次需要它，于是连同 M1 扩展列一次建齐——这比"先建基表再 ALTER 加四列"
/// 少一次迁移，也不会留下一个中间版本让降级回归测试重放。
///
/// M1 扩展列（实施计划 §6 M1.3 / §3.3）：
/// - `projection`：by_case / by_stage / by_evidence / by_batch。**投影是查询，不是物理目录**
///   （M1.3 明确"不生成第二套物理目录树"），所以这一列只是给保存的查询贴标签，
///   不驱动任何文件系统动作。
/// - `language` / `naming_policy_id`：这个视图**渲染提案名**时用的语言与策略。
///   与 `dossier_export_specs` 的同名列语义一致，但不等于"会导出"——区分
///   「查询视图」与「可导出视图」靠的是 `exportable`，不是策略列。
/// - `exportable`：这个保存视图是否允许被导出规格直接引用。查询视图默认 0。
/// - `view_spec_json`：投影渲染出的分组/条目缓存与排序偏好。**缓存可丢**：
///   清空后下次查询重算，不影响正确性（投影是纯查询）。
pub const MIGRATION_V54_SQL: &str = r#"

CREATE TABLE IF NOT EXISTS dossier_saved_views (
  id               TEXT PRIMARY KEY,
  name             TEXT NOT NULL,
  query_json       TEXT NOT NULL DEFAULT '{}',
  sort_json        TEXT,
  projection       TEXT NOT NULL DEFAULT 'by_case'
                     CHECK(projection IN ('by_case','by_stage','by_evidence','by_batch')),
  language         TEXT NOT NULL DEFAULT 'zh' CHECK(language IN ('zh','en','other')),
  naming_policy_id TEXT REFERENCES dossier_naming_policies(id) ON DELETE SET NULL,
  exportable       INTEGER NOT NULL DEFAULT 0 CHECK(exportable IN (0,1)),
  view_spec_json   TEXT,
  created_at       TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at       TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_dossier_saved_views_name ON dossier_saved_views(name);
CREATE INDEX IF NOT EXISTS idx_dossier_saved_views_policy ON dossier_saved_views(naming_policy_id);

"#;

/// v55：`dossier_exports` 补两列（M1.4 导出引擎的恢复协议需要它们）。
///
/// - `error`：失败/需恢复时的**原因**。成功行为 NULL。M1.4 之前失败只有 state，
///   没有原因，恢复协议无法判断该续跑还是该回滚，界面也说不清"为什么失败"。
/// - `created_target_dir`：目标目录是否由本批创建。回滚只许删本批建的目录
///   与本批写的文件（铁律：删除不默认传播），所以必须把这一点记下来，
///   不能靠"现在空着"倒推。
///
/// 走条件补列段而不是版本化 SQL：本仓库 ALTER TABLE 一律幂等补列（v11/v13/v15/v20 同），
/// 版本化迁移可能被降级 user_version 的回归测试重放。
pub const MIGRATION_V55_SQL: &str = r#"
-- 两列由 apply_conditional_segments 幂等补列；这里只留说明，不写 DDL。
"#;

/// v56：`dossier_process_events` + `dossier_process_event_items`（M1.5 导出即披露事件），
/// 以及两条**保护 manifest 的触发器**。
///
/// 设计依据：设计文档 §3.2 / §12.4；实施计划 §6 M1.5。
///
/// 为什么事件单独建表而不塞进 `dossier_exports` 的几列：
/// 「什么时间把哪些文件的哪些版本发给了谁」是**披露历史**，它的时间轴比导出批次长 ——
/// 同一个卷宗会被反复导出给不同对象，而导出批次只回答"这一次写了什么"。
/// 事件表回答"发给谁"，两者是一对多（一次导出 = 一条事件，一条事件对应一批文件版本）。
///
/// 两条触发器是"manifest 不可清理"的**数据库层落地**（M1.5 完成判据第 3 条）：
/// 保留策略清理的是字节，manifest 是披露历史的唯一凭据，所以不允许被清空，
/// 也不允许把已完成的批次整行删掉。放在 DB 层而不是只放在 Rust 代码里，
/// 是因为清理路径将来会越来越多（M2.4 保留策略、M3 快照），每加一条都要记得排除
/// manifest——靠人记不如靠约束。
///
/// `dossier_process_events.document_id` 按设计稿 §3.2 保留，但**不建外键**：
/// `dossier_documents` 与 `case_files` 的关联尚未建立（同 F-3），建了外键只会得到
/// 一串永远为 NULL 的列和一条骗人的约束。
pub const MIGRATION_V56_SQL: &str = r#"

CREATE TABLE IF NOT EXISTS dossier_process_events (
  id             TEXT PRIMARY KEY,
  type           TEXT NOT NULL
                 CHECK(type IN ('draft','review','send','submit','receive','disclose',
                                'export_client','export_court','export_opposing','export_internal',
                                'note','other')),
  document_id    TEXT,
  export_id      TEXT REFERENCES dossier_exports(id) ON DELETE CASCADE,
  -- 收件方/受众。**未知留空**：不写"相关方""客户"这类占位词充数。
  recipient      TEXT,
  recipient_kind TEXT CHECK(recipient_kind IN ('client','court','opposing','internal','agent','other')),
  channel        TEXT,
  -- 事件发生时间。导出类事件取导出完成时刻（这是操作事实，不是对文书日期的推测）；
  -- 没有证据的事件留空，不用 created_at 冒充。
  occurred_at    TEXT,
  actor          TEXT,
  subject        TEXT,
  -- 快照：入选/排除项数、两个指纹、术语表版本。事件发生时的事实，事后不改。
  payload_json   TEXT,
  created_at     TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_process_events_type
  ON dossier_process_events(type, occurred_at DESC);
CREATE INDEX IF NOT EXISTS idx_dossier_process_events_export ON dossier_process_events(export_id);
CREATE INDEX IF NOT EXISTS idx_dossier_process_events_recipient
  ON dossier_process_events(recipient_kind, occurred_at DESC);

-- ── 事件逐项：哪些文件的哪个版本发给了谁。
--    blob_sha256 是"哪个版本"的凭据：同名文件换内容就是另一个 blob，
--    所以披露历史必须记 blob，不能只记文件名。
--    file_id 设 ON DELETE SET NULL：文件实例被清理后，披露记录仍在
--    （"当时发出去的是这个哈希"不因本地文件消失而变成不存在）。
CREATE TABLE IF NOT EXISTS dossier_process_event_items (
  event_id     TEXT NOT NULL REFERENCES dossier_process_events(id) ON DELETE CASCADE,
  file_id      TEXT REFERENCES case_files(id) ON DELETE SET NULL,
  blob_sha256  TEXT,
  destination  TEXT,
  created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY (event_id, file_id, destination)
);
CREATE INDEX IF NOT EXISTS idx_dossier_process_event_items_file
  ON dossier_process_event_items(file_id, event_id);
-- 反查"这个 blob 什么时候发给过谁"（§12.4 分发集合的数据源之一）。
CREATE INDEX IF NOT EXISTS idx_dossier_process_event_items_blob
  ON dossier_process_event_items(blob_sha256, event_id);

-- manifest 不可清空。空串与 NULL 一律拒绝：清空 manifest 等于抹掉披露凭据。
CREATE TRIGGER IF NOT EXISTS trg_dossier_exports_manifest_kept
BEFORE UPDATE OF manifest_json ON dossier_exports
WHEN NEW.manifest_json IS NULL OR length(trim(NEW.manifest_json)) = 0
BEGIN
  SELECT RAISE(ABORT, 'dossier_exports.manifest_json 是披露历史凭据，不可清空');
END;

-- 已完成的导出批次不可整行删除。规格删除已经在前一层拦过（有批次就不许删规格），
-- 这条触发器兜住直接删批次与将来的任何清理路径。
CREATE TRIGGER IF NOT EXISTS trg_dossier_exports_completed_kept
BEFORE DELETE ON dossier_exports
WHEN OLD.state = 'completed'
BEGIN
  SELECT RAISE(ABORT, '已完成的导出批次不可删除：披露历史必须可查');
END;

"#;


/// v57：版本四分离与定稿保护（M2.1 / M2.2 / M2.3）。
///
/// **任务 05 写的是「Schema v54」，实际用 v57**：v54/v55/v56 已经分别被
/// M1.3 的保存视图、M1.4 的导出补列、M1.5 的披露事件占掉。版本号按仓库既有顺序
/// 递增，不改前面三个。已登记到 DOSSIER_ISSUES.md H-1。
///
/// `dossier_revisions` **不在任何已建表清单里**（设计稿 §3.2 有定义，M0.1 没建），
/// 所以这次是连基表一起建，不是 ALTER。基表列取自 §3.2，五个新列来自实施计划 §3.2 M2。
///
/// 版本四分离（M2.2）落在列上而不是约定上：
/// - `version_major` / `version_minor`：**用户在 check-in 时选**，不是系统自动决定
///   （LogicalDOC / OpenKM 模式）。列上带 CHECK 只防负数，不防业务规则。
/// - `metadata_version`：元数据双计数器的元数据一侧。任何元数据变更都递增，
///   **不产生新 revision**——"只改个案号，文件版本号就从 3 跳到 4" 是错的。
/// - `source` 四值：manual / auto / export / revert。`revert` 见下。
/// - `order_basis`：版本顺序的依据。`version_label` 时"未核定就不猜"由 Rust 侧保证，
///   这里只记"当前按什么排"。
///
/// 回滚建模为新 revision（Flare Online 模式）：`source='revert'` 的新行，
/// `supersedes_id` 指向**被回滚到的那个版本**（任务 05 自检 6 的字面要求），
/// `reverted_from_id` 记下回滚前的那一版——少了这一列，版本链就断在回滚点上，
/// "谁在什么时候从哪一版退到哪一版"答不出来。回滚动作本身写在 revision 行里
/// （author / change_note / created_at 三件套都是新的），所以再次回滚不会抹掉第一次。
pub const MIGRATION_V57_SQL: &str = r#"

-- ── dossier_revisions：编辑/范围版本。设计稿 §3.2 + 实施计划 §3.2 M2 扩展。
--    document_id 与 file_id 都可空且**都不猜**：归属未知不等于要造一个假的 document。
--    blob_sha256 指向这一版的内容；NULL = 这一版没有登记内容（例如纯元数据修订）。
CREATE TABLE IF NOT EXISTS dossier_revisions (
  id                TEXT PRIMARY KEY,
  document_id       TEXT REFERENCES dossier_documents(id) ON DELETE CASCADE,
  file_id           TEXT REFERENCES case_files(id) ON DELETE SET NULL,
  blob_sha256       TEXT REFERENCES dossier_blobs(sha256) ON DELETE SET NULL,
  -- 文件版本号：用户在 check-in 时选 major/minor。默认 1.0 只用于"第一条 revision"，
  -- 之后每一版都由人给——系统自动决定的版本号会把编辑历史变成猜谜。
  version_major     INTEGER NOT NULL DEFAULT 1 CHECK(version_major >= 1),
  version_minor     INTEGER NOT NULL DEFAULT 0 CHECK(version_minor >= 0),
  -- 原文里的版本串与排序键。未核定就留空（不变量 3）：不用 mtime/文件名猜版本。
  version_label_raw TEXT,
  version_sort      TEXT,
  order_basis       TEXT NOT NULL DEFAULT 'checkin_time'
                      CHECK(order_basis IN ('checkin_time','version_label','blob_hash','user_set')),
  -- 范围指纹：V2 不证明范围不变（§3.3）。关联案件/专利/样品/证据/页范围的差异
  -- 必须由比较方展示，不能只看版本号。
  scope_hash        TEXT,
  -- 本版取代的版本。普通 check-in 指向前一版；回滚（source='revert'）时
  -- 指向被回滚到的版本。
  supersedes_id     TEXT REFERENCES dossier_revisions(id) ON DELETE SET NULL,
  -- 仅 source='revert' 有值：回滚前的那一版。缺了它，"从 v5 退到 v3" 中的 v5 无据可查。
  reverted_from_id  TEXT REFERENCES dossier_revisions(id) ON DELETE SET NULL,
  -- 作者与修改说明。定稿类操作强制填 change_note（Perforce 模式），
  -- 不允许默认占位文本提交——占位文本比没有说明更危险，因为它看起来像说明。
  author            TEXT,
  change_note       TEXT,
  -- 版本来源四值。
  source            TEXT NOT NULL DEFAULT 'manual'
                      CHECK(source IN ('manual','auto','export','revert')),
  -- 定稿三档。不可篡改与不可删除是**两个独立开关**（Worldox F-Lock 教训），
  -- 由 dossier/revisions.rs 的 is_immutable() / is_undeletable() 分别判定。
  protection        TEXT NOT NULL DEFAULT 'none'
                      CHECK(protection IN ('none','final','regulatory')),
  -- 元数据双计数器的元数据一侧：任何元数据变更递增，**不产生新 revision**。
  metadata_version  INTEGER NOT NULL DEFAULT 1 CHECK(metadata_version >= 1),
  metadata_status   TEXT NOT NULL DEFAULT 'unknown'
                      CHECK(metadata_status IN ('unknown','partial','complete','conflicted')),
  created_at        TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at        TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_revisions_document ON dossier_revisions(document_id, version_major DESC, version_minor DESC);
CREATE INDEX IF NOT EXISTS idx_dossier_revisions_file ON dossier_revisions(file_id);
CREATE INDEX IF NOT EXISTS idx_dossier_revisions_blob ON dossier_revisions(blob_sha256);
CREATE INDEX IF NOT EXISTS idx_dossier_revisions_source ON dossier_revisions(source, created_at);
CREATE INDEX IF NOT EXISTS idx_dossier_revisions_supersedes ON dossier_revisions(supersedes_id);

-- ── dossier_locks：文件级锁。
--    **expires_at NOT NULL**：无超时的锁是明确的反模式（Perforce 的教训）——
--    持有人离职/宕机/断网之后，那把锁会永久挡住所有人，而没有任何机制能救。
--    到期自动释放在 Rust 侧做（M2.4），这里只保证"想建一把不会过期的锁"不可能。
CREATE TABLE IF NOT EXISTS dossier_locks (
  id            TEXT PRIMARY KEY,
  file_id       TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
  holder        TEXT NOT NULL,
  acquired_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  expires_at    TEXT NOT NULL,
  released_at   TEXT,
  -- 强制解锁留痕。released_at 有值而 forced_by 为空 = 正常释放；
  -- 两者都有 = 被强制解开，且必须说得出是谁、为什么。
  forced_by     TEXT,
  forced_reason TEXT,
  lock_kind     TEXT NOT NULL DEFAULT 'exclusive'
                  CHECK(lock_kind IN ('exclusive','shared')),
  note          TEXT,
  created_at    TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_locks_file ON dossier_locks(file_id, acquired_at DESC);
CREATE INDEX IF NOT EXISTS idx_dossier_locks_holder ON dossier_locks(holder, acquired_at DESC);
-- 生效中的锁：到期自动释放与"谁在改什么"都只查这一部分。
CREATE INDEX IF NOT EXISTS idx_dossier_locks_active ON dossier_locks(file_id) WHERE released_at IS NULL;

-- 已释放的锁不许被改回"未释放"：释放是事实，不是可撤销的状态位。
CREATE TRIGGER IF NOT EXISTS trg_dossier_locks_release_is_final
BEFORE UPDATE OF released_at ON dossier_locks
WHEN OLD.released_at IS NOT NULL AND NEW.released_at IS NULL
BEGIN
  SELECT RAISE(ABORT, '锁一旦释放就不可复原：重开一把新锁，不要改这一行');
END;

-- ── dossier_retention_policies：分层衰减曲线。
--    event_field 记"保留期从哪个案卷元数据字段起算"（iManage Disposition Manager 模式：
--    保留期 = 事件 + 期间，不是绝对日期）。NULL = 还没定起点，此时策略不得执行。
CREATE TABLE IF NOT EXISTS dossier_retention_policies (
  id               TEXT PRIMARY KEY,
  name             TEXT NOT NULL,
  scope_query_json TEXT,
  curve_json       TEXT NOT NULL,
  action           TEXT NOT NULL DEFAULT 'archive'
                     CHECK(action IN ('archive','delete_candidate','purge','review_only')),
  event_field      TEXT,
  enabled          INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
  created_by       TEXT,
  created_at       TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at       TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_retention_policies_enabled ON dossier_retention_policies(enabled);

-- ── dossier_retention_pins：按对象 pin。**任何清理策略都不得触碰**（Nix GC root 范式）。
--    十个版本管理系统都没有这个机制，所以必须自建，且必须在 DB 层挡住——
--    靠每条清理路径记得查 pin，等于靠人记得。
CREATE TABLE IF NOT EXISTS dossier_retention_pins (
  id          TEXT PRIMARY KEY,
  target_type TEXT NOT NULL
                CHECK(target_type IN ('revision','blob','file','document','collection','export')),
  target_id   TEXT NOT NULL,
  reason      TEXT NOT NULL,
  pinned_by   TEXT,
  pinned_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  released_by TEXT,
  released_at TEXT
);
-- 同一对象同时只允许一个生效的 pin（部分唯一索引，已释放的不占位）。
CREATE UNIQUE INDEX IF NOT EXISTS idx_dossier_retention_pins_active
  ON dossier_retention_pins(target_type, target_id) WHERE released_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_dossier_retention_pins_target ON dossier_retention_pins(target_type, target_id);

-- ── dossier_retention_holds：覆盖层。到期也不销毁（iManage 模式）——
--    销毁任务照常生成、照常可审批，但 hold 生效期间不执行。
CREATE TABLE IF NOT EXISTS dossier_retention_holds (
  id               TEXT PRIMARY KEY,
  name             TEXT NOT NULL,
  scope_query_json TEXT,
  reason           TEXT NOT NULL,
  created_by       TEXT,
  created_at       TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  released_by      TEXT,
  released_at      TEXT
);
CREATE INDEX IF NOT EXISTS idx_dossier_retention_holds_active ON dossier_retention_holds(released_at);

-- 定稿档位的两个独立开关（M2.3 / 不变量 17）。
--
-- **不可删除**：final 与 regulatory 都不可删。这条触发器是第二道防线，
-- 第一道在 Rust 侧（给得出人话错误）；DB 层兜住将来的任何清理路径。
CREATE TRIGGER IF NOT EXISTS trg_dossier_revisions_final_kept
BEFORE DELETE ON dossier_revisions
WHEN OLD.protection IN ('final','regulatory')
BEGIN
  SELECT RAISE(ABORT, '定稿版本不可删除：final 与 regulatory 两档都保留该版本（不变量 17）');
END;

-- **不可篡改**：regulatory 连元数据都不能改。注意这道触发器只拦 UPDATE，
-- 不拦 INSERT——"内容可继续编辑"在 final 档是靠产生新 revision 实现的，
-- 在 regulatory 档则连新 revision 都不许指向旧内容之外的东西，那一条在 Rust 侧判。
CREATE TRIGGER IF NOT EXISTS trg_dossier_revisions_regulatory_immutable
BEFORE UPDATE ON dossier_revisions
WHEN OLD.protection = 'regulatory'
BEGIN
  SELECT RAISE(ABORT, 'regulatory 版本内容与元数据均不可改（不变量 17 的不可篡改开关）');
END;

"#;


/// v58：pin 的数据库层防线（M2.4 / M2.5）。
///
/// **为什么单独一次迁移**：v57 建了 `dossier_retention_pins` 表与"只有一个生效
/// pin"的部分唯一索引，但当时没有触发器。M2.5 要求 pin 是 Nix GC root 范式——
/// "任何清理策略都不得触碰"。只在 Rust 清理路径里 `WHERE` 排除 pin，等于靠每条
/// 路径都记得查；漏一条，被 pin 的版本就真的没了。
///
/// 所以这里是**两层里的 DB 那一层**：Rust 侧清理路径仍然显式排除（给人话错误、
/// 给人话理由），这两条触发器兜住直接 `DELETE` 与将来任何新写的清理路径。
/// 少任何一层都不够——只有 DB 层，报错是"constraint failed"；只有 Rust 层，
/// 绕过的路径静默删掉。
///
/// 两条而不是一条：pin 既能按 revision pin，也能按 blob pin。按 blob pin 的
/// 意义是"这一份内容不许物理消失"——将来 unlink 内容文件的路径要过
/// `dossier_blobs`，那条路与版本行是两回事。
// ============================================================
// v60：M3.4 结构快照与归档副本（两个能力，不混）。
//
// 这两个能力服务不同目的，所以**分成两组表，不合成一个「备份」功能**：
//
//   dossier_structure_snapshots / dossier_snapshot_entries —— git 式结构快照。
//     轻、频繁、可 diff、可回放。它回答「这次整理改了什么」。
//     它不存字节，只存每条路径的内容身份与相对上一版的变更。
//
//   dossier_archive_copies —— append-only 式归档副本。
//     重、按策略、防销毁。逻辑删除可以；物理回收必须走 M2.5 那条
//     更高权限的路（retention::purge_archived_blob 的四条边界）。
//
// 两者的纽带是 blob_set_fingerprint：同一个内容集合的两个快照，
// 指纹相同说明「内容没变，只有位置/元数据变了」——这个区分对判断
// 「要不要重新做一份归档副本」是决定性的。
// ============================================================
pub const MIGRATION_V60_SQL: &str = r#"

CREATE TABLE IF NOT EXISTS dossier_structure_snapshots (
  id          TEXT PRIMARY KEY,
  root_id     TEXT NOT NULL REFERENCES dossier_roots(id) ON DELETE CASCADE,
  kind        TEXT NOT NULL DEFAULT 'structure'
                CHECK(kind IN ('structure','archive')),
  -- 上一版快照。diff 是相对它算的；第一版的 parent 为 NULL，
  -- 那时所有条目都是 added——「从无到有」不是「改」。
  parent_id   TEXT REFERENCES dossier_structure_snapshots(id) ON DELETE SET NULL,
  actor       TEXT,
  note        TEXT,
  -- 这一版全部 blob 的集合指纹（排序后拼接再哈希）。
  -- 相同指纹 = 内容集合一致，差异只在路径或元数据。
  blob_set_fingerprint TEXT,
  entry_count INTEGER NOT NULL DEFAULT 0 CHECK(entry_count >= 0),
  total_size  INTEGER NOT NULL DEFAULT 0 CHECK(total_size >= 0),
  created_at  TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_structure_snapshots_root
  ON dossier_structure_snapshots(root_id, created_at DESC);

CREATE TABLE IF NOT EXISTS dossier_snapshot_entries (
  snapshot_id TEXT NOT NULL REFERENCES dossier_structure_snapshots(id) ON DELETE CASCADE,
  path        TEXT NOT NULL,
  -- 内容身份。NULL = 这次没算哈希（size+mtime 未变，沿用了上一版那份）。
  -- 有它才能判断「同内容不同路径」与「同路径不同内容」。
  blob_sha256 TEXT,
  size        INTEGER,
  mtime_ms    INTEGER,
  -- 相对 parent 的变更。unchanged 也记：回放时「没变」和「不在」是两回事，
  -- 少了 unchanged 就没法回答「这次整理到底动了多少」。
  change      TEXT NOT NULL DEFAULT 'unchanged'
                CHECK(change IN ('added','removed','modified','unchanged','moved')),
  -- change='moved' 时原来的路径。缺了它，「文件去哪了」答不上来。
  from_path   TEXT,
  PRIMARY KEY (snapshot_id, path)
);
CREATE INDEX IF NOT EXISTS idx_dossier_snapshot_entries_change
  ON dossier_snapshot_entries(snapshot_id, change);
-- 按内容反查「这个 blob 在哪几版快照里、哪几条路径上」。
CREATE INDEX IF NOT EXISTS idx_dossier_snapshot_entries_blob
  ON dossier_snapshot_entries(snapshot_id, blob_sha256);

-- 归档副本的物理位置。**append-only 式**：逻辑删除可以，物理回收
-- 必须走 M2.5 的更高权限路径。
CREATE TABLE IF NOT EXISTS dossier_archive_copies (
  blob_sha256  TEXT NOT NULL,
  root_id      TEXT NOT NULL REFERENCES dossier_roots(id) ON DELETE CASCADE,
  location     TEXT NOT NULL,
  transport    TEXT NOT NULL DEFAULT 'local_share'
                 CHECK(transport IN ('local_share','webdav')),
  size         INTEGER,
  copied_at    TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  copied_by    TEXT,
  -- 传完之后复核算出来的哈希。与 blob_sha256 不同即说明传坏了，
  -- 那份副本不许当成可用副本。
  verified_sha256 TEXT,
  state        TEXT NOT NULL DEFAULT 'present'
                 CHECK(state IN ('present','logically_deleted','reclaimed','damaged')),
  logically_deleted_at TEXT,
  reclaimed_at TEXT,
  PRIMARY KEY (blob_sha256, root_id, location)
);
CREATE INDEX IF NOT EXISTS idx_dossier_archive_copies_state
  ON dossier_archive_copies(root_id, state);

-- 归档副本的物理回收必须留痕：没有 reclaimed_at 就把 present 改成 reclaimed，
-- 说明有人绕过了那条更高权限的路。
CREATE TRIGGER IF NOT EXISTS trg_dossier_archive_copies_reclaim_is_explicit
BEFORE UPDATE OF state ON dossier_archive_copies
WHEN OLD.state <> 'reclaimed' AND NEW.state = 'reclaimed' AND NEW.reclaimed_at IS NULL
BEGIN
  SELECT RAISE(ABORT, '归档副本回收必须写 reclaimed_at：走 retention 的更高权限路径');
END;

"#;

// v61：标准案卷核心骨架的构建批次与逐项绑定（任务 09 阶段一）。
//
// 设计依据：追加需求《文件夹拖入预整理、压缩包透视、三级归属与标准案卷核心骨架》
// §5「两阶段组织」；双跑道分工定稿第 2 条。
//
// 为什么单独两张表而不复用 `dossier_exports`：
// 导出回答「这一次把哪些文件的哪些版本发给了谁」，骨架回答「拖入的一棵文件夹树
// 被组织成了什么样的标准案卷」。两者的执行协议都是 §11 状态机（`dossier_operations`），
// 但**产物形状完全不同**——导出的产物是一次性的、发出去就结束；骨架的产物是后续
// 一切派生（阶段二投影、命名、导出）的唯一数据源。混在一张表里，`manifest_json`
// 就得同时容纳两种语义，而那张表已经有一个 `blob_set_fingerprint` 语义绑死在导出上了。
//
// `dossier_skeleton_items` 一行对应**一个 blob**（不是一次出现）。追加规格 §5 硬约束：
// 物理字节只在 `02-案件相关实体卷宗/` 下存唯一一份，同一 blob 的其它出现位置只记
// `locations_json`。所以主键是 `(build_id, file_id)`，而 `file_id` 指向那份唯一的
// 物理副本；`locations_json` 记全部原始出现位置。
//
// `original_path` 是**证据**：拖入树永不修改，原结构本身就是证据，所以每条都要能
// 回溯到它拖进来时的位置。没有这一列，「原路径映射」（追加规格对
// `00-进程与时间进度总览.md` 的明确要求）就无从生成。
pub const MIGRATION_V62_SQL: &str = r#"

-- ── calendar_events.event_type / reminder_date：让前端本来就声明的两个字段真正落地。
--    `CalendarEventInput` 一直带着 eventType / reminderDate（src/types/ipc.ts），
--    案件详情页也有真实的表单控件在绑它们，但表里没有这两列：
--      · create_calendar_event 静默丢弃——界面弹"客观事件已记入本案时间轴与日历"，
--        用户选的事件类型和提醒日期凭空消失，且没有任何报错；
--      · update_calendar_event 的字段白名单直接拒绝——同一个键两种命运。
--    补列而不是删字段：这两个值是用户已经在填的真实意图。
--    reminder_date 只存日期（YYYY-MM-DD），与 case_deadlines.due_date 同构，
--    真正到点发提醒仍由提醒引擎按各自的 offset_snapshot 决定，这里不当第二套事实源。
--
--    两列的 ALTER 不写在这里：裸 ALTER 进 MIGRATIONS，迁移中途失败重试时
--    duplicate column 会永久卡死。列级变更一律走 apply_conditional_segments
--    的 v62 条件段（v11/v13/v15/v19/v20/v52 同例）。

"#;

pub const MIGRATION_V63_SQL: &str = r#"
-- ── tasks.blocked_reason：让 update_task 已经在写的这一列真正存在。
--
--    `UpdateTaskPatch` 从第一天起就声明了 `blocked_reason`
--    （src-tauri/src/commands/tasks.rs:882，apply_patch_text! 在 :1116 写它），
--    而 `bindings.ts:1180` 的 UpdateTaskPatch、`src/types/ipc.ts:238` 的
--    TaskMutationInput 也都对外承诺了这个字段——但 schema.rs 里从来没有
--    `ALTER TABLE tasks ADD COLUMN blocked_reason`。
--
--    后果：任何带上 `blockedReason` 的 update_task 载荷会让整条更新失败，
--    前端弹出原始的 `update_task 失败: no such column: blocked_reason`。
--    类型层承诺了一次数据库接不下的写入——这是"坏类型/坏查询"类缺陷的典型形态。
--    之所以是潜伏的：目前没有任何调用方发送这个键（tasks.rs 的 update 白名单
--    之外也无 UI 绑它），但 AI/MCP 提案随时可能带上它。
--
--    选择补列而不是删字段：`blocked`（:2168）已经是真实列，blocked_reason 是它
--    设计上的伴生说明；而且删字段要让 bindings.ts 这个 specta 生成物立即过期，
--    那比补一列更糟。
--
--    ALTER 不写在这里，走下面 apply_conditional_segments 的 v63 条件段：
--    裸 ALTER 进 MIGRATIONS，迁移中途失败重试会被 duplicate column 永久卡死
--    （v11/v13/v15/v19/v20/v52/v62 同例）。
--
-- ── v64：v_case_unified.next_deadline 改从 case_deadlines 取。
--
--    原定义用 `formula_petitioner_supp / formula_defense_deadline /
--    formula_estimated_trial_limit` 三列算 next_deadline。全仓库 grep 确认：
--    这三列**除了 crate::formula::recalculate_case_formulas 之外没有任何
--    SQL 写入方**——insert_case 不写、update_case 白名单不写、
--    import_excel / import_feishu / feishu_snapshot / inbox / sync 全都不写。
--    而 recalculate_case_formulas 只能经两个连 commandMap 都没有的孤儿命令触达
--    （commands/cases.rs:833 / :844），也没有任何内部调用方。
--
--    后果：所有经 create_case 建的案件 formula_* 恒为 NULL →
--    v_case_unified.next_deadline 恒为 NULL →
--    list_cases 的 deadlineFrom/deadlineTo 条件变成
--    `substr(NULL,1,10) >= ?`，恒不成立。
--    CaseFilterBar 的「已逾期 / 今天 / 3天 / 7天 / 30天」快捷筛选
--    **永远返回 0 条**；而同一批案件卡上的「期限已逾期 N 天」
--    （compute_deadline_hints 读的是真实表 case_deadlines）照常显示——
--    界面自相矛盾：卡片说着要到期，筛选说没有。
--
--    改成从 case_deadlines 取未完成期限的最小到期日，与卡片口径统一。
--    保留原 formula 表达式作为 COALESCE 兜底：万一将来 formula_* 真被写上了，
--    行为不会比现在更差。
--
--    next_hearing 的定义保持与 v37 完全一致（含 case_hearing_links 关联开庭），
--    只动 next_deadline，把这次迁移的影响面收到最小。

"#;

pub const MIGRATION_V64_SQL: &str = r#"
DROP VIEW IF EXISTS v_case_unified;
CREATE VIEW v_case_unified AS
SELECT c.id,c.case_name,c.case_no,c.client_name,c.cause_action,c.track,c.case_status AS status,c.court,c.case_level,c.attorneys AS operator,c.trial_date,c.filing_date,
COALESCE(
  (SELECT MIN(d.due_date) FROM case_deadlines d WHERE d.case_id = c.id AND d.completed = 0),
  CASE WHEN c.cause_action LIKE '%无效%' THEN c.formula_petitioner_supp END,
  CASE WHEN c.cause_action LIKE '%侵权%' OR c.cause_action LIKE '%侵害%' THEN c.formula_defense_deadline END,
  CASE WHEN c.cause_action LIKE '%行政%' THEN c.relief_deadline END,
  c.formula_estimated_trial_limit
) AS next_deadline,
CASE WHEN EXISTS(SELECT 1 FROM hearings h WHERE h.case_id=c.id OR EXISTS(SELECT 1 FROM case_hearing_links l WHERE l.hearing_id=h.id AND l.case_id=c.id)) THEN
      (SELECT MIN(h.hearing_date) FROM hearings h WHERE (h.case_id=c.id OR EXISTS(SELECT 1 FROM case_hearing_links l WHERE l.hearing_id=h.id AND l.case_id=c.id)) AND h.lifecycle_status='scheduled' AND COALESCE(h.actual_status,'未开')!='已开' AND substr(h.hearing_date,1,10)>=date('now','localtime'))
    ELSE c.trial_date END AS next_hearing,c.updated_at FROM cases c;
"#;

/// v65：统一捕获资产与可恢复写入协议（V2 规格 §4 / §4.1 / §5）。
///
/// 背景：`inbox.add_inbox_item` 的文件分支自己搞了一套
/// `documents_root()/inbox/capture-*` 临时目录 + `keep()`：DB INSERT 成功后才
/// `keep()`，进程在 insert 与 keep 之间死掉就留下一条指向已删路径的收件项；
/// SHA-256 算了两边却从不落库；没有 operation ID，重试就多一条。
///
/// 这里把"落盘"和"写库"之间那段无法单事务提交的间隙变成可恢复状态机：
///
/// - `capture_operations`：客户端 operation ID 唯一键 + 状态 + 参数指纹。
///   重复同一 operation ID 返回同一结果（幂等重试），参数不同返回明确冲突错误。
/// - `capture_assets`：内容寻址资产。`relative_path` 相对 documents_root，
///   因此完整备份恢复到别的根目录时它天然仍然成立，不需要 `relocate_database`
///   去改写它（相对路径不是绝对路径，`relocate_string` 不会碰）。
/// - `inbox_capture_meta`：收件项与资产/捕获种类的桥。`inbox_items` 本身不动：
///   规格 §2.2 要求截图继续用 `source_type='file'`，另存 `capture_kind='screenshot'`，
///   不新增未贯通的枚举。
///
/// 全部是新建表 + 索引，没有任何 ALTER，所以可以直接进 MIGRATIONS
/// （不会踩 duplicate column 那条雷）；`CREATE TABLE IF NOT EXISTS` 让
/// user_version 被回归测试回退后重放也安全。
///
/// `capture_assets.missing_since`：已提交但文件不见了要能说"文件缺失，可重试"，
/// 不能反过来返回成功、也不能顺手删掉别的引用。
///
/// 注意：这段注释**不能有 4 空格缩进的正文行**。rustdoc 会把缩进块当成
/// Markdown 代码块，于是 `cargo test` 的 doctest 阶段拿这段中文散文当 Rust
/// 代码编译，报 37 个 "unknown start of token" 然后让整个 `cargo test` 退出 101
/// ——而所有单测/集成测试其实都是过的。改这段时保持顶格。
pub const MIGRATION_V65_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS capture_assets (
  id                TEXT PRIMARY KEY,
  relative_path     TEXT NOT NULL UNIQUE,
  media_type        TEXT NOT NULL,
  original_name     TEXT NOT NULL,
  sha256            TEXT NOT NULL,
  byte_size         INTEGER NOT NULL CHECK(byte_size >= 0),
  width             INTEGER,
  height            INTEGER,
  -- captured / clipboard_image / imported_file / sticky_image / annotation
  origin            TEXT NOT NULL DEFAULT 'captured',
  -- 标注派生项指向被标注的原始资产；原始字节永不被覆盖。
  original_asset_id TEXT,
  missing_since     TEXT,
  created_at        TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_capture_assets_origin ON capture_assets(origin, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_capture_assets_sha256 ON capture_assets(sha256);

CREATE TABLE IF NOT EXISTS capture_operations (
  operation_id   TEXT PRIMARY KEY,
  kind           TEXT NOT NULL,
  state          TEXT NOT NULL DEFAULT 'preparing'
                 CHECK(state IN ('preparing','staged','committed','failed')),
  asset_id       TEXT,
  inbox_item_id  TEXT,
  params_json    TEXT NOT NULL DEFAULT '{}',
  error          TEXT,
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_capture_operations_state ON capture_operations(state, created_at);

CREATE TABLE IF NOT EXISTS inbox_capture_meta (
  inbox_item_id     TEXT PRIMARY KEY REFERENCES inbox_items(id) ON DELETE CASCADE,
  asset_id          TEXT REFERENCES capture_assets(id) ON DELETE SET NULL,
  capture_kind      TEXT NOT NULL,
  captured_at       TEXT NOT NULL,
  origin_label      TEXT,
  original_asset_id TEXT REFERENCES capture_assets(id) ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS idx_inbox_capture_meta_asset ON inbox_capture_meta(asset_id);
CREATE INDEX IF NOT EXISTS idx_inbox_capture_meta_kind ON inbox_capture_meta(capture_kind, captured_at DESC);

-- 列表的默认次序就是 (created_at DESC, id DESC)，状态筛选几乎总是同时出现。
-- 没有这个索引时，`WHERE status=? ORDER BY created_at DESC, id DESC` 在万级收件箱上
-- 会走全表扫 + 临时排序；分页每翻一页就重付一次这个代价。
-- 既有 idx_inbox_status 只覆盖 status 单列，排序列拿不到有序性。
CREATE INDEX IF NOT EXISTS idx_inbox_status_created_id ON inbox_items(status, created_at DESC, id DESC);

"#;

/// v66：多目标非终结「另存」回执 + 通用资产关联（V2 规格 §5.3）。
///
///    背景：`inbox_action_results` 的主键是 `inbox_item_id`，一条收件项只能有
///    一张收据，第一次终结（`confirm_inbox_action` / `file_inbox_item`）之后
///    另一个动作就被拒。可"另存"的本质是**同一条收件项可以产出多个目标**：
///    一张截图既要进案件卷宗、又要进知识库、还要挂到一个任务上。把这些塞进
///    旧收据表只有两条路——改主键（破坏既有命令与重试语义，规格明令禁止），
///    或者悄悄覆盖旧收据（用户看不到之前那个目标了）。所以另建一张表。
///
///    与 `inbox_action_results` 的分工，写清楚免得后来人混：
///      · `inbox_action_results` = 「整理完成」，终态，一条一项，写它就会把
///        收件项标成 filed。用户明确点「完成整理」才走这条。
///      · `inbox_exports`       = 「另存到…」，非终态，一条项可以有很多张，
///        写它**不动** inbox_items.status。已处理项也能再另存。
///
///    幂等键是 `operation_id`（客户端生成），参数指纹在 `params_json`：
///    同一 ID + 同一参数 → 返回原回执；同一 ID + 不同参数 → 明确冲突错误；
///    用户要再创建一个目标就换新 ID。与 v65 的 capture_operations 同一套规矩。
pub const MIGRATION_V66_SQL: &str = r#"
-- ── v66：多目标非终结「另存」回执 + 通用资产关联（V2 规格 §5.3）。
--
--    背景：`inbox_action_results` 的主键是 `inbox_item_id`，一条收件项只能有
--    一张收据，第一次终结（`confirm_inbox_action` / `file_inbox_item`）之后
--    另一个动作就被拒。可"另存"的本质是**同一条收件项可以产出多个目标**：
--    一张截图既要进案件卷宗、又要进知识库、还要挂到一个任务上。把这些塞进
--    旧收据表只有两条路——改主键（破坏既有命令与重试语义，规格明令禁止），
--    或者悄悄覆盖旧收据（用户看不到之前那个目标了）。所以另建一张表。
--
--    与 `inbox_action_results` 的分工，写清楚免得后来人混：
--      · `inbox_action_results` = 「整理完成」，终态，一条一项，写它就会把
--        收件项标成 filed。用户明确点「完成整理」才走这条。
--      · `inbox_exports`       = 「另存到…」，非终态，一条项可以有很多张，
--        写它**不动** inbox_items.status。已处理项也能再另存。
--
--    幂等键是 `operation_id`（客户端生成），参数指纹在 `params_json`：
--    同一 ID + 同一参数 → 返回原回执；同一 ID + 不同参数 → 明确冲突错误；
--    用户要再创建一个目标就换新 ID。与 v65 的 capture_operations 同一套规矩。
CREATE TABLE IF NOT EXISTS inbox_exports (
  operation_id    TEXT PRIMARY KEY,
  inbox_item_id   TEXT NOT NULL REFERENCES inbox_items(id) ON DELETE CASCADE,
  target_kind     TEXT NOT NULL
                  CHECK(target_kind IN ('knowledge','case','task','event')),
  target_id       TEXT,
  target_asset_id TEXT,
  state           TEXT NOT NULL DEFAULT 'preparing'
                  CHECK(state IN ('preparing','committed','failed')),
  params_json     TEXT NOT NULL DEFAULT '{}',
  error           TEXT,
  created_at      TEXT NOT NULL,
  updated_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_inbox_exports_item ON inbox_exports(inbox_item_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_inbox_exports_target ON inbox_exports(target_kind, target_id);
CREATE INDEX IF NOT EXISTS idx_inbox_exports_state ON inbox_exports(state, created_at);

-- 通用「某个实体挂着哪个资产」关联。任务和日程此前没有任何附件机制，
-- 「只保存 inboxSourceId 或文字不算完成」（规格 §5.3）——用户要能在任务详情
-- 里点开那张图。
--
-- `entity_id` 故意**不加外键**：它同时指向 tasks / calendar_events /
-- case_files / knowledge_items，SQLite 没有多态外键。代价是删实体时不会级联
-- 清理链接，所以各删除路径要显式删自己的链接（见 commands/tasks.rs 与
-- calendar_events.rs 的 delete）。反过来 `asset_id` 有 CASCADE：删资产就该删
-- 链接；而删链接绝不删资产——同一个资产可能被多个目标共用，删一个任务
-- 不能把别的目标手里的图一起弄没（规格 §5.3 明确要求）。
CREATE TABLE IF NOT EXISTS entity_asset_links (
  id          TEXT PRIMARY KEY,
  entity_type TEXT NOT NULL
              CHECK(entity_type IN ('task','event','case_file','knowledge_item','sticky_note')),
  entity_id   TEXT NOT NULL,
  asset_id    TEXT NOT NULL REFERENCES capture_assets(id) ON DELETE CASCADE,
  role        TEXT NOT NULL DEFAULT 'attachment',
  ordinal     INTEGER NOT NULL DEFAULT 0,
  created_at  TEXT NOT NULL
);
-- 同一实体同一资产同一角色只存一条：重复另存不该堆出一串一模一样的附件。
CREATE UNIQUE INDEX IF NOT EXISTS idx_entity_asset_links_unique
  ON entity_asset_links(entity_type, entity_id, asset_id, role);
CREATE INDEX IF NOT EXISTS idx_entity_asset_links_entity
  ON entity_asset_links(entity_type, entity_id, ordinal);
-- 反查「这个资产还被谁引用」：垃圾回收与删除前检查都要用它。
CREATE INDEX IF NOT EXISTS idx_entity_asset_links_asset ON entity_asset_links(asset_id);

"#;

/// ── v67：桌面便签（V2 规格 §6）。
///
/// `sticky_notes` 带 `revision`：便签可以在主窗口和 N 个 `sticky-<id>` 小窗里
/// 同时打开，CAS（`UPDATE ... WHERE id=? AND revision=?`）是唯一能让"两处
/// 同时改"不互相静默覆盖的办法。0 行更新 = 不存在 / 已删除 / 版本冲突，
/// 后端再查一次把三种情况分开报。
///
/// `sticky_windows` 的主键是 `(note_id, device_id)` 而不是规格示例里的
/// `note_id`：这个库会经 WebDAV/飞书同步，单列主键会让另一台电脑的窗口坐标
/// 覆盖本机（规格 §4 明确点出这个坑）。窗口几何单独一张表，所以拖动改位置
/// 只动这张表，`sticky_notes.revision` 不会因为挪了个窗口就被顶上去。
///
/// 便签图片不新建表，复用 v66 的 `entity_asset_links(entity_type='sticky_note')`
/// ——它的 CHECK 里早就给便签留了位。正文里写稳定 asset ID，编辑/保存/打开
/// 统一解析（规格 §4「能复用就复用」）。
///
/// `sticky_deliveries` 是 §6.4 的"送入 Inbox/知识/任务/日程"：便签改动
/// **不能**静默改写已经处理过的收件项，所以快照+关系单独记账，幂等键仍是
/// 客户端 operation ID（同 ID 同参数 → 原回执，不同参数 → 明确冲突）。
pub const MIGRATION_V67_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS sticky_notes (
  id            TEXT PRIMARY KEY,
  title         TEXT NOT NULL DEFAULT '',
  body_markdown TEXT NOT NULL DEFAULT '',
  revision      INTEGER NOT NULL DEFAULT 1,
  color         TEXT NOT NULL DEFAULT 'amber',
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL,
  deleted_at    TEXT
);
-- 列表只翻未删除的；部分索引让"便签很多、归档的也很多"时这个查询不扫全表。
CREATE INDEX IF NOT EXISTS idx_sticky_notes_live
  ON sticky_notes(updated_at DESC, id) WHERE deleted_at IS NULL;

CREATE TABLE IF NOT EXISTS sticky_windows (
  note_id       TEXT NOT NULL REFERENCES sticky_notes(id) ON DELETE CASCADE,
  device_id     TEXT NOT NULL,
  x             REAL,
  y             REAL,
  width         REAL,
  height        REAL,
  display_id    TEXT,
  is_open       INTEGER NOT NULL DEFAULT 0,
  always_on_top INTEGER NOT NULL DEFAULT 0,
  updated_at    TEXT NOT NULL,
  PRIMARY KEY (note_id, device_id)
);
CREATE INDEX IF NOT EXISTS idx_sticky_windows_open ON sticky_windows(is_open) WHERE is_open = 1;

CREATE TABLE IF NOT EXISTS sticky_deliveries (
  operation_id TEXT PRIMARY KEY,
  note_id      TEXT NOT NULL REFERENCES sticky_notes(id) ON DELETE CASCADE,
  target_kind  TEXT NOT NULL
               CHECK(target_kind IN ('inbox','knowledge','task','event')),
  target_id    TEXT,
  state        TEXT NOT NULL DEFAULT 'preparing'
               CHECK(state IN ('preparing','committed','failed')),
  params_json  TEXT NOT NULL DEFAULT '{}',
  error        TEXT,
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sticky_deliveries_note
  ON sticky_deliveries(note_id, created_at DESC);

-- 便签"新建"的幂等账本。没有它，用户连点两下"新建便签"（或者网卡住重试）
-- 就会得到两张一模一样的空便签，而用户看到的却是"我明明只点了一次"。
CREATE TABLE IF NOT EXISTS sticky_operations (
  operation_id TEXT PRIMARY KEY,
  kind         TEXT NOT NULL,
  note_id      TEXT NOT NULL REFERENCES sticky_notes(id) ON DELETE CASCADE,
  state        TEXT NOT NULL DEFAULT 'committed'
               CHECK(state IN ('preparing','committed','failed')),
  params_json  TEXT NOT NULL DEFAULT '{}',
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL
);

"#;

/// ── v68：截图暂存架（V2 规格 §7 的角落堆栈）。
///
/// **为什么不把 `capture_shelf` 加进 v66 的 `entity_asset_links`。**
/// 那张表的 `entity_type` 有 CHECK 白名单，而 SQLite 改不了已建表的 CHECK——
/// 只能"建新表 → 拷数据 → 删旧表 → 改名"。而 `schema_equivalence_test` 会
/// **重放**迁移，那个四步在第二次跑时会把表搬空（拷数据的条件判的是"旧表
/// 还没有 capture_shelf"，重放时它已经有了 → 不拷 → 然后 DROP → 全丢）。
/// 为一条待处理队列冒这个险不值得，所以暂存架单独一张表。
///
/// 代价是 `entity_asset_links` 上那个"这个资产还被谁引用"的反查覆盖不到暂存架。
/// 可接受：暂存架的每一项都由用户显式取出或显式处理，不参与"删了实体顺手
/// 清理附件"的级联语义；真正需要反查的是任务/日程/知识/案件那些长期归属。
pub const MIGRATION_V68_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS capture_shelf_items (
  asset_id  TEXT PRIMARY KEY REFERENCES capture_assets(id) ON DELETE CASCADE,
  ordinal   INTEGER NOT NULL DEFAULT 0,
  added_at  TEXT NOT NULL
);
-- 暂存架的读取顺序就是 ordinal DESC（后放的最先处理）。
CREATE INDEX IF NOT EXISTS idx_capture_shelf_ordinal
  ON capture_shelf_items(ordinal DESC, added_at DESC);

"#;

pub const MIGRATION_V61_SQL: &str = r#"

-- ── dossier_skeleton_builds：一次「拖入树 → 标准案卷核心骨架」的实体组织批次。
--    state 复用 §11 状态机，与 dossier_operations.state 一一对应。
CREATE TABLE IF NOT EXISTS dossier_skeleton_builds (
  id               TEXT PRIMARY KEY,
  operation_id     TEXT NOT NULL REFERENCES dossier_operations(id) ON DELETE CASCADE,
  root_id          TEXT REFERENCES dossier_roots(id) ON DELETE SET NULL,
  skeleton_root    TEXT NOT NULL,
  source_root      TEXT NOT NULL,
  skeleton_version INTEGER NOT NULL DEFAULT 1,
  state            TEXT NOT NULL DEFAULT 'planned'
                    CHECK(state IN ('draft','planned','validating','fs_prepared','fs_moved',
                                    'db_committed','verified','completed','needs_recovery','failed')),
  actor            TEXT,
  manifest_json    TEXT NOT NULL,
  source_file_count INTEGER NOT NULL DEFAULT 0,
  item_count        INTEGER NOT NULL DEFAULT 0,
  blob_count        INTEGER NOT NULL DEFAULT 0,
  total_bytes       INTEGER NOT NULL DEFAULT 0,
  error            TEXT,
  created_at       TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  updated_at       TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
CREATE INDEX IF NOT EXISTS idx_dossier_skeleton_builds_root
  ON dossier_skeleton_builds(root_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_dossier_skeleton_builds_state
  ON dossier_skeleton_builds(state, created_at DESC);

-- ── dossier_skeleton_items：骨架里的每一条绑定。
--    phase 与 dossier_operation_items.phase 同一套取值，恢复协议直接照搬。
CREATE TABLE IF NOT EXISTS dossier_skeleton_items (
  build_id        TEXT NOT NULL REFERENCES dossier_skeleton_builds(id) ON DELETE CASCADE,
  file_id         TEXT NOT NULL REFERENCES case_files(id) ON DELETE CASCADE,
  blob_sha256     TEXT,
  original_name   TEXT NOT NULL,
  original_path   TEXT NOT NULL,
  -- 案件分类：CASE_CATEGORIES 六个子类之一（含 99-存疑待核查）。
  category        TEXT NOT NULL,
  -- 时间类型：drafted / received / submitted / unknown。**未知就是 unknown**，
  -- 不用 mtime、不用当前位置猜一个日期出来。
  time_type       TEXT NOT NULL DEFAULT 'unknown'
                  CHECK(time_type IN ('drafted','received','submitted','unknown')),
  -- 年月。有文件名证据才填，没有就留空——空是合法状态。
  time_period     TEXT,
  process_stage   TEXT,
  -- 三级归属：confirmed / inferred_likely / doubtful。
  attribution_level TEXT NOT NULL DEFAULT 'doubtful'
                     CHECK(attribution_level IN ('confirmed','inferred_likely','doubtful')),
  -- 映射到 dossier_intake.confidence：certain / likely / no_evidence。
  attribution_confidence TEXT NOT NULL DEFAULT 'no_evidence'
                     CHECK(attribution_confidence IN ('certain','likely','multiple_candidates','no_evidence')),
  evidence_json   TEXT,
  -- 相对骨架根的落点（02-案件相关实体卷宗/ 之下的路径）。
  destination     TEXT NOT NULL,
  -- 同一 blob 的全部原始出现位置。第一条是物理副本那一份，其余只记位置不记字节。
  locations_json  TEXT NOT NULL DEFAULT '[]',
  container_path  TEXT,
  inner_path      TEXT,
  name_encoding   TEXT NOT NULL DEFAULT 'unknown',
  phase           TEXT NOT NULL DEFAULT 'planned'
                  CHECK(phase IN ('planned','prepared','moved','committed','verified','failed','skipped')),
  error           TEXT,
  created_at      TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY (build_id, file_id)
);
CREATE INDEX IF NOT EXISTS idx_dossier_skeleton_items_blob
  ON dossier_skeleton_items(build_id, blob_sha256);
CREATE INDEX IF NOT EXISTS idx_dossier_skeleton_items_category
  ON dossier_skeleton_items(build_id, category, time_type);

-- 骨架条目必须挂在已存在的批次上。这条触发器看着像废话（外键已经在做），
-- 但它拦的是另一件事：外键约束可以被 `PRAGMA foreign_keys=OFF` 绕开，
-- 而迁移脚本自己就会关外键。少一条记录不可怕，多一条指向不存在批次的记录才可怕——
-- 它会让人以为 `02-案件相关实体卷宗/` 下还有东西。
CREATE TRIGGER IF NOT EXISTS trg_dossier_skeleton_items_build_must_exist
BEFORE INSERT ON dossier_skeleton_items
BEGIN
  SELECT RAISE(ABORT, '骨架条目必须挂在已存在的构建批次上')
    WHERE NOT EXISTS (SELECT 1 FROM dossier_skeleton_builds WHERE id = NEW.build_id);
END;

"#;

pub const MIGRATION_V59_SQL: &str = r#"

-- ── dossier_remote_state：远程侧的 blob 集合 + 路径映射（M3.1）。
--    PK(root_id, path)：某条路径在某个根下只有一个当前观测。
--    这张表是**缓存**，不是事实源：远程根才是事实源，这里只记"上次看到什么"。
--    所以缺一次观测绝不等于删除——见 miss_count / missing_since / state。
CREATE TABLE IF NOT EXISTS dossier_remote_state (
  root_id      TEXT NOT NULL REFERENCES dossier_roots(id) ON DELETE CASCADE,
  path         TEXT NOT NULL,
  -- 远程内容的哈希。NULL = 这次只 stat 没算哈希（size/mtime 未变，不重读字节）。
  blob_sha256  TEXT,
  size         INTEGER,
  observed_at  TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  -- present：这次观测还在。
  -- missing：这次没看到。可能只是根离线、SMB 瞬断、或文件正在被写——
  --         不变量 9：离线不是删除，所以这一档什么都不做，只计数。
  -- quarantined：连续 REMOTE_MISS_CONFIRMATIONS 次观测都缺，才判定远程删除，
  --         进隔离区（保留原路径与 blob 映射，可恢复）。
  state        TEXT NOT NULL DEFAULT 'present'
                CHECK(state IN ('present','missing','quarantined')),
  -- 第一次没看到的时间与连续次数。两个都要：前者回答"从什么时候开始缺的"，
  -- 后者是判定门槛，缺了它就得靠时间猜，而时间猜不出"是不是瞬断"。
  missing_since TEXT,
  miss_count    INTEGER NOT NULL DEFAULT 0 CHECK(miss_count >= 0),
  -- 远程侧的可观测证据。远程不是 casy 写的，这些只是"看到的事实"，
  -- 不许从它们推出修改者（不变量 19：绝不虚构修改者）。
  remote_mtime_ms INTEGER,
  remote_owner    TEXT,
  quarantined_at  TEXT,
  quarantine_reason TEXT,
  restored_at     TEXT,
  PRIMARY KEY (root_id, path)
);
CREATE INDEX IF NOT EXISTS idx_dossier_remote_state_state ON dossier_remote_state(root_id, state);
-- 差分要按 blob 反查"这个内容在远程的哪条路径上"，没有这个索引就是全表扫。
CREATE INDEX IF NOT EXISTS idx_dossier_remote_state_blob ON dossier_remote_state(root_id, blob_sha256);

-- ── dossier_sync_jobs：一次同步运行。
--    **状态机不在这里**：§11 的 dossier_operations 才是权威，这里只挂一个
--    operation_id。再造一套状态机就会出现两处可以互相矛盾的"现在到哪一步"。
CREATE TABLE IF NOT EXISTS dossier_sync_jobs (
  id           TEXT PRIMARY KEY,
  root_id      TEXT NOT NULL REFERENCES dossier_roots(id) ON DELETE CASCADE,
  operation_id TEXT NOT NULL REFERENCES dossier_operations(id) ON DELETE CASCADE,
  -- push：本地 → 远程。pull：显式拉取（远程 → 本地）。both：差分后按四类处理。
  direction    TEXT NOT NULL DEFAULT 'both' CHECK(direction IN ('push','pull','both')),
  actor        TEXT,
  reason       TEXT,
  created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  -- 有值 = 这次运行结束了（不管成功还是失败）。NULL + operation 未终态 =
  -- 被 kill -9 打断，恢复流程认这个（M3.2 逐项可恢复）。
  finished_at  TEXT
);
CREATE INDEX IF NOT EXISTS idx_dossier_sync_jobs_root ON dossier_sync_jobs(root_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_dossier_sync_jobs_unfinished ON dossier_sync_jobs(root_id) WHERE finished_at IS NULL;

-- ── dossier_sync_items：逐项差分结果与恢复依据。
--    每个 item 是"某一侧的一条路径的一次观测"，所以 same_path_two_blobs
--    会产出两个 item（local 一个、remote 一个），各自记归属。
CREATE TABLE IF NOT EXISTS dossier_sync_items (
  job_id       TEXT NOT NULL REFERENCES dossier_sync_jobs(id) ON DELETE CASCADE,
  seq          INTEGER NOT NULL,
  kind         TEXT NOT NULL
                CHECK(kind IN ('push_only_local','pull_candidate','same_blob_two_paths','same_path_two_blobs')),
  side         TEXT NOT NULL CHECK(side IN ('local','remote')),
  path         TEXT NOT NULL,
  blob_sha256  TEXT,
  size         INTEGER,
  local_file_id TEXT REFERENCES case_files(id) ON DELETE SET NULL,
  -- 另一侧的路径与内容。同哈希不同路径、同路径不同哈希都要能说清"对面是什么"。
  other_path         TEXT,
  other_blob_sha256  TEXT,
  -- 归属。casy = 这次变更是 casy 介入的，actor 有值；
  -- remote_unknown = 远程手改，actor 一律 NULL，证据进 evidence_json
  --                 （不变量 19：绝不虚构修改者）。
  attribution  TEXT NOT NULL DEFAULT 'casy'
                CHECK(attribution IN ('casy','remote_unknown','none')),
  actor        TEXT,
  phase        TEXT NOT NULL DEFAULT 'planned'
                CHECK(phase IN ('planned','validated','prepared','moved','committed','verified','failed','skipped')),
  error        TEXT,
  evidence_json TEXT,
  PRIMARY KEY (job_id, seq)
);
CREATE INDEX IF NOT EXISTS idx_dossier_sync_items_kind ON dossier_sync_items(job_id, kind);

-- 隔离区记录不许被悄悄改回"还在"：恢复必须走 restore_from_quarantine，
-- 它要记 restored_at 与操作者，否则"这个文件回来了"没有任何痕迹。
CREATE TRIGGER IF NOT EXISTS trg_dossier_remote_state_quarantine_is_explicit
BEFORE UPDATE OF state ON dossier_remote_state
WHEN OLD.state = 'quarantined' AND NEW.state = 'present' AND NEW.restored_at IS NULL
BEGIN
  SELECT RAISE(ABORT, '隔离区记录恢复必须写 restored_at：走 restore_from_quarantine，不要直接改状态');
END;

-- casy 介入的项必须带 actor；远程手改的项不许带 actor。
-- 少了后半条，"不虚构修改者"就只剩一句口号——数据库这一层直接不允许。
CREATE TRIGGER IF NOT EXISTS trg_dossier_sync_items_attribution_matches_actor
BEFORE INSERT ON dossier_sync_items
BEGIN
  SELECT CASE
    WHEN NEW.attribution = 'casy' AND (NEW.actor IS NULL OR TRIM(NEW.actor) = '')
      THEN RAISE(ABORT, 'casy 介入的项必须记 actor')
    WHEN NEW.attribution = 'remote_unknown' AND NEW.actor IS NOT NULL
      THEN RAISE(ABORT, '远程手改的项不许记 actor：那不成了虚构修改者')
  END;
END;

"#;

pub const MIGRATION_V58_SQL: &str = r#"
-- 被 pin 的版本不可删。子查询每次现算，所以"先 pin 再删"与"先删再 pin"
-- 都会被正确拦住——顺序不该决定结果。
CREATE TRIGGER IF NOT EXISTS trg_dossier_revisions_pinned_kept
BEFORE DELETE ON dossier_revisions
WHEN EXISTS (
  SELECT 1 FROM dossier_retention_pins p
  WHERE p.target_type = 'revision' AND p.target_id = OLD.id AND p.released_at IS NULL
)
BEGIN
  SELECT RAISE(ABORT, '该版本被 pin：任何清理策略都不得触碰（Nix GC root 范式）');
END;

-- 被 pin 的内容不可物理删除。
CREATE TRIGGER IF NOT EXISTS trg_dossier_blobs_pinned_kept
BEFORE DELETE ON dossier_blobs
WHEN EXISTS (
  SELECT 1 FROM dossier_retention_pins p
  WHERE p.target_type = 'blob' AND p.target_id = OLD.sha256 AND p.released_at IS NULL
)
BEGIN
  SELECT RAISE(ABORT, '该内容被 pin：物理回收一律拒绝（Nix GC root 范式）');
END;

"#;


/// 同步推送重试计数：失败记录按 attempts 指数退避，达上限才写 push_failed。
/// 幂等补列在 apply_conditional_segments 中完成（ALTER TABLE 无 IF NOT EXISTS，
/// 且版本化迁移可能被降级 user_version 的回归测试重放）。
pub const MIGRATION_V44_SQL: &str = r#"
-- sync_map.attempts / last_attempt_at 由 apply_conditional_segments 幂等补列
SELECT 1;
"#;
