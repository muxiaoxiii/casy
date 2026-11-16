//! 多目标非终结「另存」（V2 规格 §5.3）的真实路径测试。
//!
//! 不用 mock：真的把 PNG 落进知识产物目录、真的把文件复制进案卷目录、真的建任务和
//! 日程、真的对 SHA-256。全部路径都在 `CASY_TEST_DATA_DIR` 指向的临时 profile 里。
//!
//! 与仓库既有约定一致，用一个测试函数串完整条路径：`db::enable_test_mode()` 用
//! OnceLock 固定库路径，而 `CASY_TEST_DATA_DIR` 是进程级环境变量——拆成多个并发
//! 测试函数会让两者互相踩。

use casy_lib::capture_assets::{self, CaptureKind, CaptureOrigin};
use casy_lib::commands::inbox;
use casy_lib::commands::inbox_exports::{self, ExportTarget};
use casy_lib::db;
use rusqlite::params;
use sha2::{Digest, Sha256};

fn png_bytes() -> Vec<u8> {
    let mut bytes = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG magic
        0x00, 0x00, 0x00, 0x0D, // IHDR length
        0x49, 0x48, 0x44, 0x52, // "IHDR"
        0x00, 0x00, 0x00, 0x02, // width = 2
        0x00, 0x00, 0x00, 0x02, // height = 2
        0x08, 0x06, 0x00, 0x00, 0x00, // 8-bit RGBA
        0x1F, 0x15, 0xC4, 0x89, // CRC
        0x00, 0x00, 0x00, 0x00, // IEND length
        0x49, 0x45, 0x4E, 0x44, // "IEND"
        0xAE, 0x42, 0x60, 0x82, // CRC
    ];
    bytes.extend_from_slice(b"multi-target-export-payload");
    bytes
}

