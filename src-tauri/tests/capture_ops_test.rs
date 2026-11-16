//! 截图标注、暂存架与本机 OCR（V2 规格 §7）的真实路径测试。
//!
//! 不用 mock：真的走 `commit_derived_asset` 的 staging→fsync→rename→单事务，
//! 真的把派生 PNG 落到 `CASY_TEST_DATA_DIR` 指向的临时 profile 里，真的对
//! SHA-256。四条不变量逐条钉住：
//!
//!  1. **原图字节一个 bit 都不改。** 标注产出新资产，`original_asset_id` 指回去。
//!  2. **同一个 operationId 重试回到同一个资产**，不会因为连点两下得到两张一样的图。
//!  3. **暂存架只存引用**：取出一行不动资产文件。
//!  4. **OCR 引擎不设默认值**：不传 engine 直接报错，因为默认走联网等于
//!     在用户不知情时把可能含案件材料的截图发到外部服务。
//!
//! 窗口创建（`open_pin_window` / `open_capture_shelf_window`）需要真的
//! AppHandle 和主线程，集成测试里造不出来；这里只覆盖 label 生成与白名单
//! 判定（`pin_label` / `is_trusted_phase5_label`）。窗口本身由
//! `cargo build --release` + 打包版人工验收覆盖（见交付报告的环境跳过项）。
//!
//! 与 `sticky_notes_test.rs` 同一个理由：`db::enable_test_mode()` 用 OnceLock
//! 固定库路径，`CASY_TEST_DATA_DIR` 是进程级环境变量——拆成多个并发测试
//! 函数会让两者互相踩，所以整条路径在一个测试函数里跑完。

use casy_lib::capture_assets::{self, CaptureKind, CaptureOrigin};
use casy_lib::commands::capture_ops;
use casy_lib::db;
use rusqlite::params;
use sha2::{Digest, Sha256};

/// 一张 4×4 的真 PNG（带正确的 IHDR/CRC），`inspect_image` 认它。
/// `tag` 参与字节内容，用来区分"原图"与"标注版"。
fn png_bytes(tag: &[u8]) -> Vec<u8> {
    let mut bytes = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG magic
        0x00, 0x00, 0x00, 0x0D, // IHDR length
        0x49, 0x48, 0x44, 0x52, // "IHDR"
        0x00, 0x00, 0x00, 0x04, // width = 4
        0x00, 0x00, 0x00, 0x04, // height = 4
        0x08, 0x06, 0x00, 0x00, 0x00, // 8-bit RGBA
        0x1F, 0x15, 0xC4, 0x89, // CRC
        0x00, 0x00, 0x00, 0x00, // IEND length
        0x49, 0x45, 0x4E, 0x44, // "IEND"
        0xAE, 0x42, 0x60, 0x82, // CRC
    ];
    bytes.extend_from_slice(tag);
    bytes
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn relative_path_of(conn: &rusqlite::Connection, asset_id: &str) -> String {
    conn.query_row(
        "SELECT relative_path FROM capture_assets WHERE id=?1",
        params![asset_id],
        |r| r.get(0),
    )
    .unwrap()
}

/// 报错里是否带指定的错误码。命令层返回的是 `CAS-xxxx` 文案，测试按码断言，
/// 不按中文文案断言——文案会改，码不会。
fn has_code(error: &str, code: &str) -> bool {
    error.contains(code)
}

