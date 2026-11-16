//! 统一捕获资产协议（V2 规格 §4.1 / §9）的真实路径测试。
//!
//! 不用 mock：真的落盘、真的算 SHA-256、真的开 SQLite、真的触发失败。
//! 全部路径都在 `CASY_TEST_DATA_DIR` 指向的临时 profile 里，不碰真实 Documents。
//!
//! 与仓库既有约定一致，用一个测试函数串起整条协议：`db::enable_test_mode()` 用
//! OnceLock 固定库路径，而 `CASY_TEST_DATA_DIR` 是进程级环境变量——拆成多个
//! 并发测试函数会让两者互相踩。

use casy_lib::capture_assets::{self, CaptureKind, CaptureOrigin};
use casy_lib::db;
use rusqlite::params;
use sha2::{Digest, Sha256};

/// 1×1 透明 PNG（最小合法 PNG），外加一点填充让体积不为 0。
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
    // 追加一段可区分内容：同尺寸不同字节必须产生不同 sha256。
    bytes.extend_from_slice(b"capture-protocol-payload");
    bytes
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn asset_path_for(conn: &rusqlite::Connection, asset_id: &str) -> String {
    conn.query_row(
        "SELECT relative_path FROM capture_assets WHERE id=?1",
        params![asset_id],
        |r| r.get(0),
    )
    .unwrap()
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[tokio::test]
async fn the_capture_protocol_is_atomic_idempotent_and_recoverable() {
    let profile = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", profile.path());
    db::enable_test_mode();

    // ── 旧库升级：v64 的库必须能无损升到 v65 ──────────────────────────
    {
        let conn = db::open_db().unwrap();
        for (version, sql) in db::schema::MIGRATIONS
            .iter()
            .take_while(|(version, _)| version.parse::<i64>().unwrap() <= 64)
        {
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", version.parse::<i64>().unwrap()).unwrap();
        }
        // 升级前的旧数据：一条文本速记 + 一条旧式文件收件项。
        conn.execute_batch(
            "INSERT INTO inbox_items(id,source_type,title,content_text,status)
             VALUES('legacy-note','note','升级前速记','旧库里的文字','pending');
             INSERT INTO inbox_items(id,source_type,title,source_path,status)
             VALUES('legacy-file','file','升级前附件','/tmp/does-not-exist-any-more.png','pending');",
        )
        .unwrap();
    }
    let mut conn = db::open_db().unwrap();
    db::init_db(&conn).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
        db::schema::CURRENT_SCHEMA_VERSION,
        "v65 迁移必须把 user_version 推到当前版本"
    );
    assert!(count(&conn, "SELECT count(*) FROM capture_assets") == 0);
    assert!(count(&conn, "SELECT count(*) FROM capture_operations") == 0);
    assert!(count(&conn, "SELECT count(*) FROM inbox_capture_meta") == 0);
    // 旧行原样可读：不需要迁移、不需要复制旧 source_path。
    let legacy_title: String = conn
        .query_row("SELECT title FROM inbox_items WHERE id='legacy-note'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(legacy_title, "升级前速记");
    let legacy_path: Option<String> = conn
        .query_row("SELECT source_path FROM inbox_items WHERE id='legacy-file'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(legacy_path.as_deref(), Some("/tmp/does-not-exist-any-more.png"));

    // ── ① 正常导入：资产 + 收件项 + 捕获元数据 + 操作回执 ─────────────
    let png = png_bytes();
    let operation = "op-first-capture-0001";
    let first = capture_assets::commit_capture(
        &mut conn,
        operation,
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &png,
        "屏幕截图",
        Some("区域截图"),
        None,
        None,
    )
    .unwrap();
    assert!(!first.replayed);
    assert!(count(&conn, "SELECT count(*) FROM capture_assets") == 1);
    assert!(count(&conn, "SELECT count(*) FROM inbox_capture_meta") == 1);
    // 只数本次协议产生的收件项：升级前插入的 legacy-file 也是 source_type='file'。
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM inbox_items i JOIN inbox_capture_meta m ON m.inbox_item_id=i.id"
        ),
        1
    );
    assert_eq!(
        conn.query_row(
            "SELECT i.status FROM inbox_items i JOIN inbox_capture_meta m ON m.inbox_item_id=i.id WHERE i.id=?1",
            [&first.inbox_item_id],
            |r| r.get::<_, String>(0),
        )
        .unwrap(),
        "pending"
    );
    assert_eq!(
        count(&conn, "SELECT count(*) FROM inbox_capture_meta WHERE capture_kind='screenshot'"),
        1
    );
    let stored_sha: String = conn
        .query_row("SELECT sha256 FROM capture_assets WHERE id=?1", [&first.asset_id], |r| r.get(0))
        .unwrap();
    assert_eq!(stored_sha, sha256_hex(&png), "库里的哈希必须等于实际字节的哈希");
    let stored_size: i64 = conn
        .query_row("SELECT byte_size FROM capture_assets WHERE id=?1", [&first.asset_id], |r| r.get(0))
        .unwrap();
    assert_eq!(stored_size, png.len() as i64);
    // 尺寸来自 PNG IHDR，不是猜的。
    let (width, height): (Option<i64>, Option<i64>) = conn
        .query_row(
            "SELECT width, height FROM capture_assets WHERE id=?1",
            [&first.asset_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((width, height), (Some(2), Some(2)));

    // 落盘位置：documents_root()/capture-assets/<id>/<id>.png
    let relative = asset_path_for(&conn, &first.asset_id);
    assert_eq!(relative, format!("capture-assets/{}/{}.png", first.asset_id, first.asset_id));
    let absolute = capture_assets::asset_absolute_path(&relative);
    assert_eq!(
        std::fs::read(&absolute).unwrap(),
        png,
        "落盘字节必须与提交字节一致"
    );
    // 同盘 staging 已清空：promote 之后不该留下暂存目录。
    assert!(!capture_assets::asset_root()
        .join(capture_assets::STAGING_DIR)
        .join(operation)
        .exists());

    // 原文件删除不影响已保存资产（源清理后目标仍可访问）。
    let source = profile.path().join("source.png");
    std::fs::write(&source, &png).unwrap();
    std::fs::remove_file(&source).unwrap();
    assert!(absolute.is_file());
    assert_eq!(capture_assets::read_asset_bytes(&conn, &first.asset_id).unwrap(), png);

    // 收件项的 source_path 是绝对路径（既有读取方按绝对路径打开）。
    let stored_path: String = conn
        .query_row(
            "SELECT source_path FROM inbox_items WHERE id=?1",
            [&first.inbox_item_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(std::path::Path::new(&stored_path), absolute);

    // ── ② 幂等重试：同一 operation ID + 同一参数 → 同一结果，不新建 ──
    let replay = capture_assets::commit_capture(
        &mut conn,
        operation,
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &png,
        "屏幕截图",
        Some("区域截图"),
        None,
        None,
    )
    .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.inbox_item_id, first.inbox_item_id);
    assert_eq!(replay.asset_id, first.asset_id);
    assert_eq!(count(&conn, "SELECT count(*) FROM capture_assets"), 1);
    assert_eq!(
        count(&conn, "SELECT count(*) FROM inbox_items i JOIN inbox_capture_meta m ON m.inbox_item_id=i.id"),
        1
    );

    // 同一 operation ID 但参数不同 → 明确冲突，不静默复用。
    let conflict = capture_assets::commit_capture(
        &mut conn,
        operation,
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &png,
        "另一个名字.png",
        Some("区域截图"),
        None,
        None,
    );
    assert!(conflict.is_err(), "参数不同的同一 operationId 必须报冲突");
    assert!(conflict.unwrap_err().to_string().contains("参数不同"));
    assert_eq!(count(&conn, "SELECT count(*) FROM capture_assets"), 1);

    // ── ③ 非法输入：伪 MIME / 空 / 超大 ────────────────────────────
    // 截图/剪贴板必须是图像：把一段文本改名成 .png 塞进来必须被拒。
    // （导入文件不在此列——见下面 ③-b，收件箱的文件入口本来就收 PDF。）
    for (label, bytes) in [
        ("text-with-png-name", b"this is definitely not an image".to_vec()),
        ("empty", Vec::new()),
        ("truncated-png", vec![0x89, 0x50, 0x4E, 0x47]),
    ] {
        let result = capture_assets::commit_capture(
            &mut conn,
            "op-invalid-payload-01",
            CaptureKind::Screenshot,
            CaptureOrigin::Screenshot,
            &bytes,
            &format!("{label}.png"),
            None,
            None,
            None,
        );
        assert!(result.is_err(), "{label} 必须被拒");
    }
    // 超大：直接压一个 32 MiB+1 的缓冲太慢，用伪造长度不可行（要真算哈希），
    // 因此单独校验 inspect_image 的边界——它与 commit_capture 走同一个入口。
    let oversized = vec![0u8; (capture_assets::MAX_CAPTURE_BYTES + 1) as usize];
    assert!(capture_assets::inspect_image(&oversized).is_err());
    assert_eq!(count(&conn, "SELECT count(*) FROM capture_assets"), 1, "失败的提交不许留下资产行");
    assert_eq!(
        count(&conn, "SELECT count(*) FROM inbox_items i JOIN inbox_capture_meta m ON m.inbox_item_id=i.id"),
        1
    );

    // ── ③-b 导入文件收非图像：PDF/文书不能因为"不是图"就被挡在收件箱外 ──
    // 曾经的实现里 import_capture_file 一律走 inspect_image，结果是一个 PDF
    // 拖进收件箱只会拿到"无法识别的图像格式"，而同一个文件从托盘"添加文件"
    // 却能进库（add_inbox_item 从不看内容类型）。同一条产品路径两种能力。
    let pdf = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj<</Type/Catalog>>endobj\n".to_vec();
    let imported_pdf = capture_assets::commit_capture(
        &mut conn,
        "op-imported-pdf-0001",
        CaptureKind::ImportedFile,
        CaptureOrigin::ImportedFile,
        &pdf,
        "(2026)京01民初1234号 传票.pdf",
        None,
        None,
        None,
    )
    .unwrap();
    let (pdf_media_type, pdf_extension) = conn
        .query_row(
            "SELECT a.media_type, a.relative_path FROM capture_assets a
             JOIN inbox_capture_meta m ON m.asset_id=a.id WHERE m.inbox_item_id=?1",
            rusqlite::params![imported_pdf.inbox_item_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .unwrap();
    assert_eq!(pdf_media_type, "application/octet-stream", "非图像按通用八位组流入库");
    assert!(pdf_extension.ends_with(".pdf"), "扩展名取自洗干净的原文件名，实际是 {pdf_extension}");
    assert_eq!(
        count(&conn, "SELECT count(*) FROM inbox_capture_meta WHERE capture_kind='imported_file'"),
        1
    );
    // 导入文件仍受空内容/大小上限约束
    assert!(capture_assets::inspect_import(&[], "a.pdf").is_err());
    assert!(capture_assets::inspect_import(&oversized, "a.pdf").is_err());

    // 非法 operation ID
    for bad in ["", "short", "../escape", "has space", &"x".repeat(129)] {
        assert!(capture_assets::commit_capture(
            &mut conn,
            bad,
            CaptureKind::Screenshot,
            CaptureOrigin::Screenshot,
            &png,
            "屏幕截图",
            None,
            None,
            None,
        )
        .is_err(), "operationId {bad:?} 必须被拒");
    }

    // ── ④ capture_kind 映射：三种入口各自落对种类 ──────────────────
    let clipboard = capture_assets::commit_capture(
        &mut conn,
        "op-clipboard-image-01",
        CaptureKind::ClipboardImage,
        CaptureOrigin::ClipboardImage,
        &png,
        "剪贴板图片",
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        count(&conn, "SELECT count(*) FROM inbox_capture_meta WHERE capture_kind='clipboard_image'"),
        1
    );
    assert_ne!(clipboard.inbox_item_id, first.inbox_item_id, "剪贴板图必须是另一条收件项");

    // ── ⑤ DB 提交失败：不许留下孤儿文件，也不许留下成功收件项 ────────
    conn.execute_batch(
        "CREATE TRIGGER qa_fail_inbox BEFORE INSERT ON inbox_items
         WHEN NEW.source_type='file' BEGIN SELECT RAISE(ABORT,'inbox insert failure'); END;",
    )
    .unwrap();
    let failed = capture_assets::commit_capture(
        &mut conn,
        "op-db-failure-000001",
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &png,
        "屏幕截图",
        None,
        None,
        None,
    );
    assert!(failed.is_err(), "DB 提交失败必须传播给界面");
    conn.execute_batch("DROP TRIGGER qa_fail_inbox").unwrap();
    // 已 promote 的文件被回收：不留没人引用的资产。
    // 3 = ① 的截图 + ④ 的剪贴板图 + ③-b 的 PDF；这次失败的提交不在其中。
    assert_eq!(count(&conn, "SELECT count(*) FROM capture_assets"), 3, "失败不许新增资产行");
    assert_eq!(
        count(&conn, "SELECT count(*) FROM inbox_items i JOIN inbox_capture_meta m ON m.inbox_item_id=i.id"),
        3,
        "失败不许产生一条不可打开的成功收件项"
    );
    // staging 也清干净了。
    assert!(!capture_assets::asset_root()
        .join(capture_assets::STAGING_DIR)
        .join("op-db-failure-000001")
        .exists());
    // 操作记录停在 failed，错误可读。
    let (state, error): (String, Option<String>) = conn
        .query_row(
            "SELECT state, error FROM capture_operations WHERE operation_id='op-db-failure-000001'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(state, "failed");
    assert!(error.unwrap_or_default().contains("inbox insert failure"));

    // 同一个 operation ID 重试：因为上次失败，这次要能真正做成（可重试）。
    let retried = capture_assets::commit_capture(
        &mut conn,
        "op-db-failure-000001",
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &png,
        "屏幕截图",
        None,
        None,
        None,
    )
    .unwrap();
    assert!(!retried.replayed);
    // 4 = ① 截图 + ④ 剪贴板图 + ③-b PDF + 这次重试成功的截图。
    assert_eq!(count(&conn, "SELECT count(*) FROM capture_assets"), 4);

    // ── ⑥ 标注派生：original_asset_id 指向原图，原图字节不被覆盖 ────
    let annotated = capture_assets::commit_capture(
        &mut conn,
        "op-annotation-0000001",
        CaptureKind::Screenshot,
        CaptureOrigin::Annotation,
        &png,
        "屏幕截图（标注）",
        None,
        None,
        Some(&first.asset_id),
    )
    .unwrap();
    assert_ne!(annotated.asset_id, first.asset_id, "标注必须是新资产，不能覆盖原图");
    let original_bytes = std::fs::read(capture_assets::asset_absolute_path(&asset_path_for(
        &conn,
        &first.asset_id,
    )))
    .unwrap();
    assert_eq!(original_bytes, png, "原始字节永不被覆盖");
    let (linked_original, origin): (Option<String>, String) = conn
        .query_row(
            "SELECT original_asset_id, origin FROM capture_assets WHERE id=?1",
            [&annotated.asset_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(linked_original.as_deref(), Some(first.asset_id.as_str()));
    assert_eq!(origin, "annotation");

    // ── ⑦ 读取时的完整性校验：磁盘上的字节被换掉必须被发现 ──────────
    let tampered_path = capture_assets::asset_absolute_path(&asset_path_for(&conn, &first.asset_id));
    let tampered_bytes = b"replaced by someone else".to_vec();
    std::fs::write(&tampered_path, &tampered_bytes).unwrap();
    let tamper = capture_assets::read_asset_bytes(&conn, &first.asset_id);
    assert!(tamper.is_err(), "内容与登记哈希不一致必须拒绝读取");
    std::fs::write(&tampered_path, &png).unwrap();
    assert_eq!(capture_assets::read_asset_bytes(&conn, &first.asset_id).unwrap(), png);

    // ── ⑧ 启动恢复：未提交的暂存残留清理；已提交但文件缺失要标记 ────
    let staging = capture_assets::asset_root().join(capture_assets::STAGING_DIR);
    std::fs::create_dir_all(staging.join("op-never-committed-01")).unwrap();
    std::fs::write(staging.join("op-never-committed-01/payload.png"), &png).unwrap();
    std::fs::create_dir_all(staging.join("op-orphan-no-record")).unwrap();
    std::fs::write(staging.join("op-orphan-no-record/payload.png"), &png).unwrap();
    conn.execute(
        "INSERT INTO capture_operations(operation_id, kind, state, params_json, created_at, updated_at)
         VALUES('op-never-committed-01','screenshot','preparing','{}',datetime('now','localtime'),datetime('now','localtime'))",
        [],
    )
    .unwrap();
    // 删掉一个已提交资产的文件，模拟"提交了但文件不见了"。
    let missing_path = capture_assets::asset_absolute_path(&asset_path_for(&conn, &clipboard.asset_id));
    std::fs::remove_file(&missing_path).unwrap();
    let (cleaned, missing) = capture_assets::recover_interrupted_captures(&conn).unwrap();
    assert!(cleaned >= 1, "未提交的操作要被清理，实际 {cleaned}");
    assert!(missing >= 1, "文件缺失的资产要被标记，实际 {missing}");
    assert!(!staging.join("op-never-committed-01").exists(), "暂存目录必须被清掉");
    assert!(!staging.join("op-orphan-no-record").exists(), "无主暂存目录必须被清掉");
    let state_after: String = conn
        .query_row(
            "SELECT state FROM capture_operations WHERE operation_id='op-never-committed-01'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state_after, "failed");
    let missing_since: Option<String> = conn
        .query_row(
            "SELECT missing_since FROM capture_assets WHERE id=?1",
            [&clipboard.asset_id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(missing_since.is_some(), "已提交但文件缺失必须记 missing_since");
    // 收件项没被删、也没被谎称成功。
    // 5 = ① 截图 + ④ 剪贴板图 + ③-b PDF + ⑤ 重试截图 + ⑥ 标注派生。
    assert_eq!(
        count(&conn, "SELECT count(*) FROM inbox_items i JOIN inbox_capture_meta m ON m.inbox_item_id=i.id"),
        5,
        "恢复流程不许删收件项"
    );
    // 读缺失资产要拿到明确错误，不是空字节。
    assert!(capture_assets::read_asset_bytes(&conn, &clipboard.asset_id).is_err());
    // 二次恢复不再重复标记（NULL 才写）。
    let (_, missing_again) = capture_assets::recover_interrupted_captures(&conn).unwrap();
    assert_eq!(missing_again, 0, "missing_since 只记一次");

    // ── ⑨ 恢复之后仍可继续捕获（恢复不是一次性开关） ────────────────
    let after_recovery = capture_assets::commit_capture(
        &mut conn,
        "op-after-recovery-001",
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &png,
        "屏幕截图",
        None,
        None,
        None,
    )
    .unwrap();
    assert!(capture_assets::read_asset_bytes(&conn, &after_recovery.asset_id).is_ok());

    // ── ⑩ 外键完整性与旧库行不受影响 ──────────────────────────────
    assert_eq!(count(&conn, "SELECT count(*) FROM pragma_foreign_key_check"), 0);
    let legacy_still_there: i64 = conn
        .query_row("SELECT count(*) FROM inbox_items WHERE id IN ('legacy-note','legacy-file')", [], |r| r.get(0))
        .unwrap();
    assert_eq!(legacy_still_there, 2, "旧库行在升级后必须原样可读");
}
