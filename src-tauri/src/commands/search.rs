use super::run_blocking;
use crate::db;
use serde::Serialize;

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSearchResult {
    pub item_type: String, // "knowledge" | "file"
    pub id: String,
    pub title: String,
    pub category: String,
    pub snippet: Option<String>,
    pub case_id: Option<String>,
}

pub fn global_search_inner(
    conn: &rusqlite::Connection,
    query: &str,
) -> anyhow::Result<Vec<GlobalSearchResult>> {
    let fts_query = to_safe_fts_phrase(query);
    // S1：开庭、期限、案件（含富字段）此前完全搜不到——cases_fts 建了却没进 global_search
    //
    // 两条取数纪律（都是实测结论，别当猜测删掉）：
    //
    // 1. `cases_fts` / `knowledge_fts` / `files_fts` 用的是默认 unicode61 分词器，
    //    它把**一整段连续 CJK 当成一个 token**。所以 `MATCH '"侵权"'` 匹配不到
    //    token "侵权案件"——中文查询下这三个 FTS 分支基本是死的，结果全靠后面的
    //    `instr` 兜底分支。knowledge 和 file 都有兜底，唯独 cases 原来没有：
    //    搜中文案件名 / 委托人 / 相对方 / 专利名一条都返回不了（实测：案件叫
    //    "侵权案件"、案号 "A-1"，搜"侵权"只返回得到 file，case 整个消失）。
    //    knowledge_trigram / document_pages_fts 是 trigram 分词器，那段才真的能匹配 CJK。
    //
    // 2. 去重必须发生在 `LIMIT` 之前。原来 `ORDER BY rank LIMIT 50` 收口、
    //    `(item_type,id)` 去重在 Rust 里逐行做，占额度的是重复行——同一条知识会同时被
    //    `knowledge_fts MATCH` 和 `instr` 兜底命中（ASCII 查询下必然如此），
    //    30 条命中吃掉 60 个额度，用户在毫不知情的情况下少看一半结果。
    let sql = r#"
        WITH all_hits AS (
        SELECT 'case' as item_type, c.id, COALESCE(NULLIF(c.display_name,''), c.case_name) as title,
               COALESCE(c.case_no,'') as category, substr(COALESCE(c.notes,''), max(1, instr(lower(COALESCE(c.notes,'')), lower(?2))-30), 180) as snippet,
               90 as rank, c.id as case_id
        FROM cases c
        WHERE c.case_no IS NOT NULL AND instr(lower(COALESCE(c.case_no,'')), lower(?2))>0
        UNION ALL
        SELECT 'case', c.id, COALESCE(NULLIF(c.display_name,''), c.case_name), COALESCE(c.case_no,''), '', 90, c.id
        FROM cases_fts f JOIN cases c ON c.rowid = f.rowid
        WHERE cases_fts MATCH ?1
        UNION ALL
        -- 中文案件富字段的兜底分支（见上面第 1 条）
        SELECT 'case', c.id, COALESCE(NULLIF(c.display_name,''), c.case_name), COALESCE(c.case_no,''),
               substr(COALESCE(c.notes,''), max(1, instr(lower(COALESCE(c.notes,'')), lower(?2))-30), 180), 100, c.id
        FROM cases c
        WHERE instr(lower(COALESCE(c.case_name,'') || ' ' || COALESCE(c.display_name,'') || ' '
                   || COALESCE(c.client_name,'') || ' ' || COALESCE(c.opponent_name,'') || ' '
                   || COALESCE(c.patent_name,'') || ' ' || COALESCE(c.notes,'')), lower(?2))>0
        UNION ALL
        SELECT 'hearing' as item_type, h.id,
               COALESCE(NULLIF(h.hearing_name,''), h.hearing_record) as title,
               substr(h.hearing_date,1,10) as category,
               substr(COALESCE(h.venue,'') || ' ' || COALESCE(h.judges,''), 1, 180) as snippet,
               80 as rank, h.case_id
        FROM hearings h
        WHERE instr(lower(COALESCE(h.hearing_name,'') || ' ' || COALESCE(h.hearing_record,'') || ' ' || COALESCE(h.venue,'') || ' ' || COALESCE(h.judges,'') || ' ' || COALESCE(h.change_reason,'')), lower(?2))>0
        UNION ALL
        SELECT 'deadline' as item_type, d.id, d.deadline_name as title,
               substr(d.due_date,1,10) as category,
               substr(COALESCE(d.legal_basis,''), 1, 180) as snippet,
               80 as rank, d.case_id
        FROM case_deadlines d
        WHERE d.completed = 0 AND instr(lower(COALESCE(d.deadline_name,'') || ' ' || COALESCE(d.legal_basis,'')), lower(?2))>0

        UNION ALL

        SELECT 'knowledge' as item_type, ki.id, ki.title, ki.category, snippet(knowledge_fts, -1, '<b>', '</b>', '...', 64) as snippet, f.rank, NULL as case_id
        FROM knowledge_fts f
        JOIN knowledge_items ki ON ki.rowid = f.rowid
        WHERE knowledge_fts MATCH ?1 AND COALESCE(ki.status,'current')='current'

        UNION ALL

        SELECT 'file' as item_type, cf.id, cf.file_name as title, cf.category, snippet(files_fts, -1, '<b>', '</b>', '...', 64) as snippet, f.rank, cf.case_id
        FROM files_fts f
        JOIN case_files cf ON cf.rowid = f.rowid
        WHERE files_fts MATCH ?1 AND cf.deleted_at IS NULL

        UNION ALL

        SELECT 'file' as item_type, cf.id, cf.file_name as title, cf.category,
               '[' || CASE WHEN j.engine='text-document' THEN 's' ELSE 'p' END || dp.page_number || '] ' || snippet(document_pages_fts, -1, '<b>', '</b>', '...', 64) as snippet,
               pf.rank as rank, cf.case_id
        FROM document_pages_fts pf
        JOIN document_pages dp ON dp.rowid = pf.rowid
        JOIN case_files cf ON cf.id = dp.file_id
        JOIN document_processing_jobs j ON j.id = dp.job_id
        WHERE document_pages_fts MATCH ?1 AND cf.deleted_at IS NULL
          AND j.status = 'completed'
          AND j.id = (
            SELECT j2.id
            FROM document_processing_jobs j2
            WHERE j2.file_id = cf.id AND j2.status = 'completed'
            ORDER BY j2.rowid DESC LIMIT 1
          )


        UNION ALL
        SELECT 'knowledge',ki.id,ki.title,ki.category,substr(ki.content,max(1,instr(lower(ki.content),lower(?2))-30),180),100,NULL
        FROM knowledge_items ki WHERE COALESCE(ki.status,'current')='current' AND (instr(lower(ki.title),lower(?2))>0 OR instr(lower(ki.content),lower(?2))>0)
        UNION ALL
        SELECT 'file',cf.id,cf.file_name,cf.category,substr(cf.ocr_text,max(1,instr(lower(cf.ocr_text),lower(?2))-30),180),100,cf.case_id
        FROM case_files cf WHERE cf.deleted_at IS NULL AND (instr(lower(cf.file_name),lower(?2))>0 OR instr(lower(COALESCE(cf.ocr_text,'')),lower(?2))>0)
        UNION ALL
        SELECT 'file',cf.id,cf.file_name,cf.category,'[' || dp.page_number || '] ' || substr(dp.plain_text,max(1,instr(lower(dp.plain_text),lower(?2))-30),180),100,cf.case_id
        FROM document_pages dp JOIN case_files cf ON cf.id=dp.file_id JOIN document_processing_jobs j ON j.id=dp.job_id
        WHERE cf.deleted_at IS NULL AND j.status='completed' AND j.id=(SELECT j2.id FROM document_processing_jobs j2 WHERE j2.file_id=cf.id AND j2.status='completed' ORDER BY j2.rowid DESC LIMIT 1)
        AND (instr(lower(dp.plain_text),lower(?2))>0 OR instr(lower(dp.markdown),lower(?2))>0)
        ),
        capped AS (
            -- 每类来源封顶 12 条。FTS 分支的 rank 是 bm25（负数），而 case/hearing/
            -- deadline 用的是字面量 80/90，ORDER BY rank 升序时 FTS 行永远排在前面：
            -- 只要 FTS 凑满 50 行，开庭和期限就一条都不返回——S1 把它们加进来白加了。
            -- 中文查询下三个 unicode61 FTS 分支基本是死的（见上面第 1 条），
            -- 那时这个封顶不起作用；ASCII 查询下它是唯一的均衡手段。
            -- (item_type, id) 的最终去重仍由下面的 HashSet 负责：每条分支对同一个条目
            -- 最多产出一行、且各分支的 rank 互不重叠，所以封顶数到的本来就是不同条目。
            SELECT item_type, id, title, category, snippet, rank, case_id,
                   ROW_NUMBER() OVER (PARTITION BY item_type ORDER BY rank) AS type_rank
            FROM all_hits
        )
        SELECT item_type, id, title, category, snippet, rank, case_id
        FROM capped
        WHERE type_rank <= 12
        ORDER BY rank LIMIT 50
    "#;

    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(rusqlite::params![fts_query,query], |row| {
        Ok(GlobalSearchResult {
            item_type: row.get(0)?,
            id: row.get(1)?,
            title: row.get(2)?,
            category: row.get(3)?,
            snippet: row.get(4)?,
            case_id: row.get(6)?,
        })
    })?;

    let mut results = Vec::new();
    let mut seen=std::collections::HashSet::new();
    for row in rows {
        let row=row?;
        if seen.insert((row.item_type.clone(),row.id.clone())){results.push(row);}
    }

    Ok(results)
}

