//! Inbox 服务端分页 / 筛选 / 计数（V2 规格 §3.1 + §9）。
//!
//! 关键性质：`created_at` 在同一秒内会重复，所以 OFFSET 分页会重复或漏行。
//! 这里验证稳定 `(created_at, id)` 键集游标在**故意插入大量同秒行**时不重不漏，
//! 并且计数走的是全库而不是"已加载的前 N 条"。

use casy_lib::commands::inbox;
use casy_lib::db;
use rusqlite::params;

/// 插一批同一秒的收件项：这是 OFFSET 分页最容易翻车的形状。
fn seed(conn: &rusqlite::Connection, count: i64) -> Vec<String> {
    let mut ids = Vec::new();
    for index in 0..count {
        let id = format!("seed-{index:04}");
        conn.execute(
            "INSERT INTO inbox_items(id, source_type, title, content_text, status, created_at)
             VALUES(?1,'note',?2,?3,'pending','2027-03-01 09:00:00')",
            params![id, format!("标题 {index}"), format!("正文 {index}")],
        )
        .unwrap();
        ids.push(id);
    }
    ids
}

#[tokio::test]
async fn server_side_paging_filters_and_counts_agree() {
    let profile = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", profile.path());
    db::enable_test_mode();
    let mut conn = db::open_db().unwrap();
    db::init_db(&conn).unwrap();

    // 30 条同秒速记 + 2 条截图（走 capture_assets 协议，保证 capture_kind 真实落库）。
    let ids = seed(&conn, 30);
    for index in 0..2 {
        let png = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
            0x42, 0x60, 0x82,
        ];
        casy_lib::capture_assets::commit_capture(
            &mut conn,
            &format!("op-paging-shot-{index:04}"),
            casy_lib::capture_assets::CaptureKind::Screenshot,
            casy_lib::capture_assets::CaptureOrigin::Screenshot,
            &png,
            "屏幕截图",
            None,
            None,
            None,
        )
        .unwrap();
    }

    // ── 计数：全库口径，不是"前 100 条" ──────────────────────────────
    let facets: serde_json::Value = inbox::count_inbox_facets(None).await.unwrap();
    assert_eq!(facets["all"], 32);
    assert_eq!(facets["note"], 30);
    assert_eq!(facets["screenshot"], 2);
    assert_eq!(facets["image"], 2, "图片 = 任何带持久资产的收件项");
    assert_eq!(facets["file"], 0, "截图用 source_type='file'，但 capture_kind 才是筛截图的口径");
    // 关键字计数与列表口径一致
    let searched: serde_json::Value = inbox::count_inbox_facets(Some("标题 3".into())).await.unwrap();
    assert_eq!(searched["all"], 1);

    // ── 旧 IPC 不传新参数：行为不变 ──────────────────────────────────
    let legacy = inbox::list_inbox_items(None, Some(10), Some(0), None, None, None, None)
        .await
        .unwrap();
    assert_eq!(legacy.len(), 10);

    // ── 键集游标：翻完整个列表不重不漏 ──────────────────────────────
    let mut cursor: Option<String> = None;
    let mut seen: Vec<String> = Vec::new();
    let mut pages = 0;
    loop {
        let page = inbox::list_inbox_items(
            None,
            Some(7),
            None,
            cursor.clone(),
            None,
            None,
            None,
        )
        .await
        .unwrap();
        if page.is_empty() {
            break;
        }
        for item in &page {
            seen.push(item.id.clone());
        }
        let last = page.last().unwrap();
        cursor = Some(format!("{}|{}", last.created_at, last.id));
        pages += 1;
        assert!(pages < 20, "游标分页必须在有限页内结束（疑似死循环）");
    }
    assert_eq!(pages, 5, "32 条 / 每页 7 条应为 5 页");
    let unique: std::collections::BTreeSet<&String> = seen.iter().collect();
    assert_eq!(unique.len(), seen.len(), "同一行不允许出现两次");
    assert_eq!(seen.len(), 32, "一列都不许漏");
    // 默认 newest 优先：30 条种子按 id 倒序，最后是 2 条"现在"生成的截图。
    assert_eq!(seen[0], "seed-0029");
    assert_eq!(seen[29], ids[0]);
    assert!(!seen[30].starts_with("seed-"), "末尾两条应是截图资产收件项");
    assert!(!seen[31].starts_with("seed-"));

    // ── 正序游标 ────────────────────────────────────────────────────
    let mut cursor = None;
    let mut ascending: Vec<String> = Vec::new();
    loop {
        let page = inbox::list_inbox_items(
            None,
            Some(9),
            None,
            cursor.clone(),
            None,
            None,
            Some("oldest".into()),
        )
        .await
        .unwrap();
        if page.is_empty() {
            break;
        }
        let last = page.last().unwrap();
        cursor = Some(format!("{}|{}", last.created_at, last.id));
        ascending.extend(page.into_iter().map(|item| item.id));
    }
    assert_eq!(ascending.len(), 32);
    assert!(!ascending[0].starts_with("seed-"), "正序时最早的应是截图（created_at 是现在）");
    assert_eq!(ascending[2], ids[0]);
    assert_eq!(ascending[ascending.len() - 1], "seed-0029");

    // ── capture_kind 下推：全库筛选，不靠前端截断 ────────────────────
    let screenshots = inbox::list_inbox_items(
        None,
        Some(100),
        None,
        None,
        Some("screenshot".into()),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(screenshots.len(), 2);
    assert!(screenshots
        .iter()
        .all(|item| item.source_type == "file"));
    let images = inbox::list_inbox_items(
        None,
        Some(100),
        None,
        None,
        Some("image".into()),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(images.len(), 2);
    let notes = inbox::list_inbox_items(
        None,
        Some(100),
        None,
        None,
        Some("note".into()),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(notes.len(), 30);

    // ── 状态下推 ────────────────────────────────────────────────────
    conn.execute("UPDATE inbox_items SET status='filed' WHERE id='seed-0000'", [])
        .unwrap();
    let pending = inbox::list_inbox_items(
        Some("pending".into()),
        Some(100),
        None,
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(pending.len(), 31);
    let filed = inbox::list_inbox_items(
        Some("filed".into()),
        Some(100),
        None,
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(filed.len(), 1);

    // ── 关键字下推：命中标题，也命中关联案件名 ───────────────────────
    conn.execute(
        "INSERT INTO cases(id,case_name,client_name) VALUES('paging-case','分页验收案件','合成客户')",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE inbox_items SET title='唯一标题标记', linked_case_id='paging-case' WHERE id='seed-0001'",
        [],
    )
    .unwrap();
    let by_title = inbox::list_inbox_items(None, None, None, None, None, Some("唯一标题标记".into()), None)
        .await
        .unwrap();
    assert_eq!(by_title.len(), 1);
    // LIKE 是子串语义：「标题 1」命中 标题 1/10..19 共 11 条。如实记下来，
    // 免得后来者以为这里漏了转义或截断。
    let substring = inbox::list_inbox_items(None, None, None, None, None, Some("标题 2".into()), None)
        .await
        .unwrap();
    assert_eq!(substring.len(), 11);
    let by_case = inbox::list_inbox_items(None, None, None, None, None, Some("分页验收".into()), None)
        .await
        .unwrap();
    assert_eq!(by_case.len(), 1, "关键字必须能命中关联案件名");

    // ── 坏游标要明确报错，不是静默返回空列表 ────────────────────────
    let bad = inbox::list_inbox_items(None, None, None, Some("没有分隔符".into()), None, None, None)
        .await;
    assert!(bad.is_err(), "畸形游标必须报错");
    assert!(bad.unwrap_err().contains("游标"));

    // ── 新 DTO 字段：captureKind / assetId 随列表一起回来 ────────────
    let with_meta = inbox::list_inbox_items(
        None,
        Some(100),
        None,
        None,
        Some("screenshot".into()),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(with_meta.len(), 2);
    for item in &with_meta {
        assert_eq!(item.capture_kind.as_deref(), Some("screenshot"));
        assert!(
            item.asset_id.as_deref().is_some_and(|value| !value.is_empty()),
            "截图收件项必须带上资产 ID，前端才不必再查一次"
        );
    }
    let without_meta = inbox::list_inbox_items(
        None,
        Some(100),
        None,
        None,
        Some("note".into()),
        None,
        None,
    )
    .await
    .unwrap();
    assert!(without_meta
        .iter()
        .all(|item| item.capture_kind.is_none() && item.asset_id.is_none()));

    // ── 查询计划：分页必须走索引，不能全表扫 + 临时排序 ──────────────
    // 用**真实的查询形状**（含 LEFT JOIN 与别名）做 EXPLAIN，而不是一个简化版：
    // 简化版会掩盖 join 把索引挤掉的情况。
    let plan: Vec<String> = conn
        .prepare(
            "EXPLAIN QUERY PLAN
             SELECT i.id FROM inbox_items i
             LEFT JOIN inbox_capture_meta m ON m.inbox_item_id = i.id
             WHERE i.status='pending'
             ORDER BY i.created_at DESC, i.id DESC LIMIT 7",
        )
        .unwrap()
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let joined = plan.join(" | ");
    assert!(
        joined.contains("idx_inbox_status_created_id"),
        "分页应走 (status, created_at, id) 索引，实际计划：{joined}"
    );
    assert!(
        !joined.contains("USE TEMP B-TREE FOR ORDER BY"),
        "有序索引应免去临时排序，实际计划：{joined}"
    );
    // capture_kind 筛选靠 inbox_capture_meta 主键，不应全表扫。
    let kind_plan: Vec<String> = conn
        .prepare(
            "EXPLAIN QUERY PLAN SELECT i.id FROM inbox_items i
             WHERE EXISTS(SELECT 1 FROM inbox_capture_meta m
                          WHERE m.inbox_item_id = i.id AND m.capture_kind = 'screenshot')",
        )
        .unwrap()
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let kind_joined = kind_plan.join(" | ");
    assert!(
        kind_joined.contains("sqlite_autoindex_inbox_capture_meta")
            || kind_joined.contains("SEARCH m USING INTEGER PRIMARY KEY"),
        "capture_kind 筛选应走 inbox_capture_meta 主键，实际计划：{kind_joined}"
    );
}
