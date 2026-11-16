//! `global_search` 的两处取数缺陷。
//!
//! 1. **中文案件名完全搜不到。** `cases_fts` 用的是默认 unicode61 分词器，
//!    它把一整段连续 CJK 当成一个 token，所以 `MATCH '"侵权"'` 匹配不到 token
//!    "侵权案件"。knowledge 和 file 两条分支后面都跟着一个 `instr` 兜底分支，
//!    唯独 cases 没有——于是搜中文案件名 / 委托人 / 相对方 / 专利名一条都不返回。
//!    （`knowledge_trigram` 与 `document_pages_fts` 是 trigram 分词器，那两段才真的
//!    能匹配 CJK；`db/search.rs` 的混合检索走的就是 trigram。）
//!
//! 2. **单一来源的洪水会把其他来源整类埋掉。** FTS 分支的 rank 是 bm25（负数），
//!    而 case / hearing / deadline 用的是字面量 80 / 90，`ORDER BY rank` 升序时
//!    FTS 行永远排在前面。只要 FTS 凑满 50 行，开庭和期限就一条都不返回——
//!    S1 把它们加进来等于白加。

use casy_lib::db;

fn test_conn() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(db::schema::SCHEMA_SQL).unwrap();
    conn.execute_batch("PRAGMA user_version = 1;").unwrap();
    db::schema::run_migrations(&conn, 1).unwrap();
    conn
}

#[test]
fn global_search_finds_cases_by_chinese_case_name() {
    let conn = test_conn();
    conn.execute_batch(
        "INSERT INTO cases (id, case_name, client_name, case_no)
         VALUES ('c1', '侵权案件', '委托人甲', 'A-1');
         INSERT INTO cases (id, case_name, client_name, case_no)
         VALUES ('c2', '无关案件', '委托人乙', 'B-2');",
    )
    .unwrap();

    let results = casy_lib::commands::search::global_search_inner(&conn, "侵权").unwrap();

    assert!(
        results.iter().any(|r| r.item_type == "case" && r.id == "c1"),
        "中文案件名必须能搜到（cases_fts 的 unicode61 分词器匹配不了 CJK 词组）"
    );
    assert!(
        !results.iter().any(|r| r.id == "c2"),
        "不相关的案件不该出现"
    );
}

#[test]
fn global_search_finds_cases_by_party_and_patent_fields() {
    let conn = test_conn();
    conn.execute_batch(
        "INSERT INTO cases (id, case_name, client_name, opponent_name, patent_name, case_no)
         VALUES ('c-client', '某案', '深圳某科技公司', '', '', 'C-1'),
                ('c-opponent', '某案', '委托人', '北京某集团', '', 'C-2'),
                ('c-patent', '某案', '委托人', '', '一种折叠屏铰链', 'C-3');",
    )
    .unwrap();

    let results = casy_lib::commands::search::global_search_inner(&conn, "折叠屏").unwrap();
    assert!(
        results.iter().any(|r| r.item_type == "case" && r.id == "c-patent"),
        "专利名也是案件富字段，cases_fts 索引了它"
    );
    let results = casy_lib::commands::search::global_search_inner(&conn, "北京某集团").unwrap();
    assert!(
        results.iter().any(|r| r.item_type == "case" && r.id == "c-opponent"),
        "相对方名称同样要能搜到"
    );
}

#[test]
fn global_search_counts_distinct_items_not_raw_rows() {
    let conn = test_conn();
    // 15 个案子的每个都同时命中 cases_fts 与 instr 兜底两条分支（2 行/案件），
    // 再加几条知识把 FTS 的额度占掉一部分。旧 SQL 的 LIMIT 50 数的是行不是条目，
    // 且 FTS 的负 rank 永远排在前面——结果是案件整类消失。
    for i in 0..15 {
        conn.execute(
            "INSERT INTO cases (id, case_name, client_name, case_no) VALUES (?1, ?2, '委托人', ?3)",
            rusqlite::params![format!("c{i}"), format!("patent case {i}"), format!("P{i}")],
        )
        .unwrap();
    }
    for i in 0..40 {
        conn.execute(
            "INSERT INTO knowledge_items (id, title, category, content) VALUES (?1, ?2, 'note', ?3)",
            rusqlite::params![
                format!("k{i}"),
                format!("patent note {i}"),
                format!("patent claim analysis number {i}")
            ],
        )
        .unwrap();
    }

    let results = casy_lib::commands::search::global_search_inner(&conn, "patent").unwrap();

    let cases: Vec<_> = results.iter().filter(|r| r.item_type == "case").collect();
    assert_eq!(cases.len(), 12, "案件来源封顶 12 条");
    let mut ids: Vec<&str> = cases.iter().map(|r| r.id.as_str()).collect();
    ids.sort_unstable();
    let before = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), before, "同一个案件不该因为命中多条分支而重复出现");

    let knowledge: Vec<_> = results.iter().filter(|r| r.item_type == "knowledge").collect();
    assert_eq!(knowledge.len(), 12, "知识来源同样封顶 12 条");
    let mut kids: Vec<&str> = knowledge.iter().map(|r| r.id.as_str()).collect();
    kids.sort_unstable();
    let before = kids.len();
    kids.dedup();
    assert_eq!(kids.len(), before, "同一条知识只应出现一次");
}

#[test]
fn global_search_keeps_other_sources_when_one_source_floods() {
    let conn = test_conn();
    conn.execute_batch(
        "INSERT INTO cases (id, case_name, client_name, case_no) VALUES ('c1', 'patent case', '委托人', 'A-1');
         INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date)
         VALUES ('h1', 'c1', '庭审笔录', 'patent hearing', '2026-11-14 09:30');
         INSERT INTO case_deadlines (id, case_id, deadline_name, due_date, legal_basis)
         VALUES ('d1', 'c1', 'patent 答辩期', '2026-11-20', '民事诉讼法');",
    )
    .unwrap();
    // 120 条知识全部命中：没有任何来源该被另一来源的洪水埋掉
    for i in 0..120 {
        conn.execute(
            "INSERT INTO knowledge_items (id, title, category, content) VALUES (?1, ?2, 'note', ?3)",
            rusqlite::params![
                format!("k{i}"),
                format!("patent note {i}"),
                format!("patent claim analysis number {i}")
            ],
        )
        .unwrap();
    }

    let results = casy_lib::commands::search::global_search_inner(&conn, "patent").unwrap();

    for (kind, id) in [("hearing", "h1"), ("deadline", "d1"), ("case", "c1")] {
        assert!(
            results.iter().any(|r| r.item_type == kind && r.id == id),
            "{kind} 结果被知识库洪水埋掉了"
        );
    }
}
