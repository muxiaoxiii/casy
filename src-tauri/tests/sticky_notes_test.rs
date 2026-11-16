//! 桌面便签（V2 规格 §6）的真实路径测试。
//!
//! 不用 mock：真的建表、真的 CAS、真的把图片复制进知识产物目录、真的对
//! SHA-256。全部路径都在 `CASY_TEST_DATA_DIR` 指向的临时 profile 里。
//!
//! 与仓库既有约定一致，用一个测试函数串完整条路径：`db::enable_test_mode()` 用
//! OnceLock 固定库路径，而 `CASY_TEST_DATA_DIR` 是进程级环境变量——拆成多个并发
//! 测试函数会让两者互相踩。
//!
//! 窗口那条路径（`open_sticky_window` / `restore_sticky_windows_on_launch`）需要
//! 真的 AppHandle 和主线程，集成测试里造不出来；这里只覆盖它下面的数据层
//! （`sticky_windows` 的读写、is_open 不动 revision、恢复候选集），窗口创建本身
//! 由 `cargo build --release` + 打包版人工验收覆盖（见交付报告的环境跳过项）。

use casy_lib::capture_assets::{self, CaptureKind, CaptureOrigin};
use casy_lib::commands::editor_recovery;
use casy_lib::commands::sticky::{self, StickyDeliveryTarget};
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
    bytes.extend_from_slice(b"sticky-note-payload");
    bytes
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn scalar(conn: &rusqlite::Connection, sql: &str) -> String {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn revision_of(conn: &rusqlite::Connection, id: &str) -> i64 {
    conn.query_row(
        "SELECT revision FROM sticky_notes WHERE id=?1",
        params![id],
        |r| r.get(0),
    )
    .unwrap()
}

/// 让本测试的设备 ID 与同进程其他用例隔开。
/// `sticky_windows` 的主键是 `(note_id, device_id)`，共用设备 ID 会让
/// "启动恢复"列表在用例之间互相污染。
fn isolate_device() {
    let unique = format!("test-device-{}", uuid::Uuid::new_v4());
    std::env::set_var("CASY_TEST_DEVICE_ID", unique);
}

fn delivery_target(kind: &str) -> StickyDeliveryTarget {
    StickyDeliveryTarget {
        kind: kind.to_owned(),
        title: Some("开庭前核对证据".to_owned()),
        task_name: Some("核对证据目录".to_owned()),
        event_date: Some("2026-12-08".to_owned()),
        start_time: Some("09:30".to_owned()),
        end_time: Some("10:30".to_owned()),
        all_day: Some(false),
        case_id: None,
        category: None,
        notes: None,
    }
}

#[tokio::test]
async fn sticky_notes_have_cas_recovery_window_state_and_real_delivery() {
    isolate_device();
    let profile = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", profile.path());
    db::enable_test_mode();

    let mut conn = db::open_db().unwrap();
    db::init_db(&conn).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
        db::schema::CURRENT_SCHEMA_VERSION,
        "v67 迁移必须把 user_version 推到当前版本"
    );
    conn.execute_batch(
        "INSERT INTO cases(id, case_name, client_name, case_no)
         VALUES('sticky-case','便签验收案件','合成客户','(2026)测02号');",
    )
    .unwrap();

    // 一张真截图资产，作为便签附件（走完整捕获协议，不直接插表）
    let capture = capture_assets::commit_capture(
        &mut conn,
        "op-sticky-capture-1",
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &png_bytes(),
        "便签截图",
        Some("区域截图"),
        None,
        None,
    )
    .unwrap();

    // ═══════════════════════════════════════════════════════════════
    // ① 新建：幂等 + 默认 revision=1
    // ═══════════════════════════════════════════════════════════════
    let created = sticky::create_sticky_note(
        "op-sticky-create-1".to_owned(),
        Some("庭审要点".to_owned()),
        Some("待补：对方主张的现有技术范围".to_owned()),
    )
    .await
    .unwrap();
    assert_eq!(created.revision, 1);
    assert_eq!(created.title, "庭审要点");

    // 同一个 operationId 再建一次：必须回到原来那条，不能多一张空便签
    let replayed = sticky::create_sticky_note(
        "op-sticky-create-1".to_owned(),
        Some("庭审要点".to_owned()),
        Some("待补：对方主张的现有技术范围".to_owned()),
    )
    .await
    .unwrap();
    assert_eq!(replayed.id, created.id, "同一 operationId 重试不得新建第二张便签");
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sticky_notes"), 1);

    // ═══════════════════════════════════════════════════════════════
    // ② CAS：正确 revision 保存成功并 +1；陈旧 revision 返回 conflict
    // ═══════════════════════════════════════════════════════════════
    let saved = sticky::update_sticky_note(
        created.id.clone(),
        created.revision,
        Some("庭审要点（已扩充）".to_owned()),
        Some("补充：对比文件 D1 的公开日".to_owned()),
        Some("sky".to_owned()),
        Some(vec![capture.asset_id.clone()]),
    )
    .await
    .unwrap();
    assert_eq!(saved.status, "saved");
    assert_eq!(saved.note.as_ref().unwrap().revision, 2);
    assert_eq!(revision_of(&conn, &created.id), 2);
    // 附件关联必须真的落库（规格 §4：便签图片用 asset ID + 明确引用表）
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM entity_asset_links WHERE entity_type='sticky_note'"
        ),
        1
    );
    assert_eq!(
        scalar(
            &conn,
            "SELECT asset_id FROM entity_asset_links WHERE entity_type='sticky_note'"
        ),
        capture.asset_id.clone()
    );

    // 用过期 revision 再存：0 行更新 → conflict，且当前版本要带回来
    let conflict = sticky::update_sticky_note(
        created.id.clone(),
        1, // 已经落后一版
        Some("我想覆盖".to_owned()),
        Some("覆盖正文".to_owned()),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(conflict.status, "conflict");
    assert_eq!(conflict.current_note.as_ref().unwrap().revision, 2);
    assert_eq!(
        scalar(&conn, "SELECT title FROM sticky_notes"),
        "庭审要点（已扩充）",
        "冲突不得覆盖服务端内容"
    );

    // 引用一个不存在的资产 ID：明确失败，不留一张永远打不开的图
    let dangling = sticky::update_sticky_note(
        created.id.clone(),
        2,
        None,
        None,
        None,
        Some(vec!["no-such-asset".to_owned()]),
    )
    .await;
    assert!(dangling.is_err(), "悬空资产引用必须明确失败");
    assert_eq!(revision_of(&conn, &created.id), 2, "失败的保存不得推进 revision");

    // ═══════════════════════════════════════════════════════════════
    // ③ 窗口几何：单独一张表，不顶 revision
    // ═══════════════════════════════════════════════════════════════
    let state = sticky::set_sticky_window_state(
        created.id.clone(),
        Some(-1200.0), // 副屏负坐标：多屏布置的真实形状
        Some(80.0),
        Some(360.0),
        Some(420.0),
        Some("display-2".to_owned()),
        Some(true),
        Some(true),
    )
    .await
    .unwrap();
    assert!(state.is_open);
    assert!(state.always_on_top);
    assert_eq!(state.x, Some(-1200.0));
    assert_eq!(
        revision_of(&conn, &created.id),
        2,
        "窗口几何绝不能顶正文 revision"
    );

    // 同设备同 note 只有一行：每次挪窗是 UPDATE，不是堆一行
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM sticky_windows"),
        1,
        "同一 (note_id, device_id) 只能有一行窗口状态"
    );
    sticky::set_sticky_window_state(created.id.clone(), Some(10.0), Some(20.0), None, None, None, None, None)
        .await
        .unwrap();
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sticky_windows"), 1);
    assert_eq!(
        scalar(&conn, "SELECT CAST(x AS TEXT) FROM sticky_windows"),
        "10.0"
    );
    // 只传 x 不能把 y 抹掉
    assert_eq!(
        scalar(&conn, "SELECT CAST(y AS TEXT) FROM sticky_windows"),
        "20.0"
    );

    // 列表里的 is_open 要反映窗口状态（主窗口便签页靠它显示"窗口已开"）
    let summaries = sticky::list_sticky_notes(None, Some(false)).await.unwrap();
    assert_eq!(summaries.len(), 1);
    assert!(summaries[0].is_open);
    assert_eq!(summaries[0].asset_count, 1);

    // 关窗只改 is_open，不删 note、不删窗口行
    sticky::close_sticky_window(created.id.clone()).await.unwrap();
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM sticky_windows WHERE is_open=1"),
        0
    );
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sticky_notes WHERE deleted_at IS NULL"), 1);
    let after_close = sticky::list_sticky_notes(None, Some(false)).await.unwrap();
    assert!(!after_close[0].is_open);

    // 启动恢复候选集只收"还开着"的
    let candidates = db::with_conn(sticky::restore_candidates).unwrap();
    assert_eq!(candidates.len(), 0, "关过的窗不该被恢复");

    // ═══════════════════════════════════════════════════════════════
    // ④ 送入 Inbox：快照 + 幂等 + 便签之后改动不回写
    // ═══════════════════════════════════════════════════════════════
    let delivered = sticky::deliver_sticky_note(
        "op-sticky-deliver-inbox-1".to_owned(),
        created.id.clone(),
        delivery_target("inbox"),
    )
    .await
    .unwrap();
    assert!(!delivered.replayed);
    let inbox_id = delivered.target_id.clone().unwrap();
    assert_eq!(
        scalar(&conn, &format!("SELECT source_type FROM inbox_items WHERE id='{inbox_id}'")),
        "note"
    );
    // 快照：收件项正文就是那一秒的便签正文
    assert_eq!(
        scalar(&conn, &format!("SELECT content_text FROM inbox_items WHERE id='{inbox_id}'")),
        "补充：对比文件 D1 的公开日"
    );
    // 收件项仍是 pending：便签投递**不是**终态整理
    assert_eq!(
        scalar(&conn, &format!("SELECT status FROM inbox_items WHERE id='{inbox_id}'")),
        "pending"
    );
    // 图片跟着过去（收件项自己能预览）。关系走 inbox_capture_meta——
    // entity_asset_links 的 CHECK 里没有 inbox_item，硬写会被 OR IGNORE 静默吞掉。
    assert_eq!(
        scalar(
            &conn,
            &format!("SELECT asset_id FROM inbox_capture_meta WHERE inbox_item_id='{inbox_id}'")
        ),
        capture.asset_id.clone()
    );
    assert_eq!(
        scalar(
            &conn,
            &format!("SELECT capture_kind FROM inbox_capture_meta WHERE inbox_item_id='{inbox_id}'")
        ),
        "sticky"
    );

    // 同一个 operationId 重试：不产生第二份
    let replayed_delivery = sticky::deliver_sticky_note(
        "op-sticky-deliver-inbox-1".to_owned(),
        created.id.clone(),
        delivery_target("inbox"),
    )
    .await
    .unwrap();
    assert!(replayed_delivery.replayed);
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM inbox_items WHERE source_type='note'"),
        1,
        "重试不得新增第二份收件项"
    );

    // 同一个 operationId 换参数：明确冲突
    let conflict_delivery = sticky::deliver_sticky_note(
        "op-sticky-deliver-inbox-1".to_owned(),
        created.id.clone(),
        delivery_target("task"),
    )
    .await;
    assert!(conflict_delivery.is_err(), "同 ID 不同参数必须冲突");
    let message = conflict_delivery.unwrap_err().to_string();
    assert!(message.contains("CAS-3008"), "错误要带错误码：{message}");

    // 便签之后被改：已送出的收件项一个字不动
    sticky::update_sticky_note(
        created.id.clone(),
        2,
        None,
        Some("我后来改过的正文".to_owned()),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        scalar(&conn, &format!("SELECT content_text FROM inbox_items WHERE id='{inbox_id}'")),
        "补充：对比文件 D1 的公开日",
        "便签后续改动不得静默改写已处理的收件项"
    );

    // ═══════════════════════════════════════════════════════════════
    // ⑤ 送入知识：新建知识 + 图片复制进目标 manifest（不共用便签资产）
    // ═══════════════════════════════════════════════════════════════
    let knowledge = sticky::deliver_sticky_note(
        "op-sticky-deliver-knowledge-1".to_owned(),
        created.id.clone(),
        delivery_target("knowledge"),
    )
    .await
    .unwrap();
    let knowledge_id = knowledge.target_id.clone().unwrap();
    let manifest_path = profile
        .path()
        .join("knowledge-artifacts")
        .join(&knowledge_id)
        .join("source.assets.json");
    assert!(manifest_path.is_file(), "知识必须有自己的 manifest：{manifest_path:?}");
    let manifest_raw = std::fs::read_to_string(&manifest_path).unwrap();
    assert!(manifest_raw.contains(".png"), "图片要真的复制进目标 manifest：{manifest_raw}");
    // manifest 里至少有一个真实文件
    let assets_dir = profile.path().join("knowledge-artifacts").join(&knowledge_id).join("assets");
    let copied: Vec<_> = std::fs::read_dir(&assets_dir).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(copied.len(), 1, "便签图片应复制一份到知识产物目录");
    let copied_bytes = std::fs::read(&copied[0]).unwrap();
    assert_eq!(
        hex::encode(Sha256::digest(&copied_bytes)),
        hex::encode(Sha256::digest(png_bytes())),
        "复制进知识的必须是原始字节"
    );
    // 便签原资产仍在：投递是复制，不是搬家
    assert!(capture_assets::asset_present(&conn, &capture.asset_id).unwrap());

    // ═══════════════════════════════════════════════════════════════
    // ⑥ 送入任务 / 日程：真实附件关联，且不顺手改案件状态
    // ═══════════════════════════════════════════════════════════════
    let task = sticky::deliver_sticky_note(
        "op-sticky-deliver-task-1".to_owned(),
        created.id.clone(),
        delivery_target("task"),
    )
    .await
    .unwrap();
    let task_id = task.target_id.clone().unwrap();
    assert_eq!(
        count(
            &conn,
            &format!("SELECT COUNT(*) FROM entity_asset_links WHERE entity_type='task' AND entity_id='{task_id}'")
        ),
        1,
        "任务上要真的挂上便签图片"
    );
    assert_eq!(
        scalar(&conn, &format!("SELECT task_name FROM tasks WHERE id='{task_id}'")),
        "核对证据目录"
    );

    let event = sticky::deliver_sticky_note(
        "op-sticky-deliver-event-1".to_owned(),
        created.id.clone(),
        delivery_target("event"),
    )
    .await
    .unwrap();
    let event_id = event.target_id.clone().unwrap();
    assert_eq!(
        count(
            &conn,
            &format!("SELECT COUNT(*) FROM entity_asset_links WHERE entity_type='event' AND entity_id='{event_id}'")
        ),
        1
    );
    assert_eq!(
        scalar(&conn, &format!("SELECT event_date FROM calendar_events WHERE id='{event_id}'")),
        "2026-12-08"
    );
    // 只建关系，不隐式改写案件/任务状态
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM tasks WHERE completed=1"),
        0,
        "送入不得顺手把任务标成完成"
    );

    // 投递回执可查（便签详情里"已送入"列表）
    let receipts = sticky::list_sticky_deliveries(created.id.clone()).await.unwrap();
    assert_eq!(receipts.len(), 4, "inbox/knowledge/task/event 四张回执");

    // ═══════════════════════════════════════════════════════════════
    // ⑦ 归档：软删除 + CAS；已交付目标**不**被级联删掉
    // ═══════════════════════════════════════════════════════════════
    let archived = sticky::archive_sticky_note(created.id.clone(), 3).await.unwrap();
    assert_eq!(archived.status, "saved");
    assert!(count(&conn, "SELECT COUNT(*) FROM sticky_notes WHERE deleted_at IS NOT NULL") == 1);
    // 默认列表不含归档
    assert_eq!(sticky::list_sticky_notes(None, Some(false)).await.unwrap().len(), 0);
    // 显式要归档才给
    assert_eq!(sticky::list_sticky_notes(None, Some(true)).await.unwrap().len(), 1);

    // 读一条已归档的便签：不存在（软删除对读可见）
    let gone = sticky::get_sticky_note(created.id.clone()).await;
    assert!(gone.is_err(), "已归档便签不该被 get 到");

    // 四类目标一个都没被级联删掉（规格 §6.4 最后一条）
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM inbox_items WHERE source_type='note'"), 1);
    assert!(
        conn.query_row(
            "SELECT COUNT(*) FROM knowledge_items WHERE id=?1",
            params![knowledge_id],
            |r| r.get::<_, i64>(0)
        )
        .unwrap()
            > 0
    );
    assert!(
        conn.query_row("SELECT COUNT(*) FROM tasks WHERE id=?1", params![task_id], |r| r.get::<_, i64>(0))
            .unwrap()
            > 0
    );
    assert!(
        conn.query_row(
            "SELECT COUNT(*) FROM calendar_events WHERE id=?1",
            params![event_id],
            |r| r.get::<_, i64>(0)
        )
        .unwrap()
            > 0
    );
    // 删便签也不删资产文件：资产还被知识/任务/日程引用着
    assert!(capture_assets::asset_present(&conn, &capture.asset_id).unwrap());

    // ═══════════════════════════════════════════════════════════════
    // ⑧ 恢复草稿：sticky 显式类型 → 另建一张，不写回原便签
    // ═══════════════════════════════════════════════════════════════
    let note_b = sticky::create_sticky_note(
        "op-sticky-create-2".to_owned(),
        Some("崩溃前的便签".to_owned()),
        Some("".to_owned()),
    )
    .await
    .unwrap();
    let draft = serde_json::json!({
        "id": note_b.id,
        "title": "崩溃前的便签",
        "content": "用户强退前打的最后一段",
        "kind": "sticky",
        "baseRevision": note_b.revision,
    });
    db::set_setting(
        &conn,
        "editor_recovery:11111111-2222-3333-4444-555555555555",
        &serde_json::json!({
            "draft": draft,
            // 与当前进程不同 → 会被当成"上次进程留下的"
            "processSession": "another-process-session",
            "savedAt": db::now_local(),
        })
        .to_string(),
    )
    .unwrap();
    let recovered = editor_recovery::recover_editor_drafts().await.unwrap();
    assert_eq!(recovered, 1, "应找回 1 份便签草稿");
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM sticky_notes WHERE title LIKE '崩溃前的便签（恢复草稿%'"),
        1,
        "便签草稿要恢复成一张独立的恢复便签"
    );
    // 冲突保留双方：原便签一个字没动
    let original_body: String = conn
        .query_row(
            "SELECT body_markdown FROM sticky_notes WHERE id=?1",
            params![note_b.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(original_body, "", "恢复动作绝不写回原便签");

    // 未知类型：不当知识稿恢复，也不删记录
    db::set_setting(
        &conn,
        "editor_recovery:66666666-7777-8888-9999-000000000000",
        &serde_json::json!({
            "draft": { "id": "x", "content": "某种未来类型", "kind": "future-kind" },
            "processSession": "another-process-session",
            "savedAt": db::now_local(),
        })
        .to_string(),
    )
    .unwrap();
    editor_recovery::recover_editor_drafts().await.unwrap();
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM knowledge_items WHERE content='某种未来类型'"),
        0,
        "未知类型不得被当成知识草稿恢复"
    );
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM settings WHERE key LIKE 'editor_recovery:%'"),
        1,
        "未知类型的恢复记录必须留着，不能被删掉"
    );
}
