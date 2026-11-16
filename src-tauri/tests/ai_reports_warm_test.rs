//! 早报/周报的"情绪价值层"：跨模块成果聚合 + 温暖口吻 Markdown。
//!
//! 这条路径的全部承诺是**无 AI 也能用**：纯 SQL 统计 + 规则拼接。因此测试也
//! 全部走真实内存库 + 生产函数（复制一份 SQL 的测试 revert 不掉生产代码）。
//!
//! 守住的三个边界：
//! 1. 跨模块成果必须真的跨模块——只数任务的话，写了三份文书、沉淀了五条知识
//!    只是没勾任务的日子会被统计成"0 项"，而那正是最需要被肯定的一天；
//! 2. 空一天不能输出"完成率 0%"这种数字鞭尸，也不能铺一墙零；
//! 3. Markdown 只许用前端渲染器支持的语法（标题 / `- ` 列表 / 段落 / `**粗体**`），
//!    否则 BriefingModal 会把原文当段落吐出来。

use casy_lib::ai::reports::{
    collect_achievements, daily_encouragement, generate_daily_brief, generate_weekly_summary,
    Achievement, YesterdayReview,
};
use casy_lib::db;
use chrono::Datelike;

/// 用库自己的 schema + 迁移建一条独立的内存库。
/// 不走 open_db()：那是进程级连接池，两个测试并发跑会互相锁。
fn test_conn() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(db::schema::SCHEMA_SQL).unwrap();
    conn.execute_batch("PRAGMA user_version = 1;").unwrap();
    db::schema::run_migrations(&conn, 1).unwrap();
    conn
}

/// 一天里跨模块都有产出：任务完成、案件推进、知识、文书、收件箱清理、便签、文件。
fn seed_a_full_day(conn: &rusqlite::Connection, day: &str) {
    conn.execute_batch(&format!(
        "INSERT INTO cases(id,case_name,client_name) VALUES('c1','专利无效案','某公司');
         INSERT INTO tasks(id,task_name,case_id,created_date,priority,due_date,completed,deleted_at)
           VALUES('t1','提交答辩意见','c1','{day}','urgent','{day}',1,NULL);
         INSERT INTO task_events(id,task_id,event_type,occurred_at) VALUES
           ('e1','t1','completed','{day} 10:00:00');
         INSERT INTO case_track_history(id,case_id,track,from_status,to_status,changed_at) VALUES
           ('h1','c1','专利无效','受理','实质审查','{day} 11:00:00');
         INSERT INTO knowledge_items(id,title,category,content,created_at) VALUES
           ('k1','创造性争点整理','note','……','{day} 09:00:00');
         INSERT INTO drafts(id,case_id,title,created_at) VALUES
           ('d1','c1','答辩意见书','{day} 09:30:00');
         INSERT INTO inbox_items(id,source_type,title,status,processed_at) VALUES
           ('i1','email','对方证据交换函','filed','{day} 12:00:00'),
           ('i2','file','扫描件.pdf','dismissed','{day} 12:30:00');
         INSERT INTO sticky_notes(id,title,body_markdown,revision,color,created_at,updated_at)
           VALUES ('s1','口审提醒','带上对比文件',1,'amber','{day} 08:00:00','{day} 08:00:00');
         INSERT INTO case_files(id,case_id,file_name,file_path,category,created_at) VALUES
           ('f1','c1','证据三.pdf','/tmp/证据三.pdf','evidence','{day} 13:00:00');"
    ))
    .unwrap();
}

#[test]
fn achievements_span_every_module_not_just_tasks() {
    let conn = test_conn();
    seed_a_full_day(&conn, "2026-11-15");

    let got = collect_achievements(&conn, "2026-11-15", "2026-11-15").unwrap();
    let kinds: Vec<&str> = got.iter().map(|a| a.kind.as_str()).collect();

    // 七类成果一类都不能少。修前这里只有"完成任务 N 项"一项——
    // 写了文书、沉淀了知识、清了收件箱的那天，报表开头就是 0。
    for expected in ["task", "case", "knowledge", "draft", "inbox", "sticky", "file"] {
        assert!(kinds.contains(&expected), "缺少 {} 类成果，实际 {:?}", expected, kinds);
    }

    let by_kind = |k: &str| got.iter().find(|a| a.kind == k).unwrap();
    assert_eq!(by_kind("task").count, 1);
    assert_eq!(by_kind("task").label, "完成了 1 项任务");
    assert_eq!(by_kind("task").highlights, vec!["提交答辩意见".to_string()]);
    assert_eq!(by_kind("knowledge").count, 1);
    assert_eq!(by_kind("knowledge").label, "沉淀了 1 条知识");
    assert_eq!(by_kind("draft").label, "写出了 1 份文书");
    assert_eq!(by_kind("inbox").count, 2, "归档与忽略都算清理");
    assert_eq!(by_kind("case").label, "1 个案件有了新进展");
    // 文件/便签的细节标题也要带上，卡片上才知道具体是什么
    assert_eq!(by_kind("file").highlights, vec!["证据三.pdf".to_string()]);
}

#[test]
fn empty_day_yields_no_achievements_rather_than_a_wall_of_zeros() {
    let conn = test_conn();
    let got = collect_achievements(&conn, "2026-11-15", "2026-11-15").unwrap();
    assert!(got.is_empty(), "什么都没做的日子不该有成果行，实际 {:?}", got);
}

