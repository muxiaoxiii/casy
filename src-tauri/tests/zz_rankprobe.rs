
use casy_lib::db;
#[test]
fn probe4() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(db::schema::SCHEMA_SQL).unwrap();
    conn.execute_batch("PRAGMA user_version = 1;").unwrap();
    db::schema::run_migrations(&conn, 1).unwrap();
    conn.execute_batch(
        "INSERT INTO cases (id, case_name, client_name, case_no) VALUES ('c1', '侵权案件', '委托人', 'A-1');
         INSERT INTO case_files (id, case_id, file_name, file_path, category) VALUES ('f1','c1','侵权证据.pdf','/tmp/x.pdf','evidence');",
    ).unwrap();
    let res = casy_lib::commands::search::global_search_inner(&conn, "侵权").unwrap();
    println!("PROBE4 results: {:?}", res.iter().map(|r| (r.item_type.clone(), r.id.clone())).collect::<Vec<_>>());
    // window function availability
    let wf: Result<i64,_> = conn.query_row("SELECT count(*) FROM (SELECT ROW_NUMBER() OVER (PARTITION BY id ORDER BY rowid) rn FROM cases) WHERE rn=1", [], |r| r.get(0));
    println!("PROBE4 window: {:?}", wf);
}