/// 一张真 JPEG（image crate 现编码，不是手写字节）。
/// 用来钉住"JPEG 不得改个扩展名就当 PNG 用"这条。
fn jpeg_bytes() -> Vec<u8> {
    use image::{ImageBuffer, Rgb};
    let image: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(4, 4, |x, y| {
        Rgb([(x * 60) as u8, (y * 60) as u8, 128])
    });
    let mut out = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut out),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn scalar(conn: &rusqlite::Connection, sql: &str) -> String {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn knowledge_target(title: &str) -> ExportTarget {
    ExportTarget {
        kind: "knowledge".to_owned(),
        title: Some(title.to_owned()),
        category: Some("case_note".to_owned()),
        tags: Some("截图,另存".to_owned()),
        case_id: None,
        file_category: None,
        task_name: None,
        due_date: None,
        due_time: None,
        event_date: None,
        start_time: None,
        end_time: None,
        all_day: None,
        location: None,
        notes: None,
        related_case_id: None,
    }
}

fn case_target(case_id: &str) -> ExportTarget {
    ExportTarget {
        kind: "case".to_owned(),
        title: None,
        category: None,
        tags: None,
        case_id: Some(case_id.to_owned()),
        file_category: Some("证据".to_owned()),
        task_name: None,
        due_date: None,
        due_time: None,
        event_date: None,
        start_time: None,
        end_time: None,
        all_day: None,
        location: None,
        notes: None,
        related_case_id: None,
    }
}

fn task_target(name: &str) -> ExportTarget {
    ExportTarget {
        kind: "task".to_owned(),
        title: None,
        category: None,
        tags: None,
        case_id: None,
        file_category: None,
        task_name: Some(name.to_owned()),
        due_date: Some("2026-12-01".to_owned()),
        due_time: Some("09:30".to_owned()),
        event_date: None,
        start_time: None,
        end_time: None,
        all_day: None,
        location: None,
        notes: Some("跟进这张截图反映的问题".to_owned()),
        related_case_id: None,
    }
}

fn event_target(title: &str, date: &str) -> ExportTarget {
    ExportTarget {
        kind: "event".to_owned(),
        title: Some(title.to_owned()),
        category: None,
        tags: None,
        case_id: None,
        file_category: None,
        task_name: None,
        due_date: None,
        due_time: None,
        event_date: Some(date.to_owned()),
        start_time: Some("14:00".to_owned()),
        end_time: Some("15:00".to_owned()),
        all_day: Some(false),
        location: Some("第三法庭".to_owned()),
        notes: None,
        related_case_id: None,
    }
}

#[tokio::test]
async fn multi_target_export_is_non_terminal_idempotent_and_real() {
    let profile = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", profile.path());
    db::enable_test_mode();
    let data_root = profile.path().to_path_buf();

    let mut conn = db::open_db().unwrap();
    db::init_db(&conn).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
        db::schema::CURRENT_SCHEMA_VERSION,
        "v66 迁移必须把 user_version 推到当前版本"
    );

    conn.execute_batch(
        "INSERT INTO cases(id, case_name, client_name, case_no)
         VALUES('exp-case','另存验收案件','合成客户','(2026)测01号');",
    )
    .unwrap();

    // 一张截图资产 → 一条收件项（真实走捕获协议，不直接插表）
    let png = png_bytes();
    let capture = capture_assets::commit_capture(
        &mut conn,
        "op-capture-0001",
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &png,
        "屏幕截图",
        Some("区域截图"),
        None,
        None,
    )
    .unwrap();

    // 一条纯文字收件项：没有资产也要能另存到知识/任务/日程。
    let text_item = inbox::add_inbox_item(
        "paste".to_owned(),
        Some("纯文字收件项".to_owned()),
        Some("只有文字，没有图".to_owned()),
        None,
    )
    .await
    .unwrap();

    // ═══════════════════════════════════════════════════════════════
    // ① 另存到知识：产物目录 / manifest / 正文引用 / 可回读
    // ═══════════════════════════════════════════════════════════════
    let note = inbox_exports::export_inbox_item(
        "op-exp-knowledge-1".to_owned(),
        capture.inbox_item_id.clone(),
        knowledge_target("截图沉淀"),
    )
    .await
    .unwrap();
    assert_eq!(note.target_kind, "knowledge");
    assert!(!note.replayed);
    let note_asset_id = note.target_asset_id.expect("知识另存必须交出资产 ID");

    let content: String = conn
        .query_row(
            "SELECT content FROM knowledge_items WHERE id=?1",
            params![note.target_id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        content.contains(&format!("assets/{note_asset_id}")),
        "知识正文必须插入 assets/<sha>.png 引用，实际：{content}"
    );
    // manifest 与资产文件真的在这个条目自己的目录下
    let note_root = data_root.join("knowledge-artifacts").join(&note.target_id);
    let manifest_raw = std::fs::read_to_string(note_root.join("source.assets.json")).unwrap();
    assert!(manifest_raw.contains(&note_asset_id), "manifest 必须登记该资产");
    let on_disk = std::fs::read(note_root.join("assets").join(&note_asset_id)).unwrap();
    assert_eq!(sha256_hex(&on_disk), note_asset_id.trim_end_matches(".png"));
    // 原样 PNG：字节必须和捕获资产一致（不重编码）
    assert_eq!(on_disk, png, "PNG 派生图必须保留原始字节");

    // 从知识列表侧真实读回来（`read_knowledge_asset` 自己做 PNG 魔数 + 哈希校验）
    let read_back = casy_lib::commands::knowledge::read_knowledge_asset(
        note.target_id.clone(),
        note_asset_id.clone(),
    )
    .await
    .unwrap();
    use base64::Engine;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(read_back)
        .unwrap();
    assert_eq!(decoded, png);

    // ═══════════════════════════════════════════════════════════════
    // ② JPEG 必须被真正解码再编码成 PNG，而不是改扩展名
    // ═══════════════════════════════════════════════════════════════
    let jpeg = jpeg_bytes();
    assert!(jpeg.starts_with(&[0xFF, 0xD8, 0xFF]), "测试用的必须真是 JPEG");
    let jpeg_capture = capture_assets::commit_capture(
        &mut conn,
        "op-capture-0002",
        CaptureKind::ImportedFile,
        CaptureOrigin::ImportedFile,
        &jpeg,
        "照片.jpg",
        None,
        None,
        None,
    )
    .unwrap();
    let jpeg_note = inbox_exports::export_inbox_item(
        "op-exp-knowledge-2".to_owned(),
        jpeg_capture.inbox_item_id.clone(),
        knowledge_target("JPEG 转存"),
    )
    .await
    .unwrap();
    let jpeg_asset_id = jpeg_note.target_asset_id.unwrap();
    let jpeg_root = data_root.join("knowledge-artifacts").join(&jpeg_note.target_id);
    let derived = std::fs::read(jpeg_root.join("assets").join(&jpeg_asset_id)).unwrap();
    assert!(
        derived.starts_with(b"\x89PNG\r\n\x1a\n"),
        "JPEG 另存进知识后必须是真 PNG 魔数"
    );
    assert_ne!(derived, jpeg, "不能把 JPEG 原样当 PNG 存");
    assert_eq!(sha256_hex(&derived), jpeg_asset_id.trim_end_matches(".png"));

    // ═══════════════════════════════════════════════════════════════
    // ③ 另存到案件：真的复制 + 注册 + 不自动排队 OCR
    // ═══════════════════════════════════════════════════════════════
    let filed = inbox_exports::export_inbox_item(
        "op-exp-case-1".to_owned(),
        capture.inbox_item_id.clone(),
        case_target("exp-case"),
    )
    .await
    .unwrap();
    assert_eq!(filed.target_kind, "case");
    let case_path = conn
        .query_row(
            "SELECT file_path FROM case_files WHERE id=?1",
            params![filed.target_id],
            |r| r.get::<_, String>(0),
        )
        .unwrap();
    let copied = std::fs::read(&case_path).unwrap();
    assert_eq!(sha256_hex(&copied), sha256_hex(&png), "复制进案卷的必须就是那个资产");
    assert_eq!(
        scalar(
            &conn,
            &format!(
                "SELECT source_type FROM case_files WHERE id='{}'",
                filed.target_id
            )
        ),
        "inbox"
    );
    assert_eq!(
        scalar(
            &conn,
            &format!(
                "SELECT COALESCE(source_inbox_id,'') FROM case_files WHERE id='{}'",
                filed.target_id
            )
        ),
        capture.inbox_item_id
    );
    // OCR 分离：简单归卷不得自动上传/排队
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM document_processing_jobs WHERE file_id='{}'",
                filed.target_id
            )
        ),
        0,
        "另存到案件不得自动排队 OCR"
    );

    // ═══════════════════════════════════════════════════════════════
    // ④ 另存到任务 / 日程：真实创建 + 真实附件关联
    // ═══════════════════════════════════════════════════════════════
    let task = inbox_exports::export_inbox_item(
        "op-exp-task-1".to_owned(),
        capture.inbox_item_id.clone(),
        task_target("整理截图里的问题"),
    )
    .await
    .unwrap();
    assert_eq!(task.target_kind, "task");
    assert_eq!(
        scalar(
            &conn,
            &format!("SELECT task_name FROM tasks WHERE id='{}'", task.target_id)
        ),
        "整理截图里的问题"
    );
    assert_eq!(
        scalar(
            &conn,
            &format!(
                "SELECT COALESCE(due_time,'') FROM tasks WHERE id='{}'",
                task.target_id
            )
        ),
        "09:30"
    );
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM entity_asset_links
                 WHERE entity_type='task' AND entity_id='{}' AND asset_id='{}' AND role='attachment'",
                task.target_id, capture.asset_id
            )
        ),
        1,
        "任务必须真实挂上资产，只存 inboxSourceId 不算完成"
    );

    let event = inbox_exports::export_inbox_item(
        "op-exp-event-1".to_owned(),
        capture.inbox_item_id.clone(),
        event_target("举证期限核对", "2026-12-02"),
    )
    .await
    .unwrap();
    assert_eq!(event.target_kind, "event");
    assert_eq!(
        scalar(
            &conn,
            &format!(
                "SELECT title FROM calendar_events WHERE id='{}'",
                event.target_id
            )
        ),
        "举证期限核对"
    );
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM entity_asset_links
                 WHERE entity_type='event' AND entity_id='{}' AND asset_id='{}'",
                event.target_id, capture.asset_id
            )
        ),
        1,
        "日程必须真实挂上资产"
    );

    // 纯文字收件项也能另存到任务（没有资产就没有附件，不该被拒）
    let text_task = inbox_exports::export_inbox_item(
        "op-exp-task-2".to_owned(),
        text_item.clone(),
        task_target("回复客户"),
    )
    .await
    .unwrap();
    assert_eq!(text_task.target_kind, "task");
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM entity_asset_links WHERE entity_type='task' AND entity_id='{}'",
                text_task.target_id
            )
        ),
        0
    );

    // ═══════════════════════════════════════════════════════════════
    // ⑤ 非终态：四次另存之后，源收件项一条都没被标记为已处理
    // ═══════════════════════════════════════════════════════════════
    assert_eq!(
        scalar(
            &conn,
            &format!(
                "SELECT status FROM inbox_items WHERE id='{}'",
                capture.inbox_item_id
            )
        ),
        "pending",
        "另存永远不许把源收件项标成已处理"
    );
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM inbox_action_results WHERE inbox_item_id='{}'",
                capture.inbox_item_id
            )
        ),
        0,
        "另存不许走终结收据表"
    );
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM inbox_exports WHERE inbox_item_id='{}' AND state='committed'",
                capture.inbox_item_id
            )
        ),
        4,
        "一条收件项应当同时持有四张已提交回执"
    );

    // ═══════════════════════════════════════════════════════════════
    // ⑥ 幂等与冲突
    // ═══════════════════════════════════════════════════════════════
    let replay = inbox_exports::export_inbox_item(
        "op-exp-knowledge-1".to_owned(),
        capture.inbox_item_id.clone(),
        knowledge_target("截图沉淀"),
    )
    .await
    .unwrap();
    assert!(replay.replayed, "同一 operationId + 同一参数必须判为重放");
    assert_eq!(replay.target_id, note.target_id);
    assert_eq!(
        count(&conn, "SELECT count(*) FROM knowledge_items"),
        2,
        "重放不得创建第二个知识条目"
    );

    let conflict = inbox_exports::export_inbox_item(
        "op-exp-knowledge-1".to_owned(),
        capture.inbox_item_id.clone(),
        knowledge_target("换了标题"),
    )
    .await
    .unwrap_err();
    assert!(
        conflict.contains("CAS-3004"),
        "同一 operationId + 不同参数必须报冲突，实际：{conflict}"
    );

    // ═══════════════════════════════════════════════════════════════
    // ⑦ 失败保留可重试状态，然后用同一个 ID 重跑能成功
    // ═══════════════════════════════════════════════════════════════
    let failed = inbox_exports::export_inbox_item(
        "op-exp-case-2".to_owned(),
        capture.inbox_item_id.clone(),
        case_target("no-such-case"),
    )
    .await
    .unwrap_err();
    assert!(failed.contains("CAS-4001"), "目标案件不存在要报错：{failed}");
    assert_eq!(
        scalar(
            &conn,
            "SELECT state FROM inbox_exports WHERE operation_id='op-exp-case-2'"
        ),
        "failed"
    );
    assert!(!scalar(
        &conn,
        "SELECT COALESCE(error,'') FROM inbox_exports WHERE operation_id='op-exp-case-2'"
    )
    .is_empty());
    // 失败也不能动源项
    assert_eq!(
        scalar(
            &conn,
            &format!(
                "SELECT status FROM inbox_items WHERE id='{}'",
                capture.inbox_item_id
            )
        ),
        "pending"
    );
    let retried = inbox_exports::export_inbox_item(
        "op-exp-case-2".to_owned(),
        capture.inbox_item_id.clone(),
        case_target("exp-case"),
    )
    .await
    .unwrap();
    assert!(!retried.replayed, "失败后的重试是重新执行，不是重放");
    assert_eq!(
        scalar(
            &conn,
            "SELECT state FROM inbox_exports WHERE operation_id='op-exp-case-2'"
        ),
        "committed"
    );
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM case_files WHERE source_inbox_id='{}'",
                capture.inbox_item_id
            )
        ),
        2,
        "同一收件项的两份案件文件是两条独立记录"
    );

    // ═══════════════════════════════════════════════════════════════
    // ⑧ 已处理项照样可以再另存（非终态）
    // ═══════════════════════════════════════════════════════════════
    inbox::file_inbox_item(capture.inbox_item_id.clone(), "exp-case".to_owned(), "other".to_owned())
        .await
        .unwrap();
    assert_eq!(
        scalar(
            &conn,
            &format!(
                "SELECT status FROM inbox_items WHERE id='{}'",
                capture.inbox_item_id
            )
        ),
        "filed"
    );
    let after_filed = inbox_exports::export_inbox_item(
        "op-exp-task-3".to_owned(),
        capture.inbox_item_id.clone(),
        task_target("处理完之后再建一个任务"),
    )
    .await
    .unwrap();
    assert_eq!(after_filed.target_kind, "task");
    assert_eq!(
        scalar(
            &conn,
            &format!(
                "SELECT status FROM inbox_items WHERE id='{}'",
                capture.inbox_item_id
            )
        ),
        "filed",
        "另存不许把 filed 改回 pending，也不许二次触发终结逻辑"
    );

    // ═══════════════════════════════════════════════════════════════
    // ⑨ 删目标不误删共用资产
    // ═══════════════════════════════════════════════════════════════
    inbox_exports::export_inbox_item(
        "op-exp-task-1".to_owned(),
        capture.inbox_item_id.clone(),
        task_target("整理截图里的问题"),
    )
    .await
    .unwrap();
    // 直接删实体 + 断开自己的链接（与 delete_task / delete_calendar_event 同语义）
    casy_lib::commands::tasks::delete_task(task.target_id.clone(), None, None)
        .await
        .unwrap();
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM entity_asset_links WHERE entity_type='task' AND entity_id='{}'",
                task.target_id
            )
        ),
        0,
        "删任务必须断开它自己的链接"
    );
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM capture_assets WHERE missing_since IS NULL"
        ),
        2,
        "删任务绝不能删资产——它还被知识条目和案件文件引用着"
    );
    assert!(
        data_root
            .join("knowledge-artifacts")
            .join(&note.target_id)
            .join("assets")
            .join(&note_asset_id)
            .is_file(),
        "知识侧的资产文件必须还在"
    );

    // ═══════════════════════════════════════════════════════════════
    // ⑩ list_inbox_exports 报得出每条回执和它的目标名字
    // ═══════════════════════════════════════════════════════════════
    let receipts = inbox_exports::list_inbox_exports(capture.inbox_item_id.clone())
        .await
        .unwrap();
    assert_eq!(receipts.len(), 6, "六次另存应有六张回执：{receipts:?}");
    let labels: Vec<&str> = receipts
        .iter()
        .filter_map(|receipt| receipt.target_label.as_deref())
        .collect();
    assert!(labels.contains(&"截图沉淀"), "知识回执要带标题：{labels:?}");
    assert!(
        labels.iter().any(|label| label.contains("另存验收案件")),
        "案件回执要带案件名：{labels:?}"
    );
    assert!(
        labels.iter().any(|label| label.contains("整理截图里的问题")),
        "任务回执要带任务名：{labels:?}"
    );
    assert!(
        labels.iter().any(|label| label.contains("举证期限核对")),
        "日程回执要带日程标题：{labels:?}"
    );
    assert!(
        receipts
            .iter()
            .all(|receipt| receipt.state == "committed" && receipt.error.is_none()),
        "全部回执应为已提交且无错误"
    );
    // 失败过的回执也被保留（可审计），它的 error 有值
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM inbox_exports WHERE inbox_item_id<>'' AND state='failed'"
        ),
        0,
        "重试成功后 failed 行已被同一 operationId 顶成 committed"
    );
}