fn to_safe_fts_phrase(query: &str) -> String {
    let normalized = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('"', "\"\"");
    format!("\"{}\"", normalized)
}

#[tauri::command]
pub async fn global_search(query: String) -> Result<Vec<GlobalSearchResult>, String> {
    if query.trim().is_empty() {
        return Ok(vec![]);
    }

    run_blocking(move || {
        let conn = db::open_db()?;
        global_search_inner(&conn, &query)
    })
    .await
}

#[tauri::command]
pub async fn search_document_passages(
    query: String,
    scope: Vec<String>,
) -> Result<Vec<crate::ai::retrieval::DocumentPassage>, String> {
    run_blocking(move || crate::ai::retrieval::search(&*db::open_db()?, &query, &scope, 30)).await
}

#[tauri::command]
pub async fn reasoning_search(
    app: tauri::AppHandle,
    query: String,
    scope: Vec<String>,
) -> Result<String, String> {
    crate::ai::page_index::navigate_and_reason_search(app, &query, scope).await
}

#[cfg(test)]
mod tests {
    use super::{global_search_inner, to_safe_fts_phrase};

    #[test]
    fn global_search_reads_completed_document_pages() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::db::schema::SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        crate::db::schema::run_migrations(&conn, 1).unwrap();
        conn.execute_batch(
            "INSERT INTO cases (id, case_name, client_name, opponent_name)
             VALUES ('c1', '测试案件', '委托人', '相对方');
             INSERT INTO case_files (id, case_id, file_name, file_path, category)
             VALUES ('f1', 'c1', '扫描卷宗.pdf', '/tmp/scan.pdf', 'evidence');
             INSERT INTO document_processing_jobs (id, file_id, source_sha256, status, completed_at, updated_at)
             VALUES ('j1', 'f1', 'sha', 'completed', '2026-09-04 10:00:00', '2026-09-04 10:00:00');
             INSERT INTO document_pages (job_id, file_id, page_number, plain_text, markdown)
             VALUES ('j1', 'f1', 3, '第三页记载行政裁决与侵权事实并行处理', '');",
        )
        .unwrap();

