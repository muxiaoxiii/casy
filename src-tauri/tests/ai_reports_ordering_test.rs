//! AI 报表（每日早报 / 每周总结）的两处正确性缺陷。
//!
//! 1. `ORDER BY priority` 是字典序。tasks.priority 的取值是
//!    urgent_important / important / urgent / normal，字典序给出
//!    important → normal → urgent → urgent_important——最紧急的排最后，
//!    早报的"今日到期"整个是反的。
//! 2. `hearing_date[11..]` 对没有 CHECK 约束的 TEXT 列做字节切片。
//!    写入 "2026年11月14日" 时字节 11 落在 "月"（字节 9-11）中间，
//!    `byte index 11 is not a char boundary` 直接 panic。
//!    在 run_blocking 里表现为一句 "task panicked"，整份早报打不开。

use casy_lib::db;

/// 用库自己的 schema + 迁移建一条独立的内存库。
/// 不走 open_db()：那是进程级连接池，两个测试并发跑会互相锁。
fn test_conn() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(db::schema::SCHEMA_SQL).unwrap();
    conn.execute_batch("PRAGMA user_version = 1;").unwrap();
    db::schema::run_migrations(&conn, 1).unwrap();
    conn
}

#[test]
fn today_focus_orders_by_urgency_not_alphabetically() {
    let conn = test_conn();
    conn.execute_batch(
        "INSERT INTO cases(id,case_name,client_name) VALUES('c1','案件','委托人');
         INSERT INTO tasks(id,task_name,case_id,created_date,priority,due_date,completed,deleted_at) VALUES
           ('t-normal','一般的事','c1','2026-11-14','normal','2026-11-14',0,NULL),
           ('t-urgent','紧急的事','c1','2026-11-14','urgent','2026-11-14',0,NULL),
           ('t-important','重要不紧急','c1','2026-11-14','important','2026-11-14',0,NULL),
           ('t-both','又急又重要','c1','2026-11-14','urgent_important','2026-11-14',0,NULL);",
    )
    .unwrap();

    // 直接调用生产函数：复制一份 SQL 的测试 revert 不掉生产代码，等于没测
    let focus = casy_lib::ai::reports::generate_today_focus(&conn, "2026-11-14").unwrap();
    let order: Vec<String> = focus.due_today.into_iter().map(|t| t.priority).collect();

    // 字典序会是 important / normal / urgent / urgent_important——最紧急的排最后。
    assert_eq!(
        order,
        vec!["urgent_important", "urgent", "important", "normal"],
        "今日到期必须按紧迫度排序"
    );
}

#[test]
fn hearing_time_extraction_is_boundary_safe_and_date_filtered() {
    let conn = test_conn();
    conn.execute_batch(
        "INSERT INTO cases(id,case_name,client_name) VALUES('c1','案件','委托人');
         INSERT INTO hearings(id,case_id,hearing_record,hearing_name,hearing_date) VALUES
           ('h-cjk','c1','庭审笔录','中文日期庭','2026年11月14日'),
           ('h-ok','c1','庭审笔录','带时间的庭','2026-11-14 09:30'),
           ('h-short','c1','庭审笔录','仅日期的庭','2026-11-14');",
    )
    .unwrap();

    let focus = casy_lib::ai::reports::generate_today_focus(&conn, "2026-11-14").unwrap();
    let extracted: Vec<(String, String)> = focus
        .hard_schedule
        .into_iter()
        .map(|s| (s.title, s.time))
        .collect();

    // 实测结论（这条测试的作用是把结论钉住，别当反证）：
    // "2026年11月14日" 根本进不到切片那一步——两个调用点前面都有
    // `WHERE date(hearing_date) = ?1`，SQLite 的 date() 解析不了它就返回 NULL，
    // 行被过滤掉。所以原来的 hearing_date[11..] 在这两条查询上并不会 panic。
    // 改成 str::get 属于防御性加固（hearing_date 是 TEXT NOT NULL、无 CHECK，
    // 将来任何人去掉那个 date() 过滤或换一种取数方式，字节切片就会变成真 panic），
    // 不是修一个线上会触发的崩溃。
    assert_eq!(
        extracted,
        vec![
            ("仅日期的庭".to_string(), String::new()),
            ("带时间的庭".to_string(), "09:30".to_string()),
        ],
        "date() 过滤掉不可解析的中文日期；可解析的取到时间部分"
    );
}
