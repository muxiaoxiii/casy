use casy_lib::{commands::inbox, db};
use serde_json::{json, Value};

async fn confirm(id: &str, action: &str, intent: Value) -> Result<Value, String> {
    inbox::confirm_inbox_action(id.into(), action.into(), Some("capture-case".into()), None, Some(intent)).await
}

/// Phase 3 ①：create_deadline 必须真正落 case_deadlines（此前降级成建任务，
/// 期限与任务两套入口分裂）。同时校验 court_order_ref 指向依据凭据。
#[tokio::test]
async fn create_deadline_writes_case_deadlines_not_a_task() {
    let profile = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", profile.path());
    db::enable_test_mode();
    let conn = db::open_db().unwrap();
    for (version, sql) in db::schema::MIGRATIONS.iter().take_while(|(version,_)|version.parse::<i64>().unwrap()<=30) {
        conn.execute_batch(sql).unwrap();
        conn.pragma_update(None,"user_version",version.parse::<i64>().unwrap()).unwrap();
    }
    db::init_db(&conn).unwrap();
    conn.execute("INSERT INTO cases(id,case_name,client_name) VALUES('capture-case','合成捕获案件','合成客户')", []).unwrap();
    conn.execute(
        "INSERT INTO inbox_items(id,source_type,title,content_text,status) VALUES('deadline-1','note','举证期限','（2026）鲁02民初664号 举证期限至2026-11-05','pending')",
        [],
    )
    .unwrap();

    let result = confirm("deadline-1", "create_deadline", json!({
        "deadlineName": "举证期限",
        "dueDate": "2026-11-05",
        "triggerDate": "2026-10-13",
        "legalBasis": "民诉法第 65 条",
    }))
    .await
    .unwrap();

    assert_eq!(result["action"], "deadline_created", "应报告建立了期限而非任务");
    let deadline_id = result["deadlineId"].as_str().expect("应返回期限 id");
    // 落库到 case_deadlines，且来源为 manual、带法条依据
    let (name, due, source, basis, order_ref): (String, String, String, String, Option<String>) = conn
        .query_row(
            "SELECT deadline_name, due_date, deadline_source, legal_basis, court_order_ref FROM case_deadlines WHERE id=?1",
            [deadline_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(name, "举证期限");
    assert_eq!(due, "2026-11-05");
    assert_eq!(source, "manual");
    assert_eq!(basis, "民诉法第 65 条");
    assert_eq!(order_ref.as_deref(), Some("deadline-1"), "court_order_ref 应指向依据凭据");
    // 不应再降级建任务
    assert_eq!(
        conn.query_row("SELECT count(*) FROM tasks WHERE inbox_source_id='deadline-1'", [], |r| r.get::<_,i64>(0)).unwrap(),
        0,
        "有案件时不应降级为任务"
    );
    // 收件箱项照常标记已处理
    let status: String = conn
        .query_row("SELECT status FROM inbox_items WHERE id='deadline-1'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(status, "filed");
}