#[tokio::test]
async fn annotation_shelf_and_ocr_never_touch_the_original() {
    let profile = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", profile.path());
    db::enable_test_mode();

    let mut conn = db::open_db().unwrap();
    db::init_db(&conn).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
        db::schema::CURRENT_SCHEMA_VERSION,
        "v68 迁移必须把 user_version 推到当前版本"
    );

    // ---- 1. 一张真截图资产 ----
    let original_bytes = png_bytes(b"original-screenshot");
    let original_sha = sha256(&original_bytes);
    let captured = capture_assets::commit_capture(
        &mut conn,
        "op-capture-ops-original",
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &original_bytes,
        "验收截图",
        Some("区域截图"),
        None,
        None,
    )
    .unwrap();
    assert!(!captured.replayed, "新 operationId 不该被判成重放");

    // ---- 2. 标注产出新资产，原图字节不动 ----
    let annotated_bytes = png_bytes(b"annotated-version");
    let annotated_sha = sha256(&annotated_bytes);
    let annotation = capture_ops::save_capture_annotation(
        "op-capture-ops-annotation-1".to_owned(),
        captured.asset_id.clone(),
        annotated_bytes.clone(),
    )
    .await
    .unwrap();

    assert_ne!(annotation.asset_id, captured.asset_id, "标注必须是新资产，不能就地覆盖");
    assert_eq!(annotation.original_asset_id, captured.asset_id);
    assert_eq!(annotation.width, 4);
    assert_eq!(annotation.height, 4);
    assert_eq!(annotation.byte_size, annotated_bytes.len() as i64);

    // 原图文件仍是原图的 SHA-256；标注图是标注的 SHA-256。
    let original_on_disk =
        std::fs::read(capture_assets::asset_absolute_path(&relative_path_of(
            &conn,
            &captured.asset_id,
        )))
        .unwrap();
    assert_eq!(sha256(&original_on_disk), original_sha, "原图字节被改动了");
    let annotated_on_disk =
        std::fs::read(capture_assets::asset_absolute_path(&relative_path_of(
            &conn,
            &annotation.asset_id,
        )))
        .unwrap();
    assert_eq!(sha256(&annotated_on_disk), annotated_sha);
    assert_ne!(
        relative_path_of(&conn, &annotation.asset_id),
        relative_path_of(&conn, &captured.asset_id),
        "两个资产不该落在同一个文件上"
    );

    // 库里的回指关系：派生资产记 original_asset_id，kind 是 annotation。
    assert_eq!(
        conn.query_row(
            "SELECT original_asset_id FROM capture_assets WHERE id=?1",
            params![annotation.asset_id],
            |r| r.get::<_, Option<String>>(0)
        )
        .unwrap(),
        Some(captured.asset_id.clone())
    );
    assert_eq!(
        conn.query_row(
            "SELECT kind FROM capture_operations WHERE operation_id=?1",
            params!["op-capture-ops-annotation-1"],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "annotation"
    );

    // ---- 3. 幂等：同一个 operationId 回到同一个资产 ----
    let replayed = capture_ops::save_capture_annotation(
        "op-capture-ops-annotation-1".to_owned(),
        captured.asset_id.clone(),
        annotated_bytes.clone(),
    )
    .await
    .unwrap();
    assert_eq!(replayed.asset_id, annotation.asset_id, "同 operationId 重试必须回到同一资产");
    let derived_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM capture_assets WHERE original_asset_id=?1",
            params![&annotation.original_asset_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(derived_count, 1, "重放不该产生第二张标注图");

    // 换个 operationId 才是一张新图。
    let second = capture_ops::save_capture_annotation(
        "op-capture-ops-annotation-2".to_owned(),
        captured.asset_id.clone(),
        annotated_bytes.clone(),
    )
    .await
    .unwrap();
    assert_ne!(second.asset_id, annotation.asset_id, "不同 operationId 应是不同资产");

    // ---- 4. 标注一张不存在的图：明确报缺资产，不静默造一行 ----
    let missing = capture_ops::save_capture_annotation(
        "op-capture-ops-annotation-missing".to_owned(),
        "no-such-asset-id".to_owned(),
        annotated_bytes.clone(),
    )
    .await;
    assert!(missing.is_err(), "标注不存在的原图必须失败");
    assert!(has_code(&missing.unwrap_err(), "CAS-3009"));

    // ---- 5. 暂存架：加、重复加（提序不重复）、取 ----
    let shelf = capture_ops::add_to_capture_shelf(captured.asset_id.clone()).await.unwrap();
    assert_eq!(shelf.len(), 1);
    assert_eq!(shelf[0].asset_id, captured.asset_id);

    let shelf = capture_ops::add_to_capture_shelf(annotation.asset_id.clone()).await.unwrap();
    assert_eq!(shelf.len(), 2);
    assert!(shelf[0].ordinal > shelf[1].ordinal, "后加入的应排在前面（ordinal 递增）");

    // 重复加入同一个资产：提到最前，不是变成两行。
    let shelf = capture_ops::add_to_capture_shelf(captured.asset_id.clone()).await.unwrap();
    assert_eq!(shelf.len(), 2, "同一个资产重复加入不该多出一行");
    assert_eq!(shelf[0].asset_id, captured.asset_id, "重复加入应把它提到最前");

    // 取出只删暂存行，资产和文件都还在。
    let shelf = capture_ops::remove_from_capture_shelf(annotation.asset_id.clone()).await.unwrap();
    assert_eq!(shelf.len(), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM capture_assets"), 3);
    assert!(
        capture_assets::asset_absolute_path(&relative_path_of(&conn, &annotation.asset_id)).is_file(),
        "从暂存架取出不该删掉资产文件——它可能已经另存到别处"
    );

    // 暂存一个不存在的资产：报错，不插入一行悬空引用。
    let bad = capture_ops::add_to_capture_shelf("no-such-asset-id".to_owned()).await;
    assert!(bad.is_err());
    assert!(has_code(&bad.unwrap_err(), "CAS-3009"));
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM capture_shelf_items"), 1);

    // ---- 6. 暂存架上限 ----
    // 上限是"待处理"而不是"图库"：超限必须明确拒绝，不静默丢最早那张。
    // 先把上一节留下的那一行取干净，否则"正好填满"会因为起点不是 0 而错一步。
    capture_ops::remove_from_capture_shelf(captured.asset_id.clone()).await.unwrap();
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM capture_shelf_items"), 0);
    for index in 0..capture_ops::MAX_SHELF_ITEMS {
        let bytes = png_bytes(format!("shelf-{index}").as_bytes());
        let committed = capture_assets::commit_capture(
            &mut conn,
            &format!("op-capture-ops-shelf-{index}"),
            CaptureKind::Screenshot,
            CaptureOrigin::Screenshot,
            &bytes,
            &format!("暂存{index}"),
            None,
            None,
            None,
        )
        .unwrap();
        capture_ops::add_to_capture_shelf(committed.asset_id).await.unwrap();
    }
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM capture_shelf_items") as usize,
        capture_ops::MAX_SHELF_ITEMS
    );
    let overflow = png_bytes(b"shelf-overflow");
    let overflow_asset = capture_assets::commit_capture(
        &mut conn,
        "op-capture-ops-shelf-overflow",
        CaptureKind::Screenshot,
        CaptureOrigin::Screenshot,
        &overflow,
        "溢出",
        None,
        None,
        None,
    )
    .unwrap();
    let rejected = capture_ops::add_to_capture_shelf(overflow_asset.asset_id.clone()).await;
    assert!(rejected.is_err(), "超上限必须拒绝");
    assert!(rejected.unwrap_err().contains("已满"));
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM capture_shelf_items") as usize,
        capture_ops::MAX_SHELF_ITEMS,
        "被拒绝的那次不该留下行"
    );

    // 取出一张就有位置了。
    // 注意"取出一个不在架上的 ID"不是错误——DELETE 影响 0 行，返回当前列表。
    // 所以这里先问列表、按真实存在的 asset ID 取，避免把"删了 0 行"当成腾出位置。
    let freed = capture_ops::remove_from_capture_shelf(captured.asset_id.clone()).await.unwrap();
    assert_eq!(freed.len(), capture_ops::MAX_SHELF_ITEMS, "取一个不在架上的 ID 不该改变列表");
    let shelf = capture_ops::remove_from_capture_shelf(freed[0].asset_id.clone()).await.unwrap();
    assert_eq!(shelf.len(), capture_ops::MAX_SHELF_ITEMS - 1);
    capture_ops::add_to_capture_shelf(overflow_asset.asset_id).await.unwrap();
    assert_eq!(capture_ops::list_capture_shelf().await.unwrap().len(), capture_ops::MAX_SHELF_ITEMS);

    // ---- 7. OCR 引擎不设默认值 ----
    // 规格 §7 明令禁止默认走联网：那等于在用户不知情时把可能含案件材料的
    // 截图发到外部服务。所以这里是显式错误，不是回退到 local。
    let no_engine = capture_ops::recognize_capture_text(captured.asset_id.clone(), "cloud".to_owned()).await;
    assert!(no_engine.is_err(), "未知引擎必须拒绝");
    assert!(has_code(&no_engine.unwrap_err(), "CAS-3010"));

    let empty_engine = capture_ops::recognize_capture_text(captured.asset_id.clone(), "  ".to_owned()).await;
    assert!(empty_engine.is_err(), "空引擎名同样必须拒绝");

    // 本机引擎对一张没有对应文件行的资产：报缺资产，不假装识别成功。
    let gone = capture_ops::recognize_capture_text("no-such-asset-id".to_owned(), "local".to_owned()).await;
    assert!(gone.is_err());
    assert!(has_code(&gone.unwrap_err(), "CAS-3009"));

    // ---- 8. 窗口 label 只由后端造 ----
    // 前端只能传 asset ID；label 白名单外的名字一律不接受，
    // 否则一个畸形 label 就能开出任意窗口。
    assert_eq!(capture_ops::pin_label(&captured.asset_id), format!("pin-{}", captured.asset_id));
    assert!(capture_ops::is_trusted_phase5_label(&capture_ops::pin_label(&captured.asset_id)));
    assert!(capture_ops::is_trusted_phase5_label("capture-shelf"));
    assert!(!capture_ops::is_trusted_phase5_label("sticky-anything"));
    assert!(!capture_ops::is_trusted_phase5_label("pin-"));
    assert!(!capture_ops::is_trusted_phase5_label("pin-不是-uuid"));
    assert!(!capture_ops::is_trusted_phase5_label("../etc/passwd"));
}