#[test]
fn achievements_only_count_the_requested_window() {
    let conn = test_conn();
    seed_a_full_day(&conn, "2026-11-15");
    conn.execute_batch(
        "INSERT INTO knowledge_items(id,title,category,content,created_at) VALUES
           ('k-old','上周的笔记','note','……','2026-11-01 09:00:00'),
           ('k-new','今天的笔记','note','……','2026-11-15 21:00:00');",
    )
    .unwrap();

    let got = collect_achievements(&conn, "2026-11-09", "2026-11-15").unwrap();
    let knowledge = got.iter().find(|a| a.kind == "knowledge").unwrap();
    assert_eq!(knowledge.count, 2, "本周窗口内两篇：上周那篇不在窗口内");
}

#[test]
fn daily_encouragement_never_scolds_a_quiet_day() {
    let review = YesterdayReview {
        tasks_completed: 0,
        tasks_total: 0,
        completion_rate: 0.0,
        compared_to_last_week: "持平".into(),
    };

    // 空一天 + 没有逾期 → 安慰，不是"完成率 0%"
    let line = daily_encouragement(&review, &[], 0);
    assert!(!line.contains("0%"), "不许出现完成率鞭尸：{line}");
    assert!(line.contains("安静"), "空一天该被体谅：{line}");

    // 空一天 + 有逾期 → 给一个最小起点，而不是加倍责备
    let with_overdue = daily_encouragement(&review, &[], 3);
    assert!(with_overdue.contains("3 项"), "{with_overdue}");
    assert!(with_overdue.contains("最小"), "{with_overdue}");

    // 有成果但任务没清完 → 肯定推进，不催
    let small = vec![Achievement {
        kind: "knowledge".into(),
        count: 1,
        label: "沉淀了 1 条知识".into(),
        highlights: vec![],
    }];
    let partial = daily_encouragement(&review, &small, 0);
    assert!(partial.contains("推进"), "{partial}");
    assert!(!partial.contains("0%"));

    // 清单全清 → 允许休息，不再加码
    let cleared = YesterdayReview {
        tasks_completed: 5,
        tasks_total: 5,
        completion_rate: 1.0,
        compared_to_last_week: "持平".into(),
    };
    assert!(daily_encouragement(&cleared, &small, 0).contains("留一点余地"));
}

#[test]
fn daily_markdown_leads_with_warmth_and_renders_with_supported_syntax() {
    let conn = test_conn();
    seed_a_full_day(&conn, "2026-11-15");

    let brief = generate_daily_brief(&conn, "2026-11-16").unwrap();
    let md = &brief.markdown;

    // 标题 + 开场白：先讲人话再讲数字
    assert!(md.starts_with("# 每日早报 2026-11-16"));
    assert!(md.contains("早安。"), "早报该有问候：{md}");

    // 昨日收获把跨模块成果排在数字前面
    let harvest = md.find("## 昨日收获").expect("要有昨日收获段");
    let focus = md.find("## 今日焦点").expect("要有今日焦点段");
    assert!(harvest < focus, "成果要在焦点之前");
    assert!(md.contains("沉淀了 1 条知识"));
    assert!(md.contains("写出了 1 份文书"));
    assert!(md.contains("清理了 2 条收件箱"));

    // 收尾一句话必须在
    assert!(md.contains("## 一句送你"), "{md}");
    assert!(!brief.encouragement.is_empty());

    // 只许用前端渲染器支持的块级语法：# / ## / ### 标题、`- ` 列表、空行、普通段落。
    // 表格、引用、代码块都会被 briefingMarkdown.ts 当普通段落原样吐出。
    for line in md.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with("- ") {
            continue;
        }
        assert!(
            !t.starts_with('|') && !t.starts_with('>') && !t.starts_with("```"),
            "简报渲染器不支持这一行：{t}"
        );
    }

    // 结构化事实随提案/正文一起落库（structured_data）
    assert_eq!(brief.achievements.len(), 7);
}

#[test]
fn weekly_markdown_puts_the_week_achievements_first() {
    let conn = test_conn();
    // 周区间由"今天"推导（周一 → 周日）；写死日期会让测试在跨周时静默失效。
    let today = chrono::Local::now().date_naive();
    let monday = today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
    let week_start = monday.format("%Y-%m-%d").to_string();
    let week_end = (monday + chrono::Duration::days(6)).format("%Y-%m-%d").to_string();
    // 把成果种在本周中间那天，保证落在窗口内
    let mid = (monday + chrono::Duration::days(3)).format("%Y-%m-%d").to_string();
    seed_a_full_day(&conn, &mid);

    let summary = generate_weekly_summary(&conn).unwrap();
    let md = &summary.markdown;

    assert!(md.starts_with(&format!("# 每周总结 {} ~ {}", week_start, week_end)));
    assert!(md.contains("这一周也辛苦了"));
    assert!(md.contains("## 本周收获"));
    assert!(md.contains("完成了 1 项任务"));
    assert!(md.contains("## 一句送你"));
    assert!(!summary.encouragement.is_empty());
    assert!(summary.achievements.iter().any(|a| a.kind == "knowledge"));

    let harvest = md.find("## 本周收获").unwrap();
    let overview = md.find("## 本周概览").unwrap();
    assert!(harvest < overview, "成果要在数字概览之前");
}

#[test]
fn quiet_week_gets_a_gentle_report_not_an_empty_one() {
    let conn = test_conn();
    let summary = generate_weekly_summary(&conn).unwrap();

    assert!(summary.achievements.is_empty());
    assert!(summary.markdown.contains("这一周没有留下记录"));
    assert!(!summary.markdown.contains("完成率 0%"));
    assert!(summary.encouragement.contains("安静"), "{}", summary.encouragement);
}