        let results = global_search_inner(&conn, "行政裁决").unwrap();
        assert!(results.iter().any(|item| {
            item.item_type == "file"
                && item.id == "f1"
                && item.snippet.as_deref().unwrap_or_default().contains("[p3]")
        }));
        conn.execute_batch(
            "INSERT INTO document_processing_jobs(id,file_id,source_sha256,status,completed_at,updated_at)
             VALUES('j2','f1','new-sha','completed','2026-09-04 10:00:00','2026-09-04 10:00:00');
             INSERT INTO document_pages(job_id,file_id,page_number,plain_text,markdown)
             VALUES('j2','f1',1,'新版本开庭通知','');"
        ).unwrap();
        assert!(global_search_inner(&conn, "行政裁决").unwrap().is_empty());
        assert!(global_search_inner(&conn, "开庭通知")
            .unwrap()
            .iter()
            .any(|item| item.id == "f1"));
    }

    #[test]
    fn global_search_reads_document_page_markdown() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::db::schema::SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        crate::db::schema::run_migrations(&conn, 1).unwrap();
        conn.execute_batch(
            "INSERT INTO cases (id, case_name, client_name, opponent_name)
             VALUES ('c1', '测试案件', '委托人', '相对方');
             INSERT INTO case_files (id, case_id, file_name, file_path, category)
             VALUES ('f1', 'c1', '扫描卷宗.pdf', '/tmp/scan.pdf', 'evidence');
             INSERT INTO document_processing_jobs (id, file_id, source_sha256, status, completed_at, updated_at)
             VALUES ('j1', 'f1', 'sha', 'completed', '2026-09-04 10:00:00', '2026-09-04 10:00:00');
             INSERT INTO document_pages (job_id, file_id, page_number, plain_text, markdown)
             VALUES ('j1', 'f1', 4, '', '## 行政裁决\n民事侵权事实同步审理');",
        )
        .unwrap();

        let results = global_search_inner(&conn, "行政裁决").unwrap();
        assert!(results.iter().any(|item| {
            item.id == "f1" && item.snippet.as_deref().unwrap_or_default().contains("[p4]")
        }));
    }

    #[test]
    fn global_search_escapes_fts_special_characters() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::db::schema::SCHEMA_SQL).unwrap();
        conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        crate::db::schema::run_migrations(&conn, 1).unwrap();
        conn.execute_batch(
            "INSERT INTO knowledge_items (id, title, category, content)
             VALUES ('k1', '案件号', 'note', '案号包含 abc \"123\" (2026)');",
        )
        .unwrap();

        let results = global_search_inner(&conn, "abc \"123\" (2026)").unwrap();
        assert!(results.iter().any(|item| item.id == "k1"));
        assert_eq!(to_safe_fts_phrase("abc \"123\""), "\"abc \"\"123\"\"\"");
    }
}
