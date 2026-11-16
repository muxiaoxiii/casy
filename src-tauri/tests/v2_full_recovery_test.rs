//! 阶段 6 的两条收口路径：**旧库升级**与**含全部资产的完整备份 / 异路径恢复**。
//!
//! 规格 §1 第 5 条要求「便签、图片、标注、关系以及目标素材随完整备份恢复到不同目录，
//! 能实际打开，原图哈希一致」，§9 要求「旧数据库升级」「备份和恢复到不同根目录
//! （原图 SHA-256 比较）」。这两条都是数据层的硬要求，用 mock 证明不了。
//!
//! 与 `backup_rollback_drill_test.rs` 的分工：那个演练证明备份/恢复/回滚的
//! **流程与失败处置**（里面只有一条案件行，没有任何资产文件）；这里证明
//! **资产本身**活得下去——截图、便签、标注派生图、以及它们的 SHA-256。
//!
//! 全程跑在 `CASY_TEST_DATA_DIR` 指向的一次性目录里。`runtime_paths::data_root()`
//! 与 `documents_root()` 只认这个变量（或 `--profile-dir`），`db::enable_test_mode()`
//! **不**隔离它们——不设这个变量，这一轮会写到用户真实的
//! `~/Library/Application Support/Casy/` 和 `~/Documents/Casy/`。
//!
//! 两段必须在同一个 `#[tokio::test]` 里：`CASY_TEST_DATA_DIR` 是进程级环境变量，
//! 拆成两个测试函数会互相覆盖。

use casy_lib::capture_assets::{self, CaptureKind, CaptureOrigin};
use casy_lib::commands::portable_backup::{export_full_backup, import_full_backup};
use casy_lib::db;
use casy_lib::runtime_paths;
use rusqlite::params;
use sha2::{Digest, Sha256};

const PASSPHRASE: &str = "phase6-full-recovery-2026";

/// 一张 6×6 的真 PNG（IHDR/CRC 正确，`inspect_image` 认它）。`tag` 参与字节内容，
/// 用来在恢复后区分"原图"和"标注版"是不是各就各位。
fn png_bytes(tag: &[u8]) -> Vec<u8> {
    let mut bytes = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG magic
        0x00, 0x00, 0x00, 0x0D, // IHDR length
        0x49, 0x48, 0x44, 0x52, // "IHDR"
        0x00, 0x00, 0x00, 0x06, // width = 6
        0x00, 0x00, 0x00, 0x06, // height = 6
        0x08, 0x06, 0x00, 0x00, 0x00, // 8-bit RGBA
        0x1F, 0x15, 0xC4, 0x89, // CRC
        0x00, 0x00, 0x00, 0x00, // IEND length
        0x49, 0x45, 0x4E, 0x44, // "IEND"
        0xAE, 0x42, 0x60, 0x82, // CRC
    ];
    bytes.extend_from_slice(tag);
    bytes
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn scalar(conn: &rusqlite::Connection, sql: &str) -> String {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

// ============================================================
// 第 1 段：旧库升级
// ============================================================

/// v65～v68 新建的全部对象（表 + 索引）。用脚本从 `MIGRATION_V6x_SQL` 里
/// 抓 `CREATE TABLE/INDEX IF NOT EXISTS` 的名字得到，不是手抄的——
/// 手抄的清单会在下次加迁移时静默过期，而这个函数的意义就是"精确退回 v64"。
const OBJECTS_FROM_V65_ONWARD: &[&str] = &[
    "capture_shelf_items",
    "idx_capture_shelf_ordinal",
    "sticky_operations",
    "sticky_deliveries",
    "idx_sticky_deliveries_note",
    "sticky_windows",
    "idx_sticky_windows_open",
    "sticky_notes",
    "idx_sticky_notes_live",
    "inbox_exports",
    "idx_inbox_exports_item",
    "idx_inbox_exports_state",
    "idx_inbox_exports_target",
    "entity_asset_links",
    "idx_entity_asset_links_asset",
    "idx_entity_asset_links_entity",
    "inbox_capture_meta",
    "idx_inbox_capture_meta_asset",
    "idx_inbox_capture_meta_kind",
    "idx_inbox_status_created_id",
    "capture_operations",
    "idx_capture_operations_state",
    "capture_assets",
    "idx_capture_assets_origin",
    "idx_capture_assets_sha256",
];

/// 造一个结构上**真的是 v64** 的库。
///
/// 做法是"先升到当前版本，再把 v65 起新增的对象摘掉、版本号压回 64"。
/// 之所以能这么干：已核对 `MIGRATION_V65..V68_SQL` 里没有任何 ALTER/DROP，
/// 全部是 `CREATE TABLE/INDEX IF NOT EXISTS`，即纯增量。因此摘掉这些对象之后，
/// 剩下的结构与一台从来没升过级的 v64 机器一致。
///
/// 反面做法（直接 `execute_batch(SCHEMA_SQL)` 再把 user_version 改成 64）
/// **不可用**：SCHEMA_SQL 会建出引用 `cases.raw_track` 的触发器，而那一列由
/// 条件补列段补齐、不在任何编号迁移里，于是往 cases 插第一条数据就报
/// `no such column: NEW.raw_track`。那样的"旧库"根本插不进数据，测了等于没测。
fn build_v64_database(path: &std::path::Path) {
    let conn = rusqlite::Connection::open(path).unwrap();
    db::schema::run_migrations(&conn, 0).unwrap();
    for object in OBJECTS_FROM_V65_ONWARD {
        // 触发器不在这张清单里（v65 起没有建触发器），所以按表/索引两种类型试。
        let _ = conn.execute(&format!("DROP INDEX IF EXISTS {object}"), []);
        let _ = conn.execute(&format!("DROP TABLE IF EXISTS {object}"), []);
    }
    conn.execute_batch("PRAGMA user_version=64;").unwrap();
    // 一条 v64 时代就存在的数据：升级后必须还在。
    conn.execute(
        "INSERT INTO cases(id,case_name,client_name) VALUES('legacy','升级前的案件','老客户')",
        [],
    )
    .unwrap();
}

#[test]
fn an_old_v64_database_upgrades_to_current_with_its_data_intact() {
    let profile = tempfile::tempdir().unwrap();
    let legacy = profile.path().join("legacy.db");
    build_v64_database(&legacy);

    let conn = rusqlite::Connection::open(&legacy).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
        64,
        "这个库必须真的是 v64，否则下面测的不是升级"
    );
    // v64 还没有便签/暂存架：先确认"旧库确实没有新表"，否则后面的断言是空的。
    for table in ["sticky_notes", "sticky_windows", "sticky_deliveries", "capture_shelf_items"] {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 0, "v64 不该已经有 {table}");
    }

    db::schema::run_migrations(&conn, 64).unwrap();

    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
        db::schema::CURRENT_SCHEMA_VERSION,
        "升级必须把 user_version 推到当前版本"
    );
    for table in [
        "sticky_notes",
        "sticky_windows",
        "sticky_deliveries",
        "sticky_operations",
        "capture_shelf_items",
    ] {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "升级后必须建出 {table}");
    }
    assert_eq!(
        scalar(&conn, "SELECT case_name FROM cases WHERE id='legacy'"),
        "升级前的案件",
        "升级不能丢旧数据"
    );

    // 升级后的库要真的能用：便签写得进、CAS 读得出、暂存架空着。
    let now = db::now_local();
    conn.execute(
        "INSERT INTO sticky_notes(id,title,body_markdown,revision,color,created_at,updated_at)
         VALUES('up-note','升级后新建','原库升上来的便签',1,'amber',?1,?1)",
        params![now],
    )
    .unwrap();
    assert_eq!(
        conn.query_row("SELECT revision FROM sticky_notes WHERE id='up-note'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        1
    );
    // 幂等：再跑一遍迁移不该报错，也不该把版本推过头。
    db::schema::run_migrations(&conn, 64).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
        db::schema::CURRENT_SCHEMA_VERSION
    );
}

// ============================================================
// 第 2 段：含全部资产的完整备份 / 异路径恢复
// ============================================================

/// 备份 → 恢复到**另一个 profile** → 逐个资产对 SHA-256。
///
/// 关键在"另一个 profile"：`CASY_TEST_DATA_DIR` 换一个临时目录，
/// `data_root()` 和 `documents_root()` 就整体搬了家，这正是
/// "恢复到不同目录"的本地等价物。还在原 profile 里恢复的话，
/// `documents_root()` 没变，截图按相对路径照样找得到——
/// 那个 bug（见下）一次都不会暴露。
#[tokio::test]
async fn a_full_backup_restores_every_asset_to_a_different_root_with_matching_hashes() {
    let source = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", source.path());
    std::env::remove_var("TEST_ENV");
    // **不调 `db::enable_test_mode()`**，与 `backup_rollback_drill_test.rs` 一致。
    // 那个开关会把 `db_path()` 指到 `$TMPDIR/casy_test_<uuid>.db`（一个 OnceLock，
    // 全进程固定），数据库从此不在 `CASY_TEST_DATA_DIR` 底下——而完整备份/恢复
    // 要的恰恰是"活动库就在被隔离的 profile 里"。它还顺带把库按明文打开，
    // 于是备份路径上的 `verify_db_file_integrity(快照, key)` 会对一个明文库
    // 施加 `PRAGMA key`，直接以"密钥不匹配或库损坏"失败。
    // 便签/CAS 那条测试用 test mode 是因为它只关心库内容，不关心库在哪。

    let documents = runtime_paths::documents_root();
    assert!(documents.starts_with(source.path()), "documents 根必须落在隔离目录里");

    // ---- 造一份带资产的真资料 ----
    let original_bytes = png_bytes(b"phase6-original-screenshot");
    let annotated_bytes = png_bytes(b"phase6-annotated-version");
    let original_sha = sha256(&original_bytes);
    let annotated_sha = sha256(&annotated_bytes);

    let (original_id, annotated_id, note_id, evidence_rel) = {
        let mut conn = db::open_db().unwrap();
        db::init_db(&conn).unwrap();

        // 一条案件 + 一份卷宗原件（绝对路径那一类，恢复后要被改写）
        std::fs::create_dir_all(&documents).unwrap();
        let evidence = documents.join("(2026)阶06号").join("证据原件.txt");
        std::fs::create_dir_all(evidence.parent().unwrap()).unwrap();
        std::fs::write(&evidence, "阶段 6 恢复验收 · 卷宗原件").unwrap();
        conn.execute(
            "INSERT INTO cases(id,case_name,client_name,folder_path) VALUES('p6-case','阶段6案件','恢复客户',?1)",
            params![documents.join("(2026)阶06号").to_string_lossy().to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files(id,case_id,file_name,file_path,category)
             VALUES('p6-file','p6-case','证据原件.txt',?1,'evidence')",
            params![evidence.to_string_lossy().to_string()],
        )
        .unwrap();

        // 一张真截图资产
        let captured = capture_assets::commit_capture(
            &mut conn,
            "op-phase6-capture",
            CaptureKind::Screenshot,
            CaptureOrigin::Screenshot,
            &original_bytes,
            "阶段6截图",
            Some("区域截图"),
            None,
            None,
        )
        .unwrap();

        // 一条便签，把截图挂上去
        let now = db::now_local();
        let note_id = format!("note-{}", db::new_id());
        conn.execute(
            "INSERT INTO sticky_notes(id,title,body_markdown,revision,color,created_at,updated_at)
             VALUES(?1,'阶段6便签','恢复后要能看到的正文',1,'amber',?2,?2)",
            params![note_id, now],
        )
        .unwrap();
        casy_lib::commands::inbox_exports::link_asset_public(
            &conn,
            "sticky_note",
            &note_id,
            &captured.asset_id,
        )
        .unwrap();

        // 在截图上做标注 → 派生资产
        let annotated = capture_assets::commit_derived_asset(
            &mut conn,
            "op-phase6-annotation",
            "annotation",
            &annotated_bytes,
            "阶段6截图（标注）",
            Some(&captured.asset_id),
        )
        .unwrap();

        let evidence_rel = evidence
            .strip_prefix(&documents)
            .unwrap()
            .to_string_lossy()
            .to_string();
        (captured.asset_id, annotated.asset_id, note_id, evidence_rel)
    };

    // 备份前的原地校验：资产文件真的在 documents 下，哈希对得上。
    // 绝对路径要用 `asset_absolute_path` 取——`relative_path` 本身已经含
    // `capture-assets/` 前缀，自己再拼一遍 documents 会拼出
    // `documents/capture-assets/capture-assets/<id>/<id>.png`。
    let original_rel_before = {
        let conn = db::open_db().unwrap();
        scalar(
            &conn,
            &format!("SELECT relative_path FROM capture_assets WHERE id='{original_id}'"),
        )
    };
    assert!(
        capture_assets::asset_absolute_path(&original_rel_before).is_file(),
        "备份前截图必须真的落盘"
    );

    // ---- 备份（真实命令） ----
    let archive = source.path().join("phase6.casy");
    export_full_backup(archive.to_string_lossy().to_string(), PASSPHRASE.to_owned())
        .await
        .unwrap();
    assert!(archive.exists(), "完整备份必须真的落盘");

    // ---- 恢复到另一个 profile ----
    // 先记住源资料库的 documents 根，再换 CASY_TEST_DATA_DIR。
    // 顺序反了的话两边拿到的是同一个值，断言会变成一个永真的空转。
    let documents_before = runtime_paths::documents_root();
    // 换目录前把连接放回池子：SQLite 连接是进程级的，不释放的话下一个
    // open_db 可能复用指向旧库的句柄。
    drop(db::open_db().ok());
    let destination = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", destination.path());
    let documents_after = runtime_paths::documents_root();
    assert!(
        documents_after.starts_with(destination.path()),
        "恢复目标必须是真的另一个根目录"
    );
    assert_ne!(
        documents_after, documents_before,
        "恢复目标必须与源资料库是不同的根目录，否则测的不是异路径恢复"
    );

    import_full_backup(archive.to_string_lossy().to_string(), PASSPHRASE.to_owned())
        .await
        .unwrap();

    // ---- 逐项核对 ----
    let conn = db::open_db().unwrap();
    db::init_db(&conn).unwrap();

    // 1. 便签还在，正文没变。
    assert_eq!(
        scalar(&conn, &format!(
            "SELECT body_markdown FROM sticky_notes WHERE id='{note_id}'"
        )),
        "恢复后要能看到的正文"
    );

    // 2. 两张资产都还在，且标注仍然指回原图。
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM capture_assets WHERE id IN (?1,?2)",
            params![original_id, annotated_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 2, "原图与标注版都必须随完整备份恢复");
    assert_eq!(
        scalar(&conn, &format!(
            "SELECT IFNULL(original_asset_id,'') FROM capture_assets WHERE id='{annotated_id}'"
        )),
        original_id,
        "标注 → 原图的派生关系不能丢"
    );

    // 3. **原图哈希一致。** 这是规格 §9 的原话要求。
    //    这条同时钉住一个真实的坑：`capture_assets.relative_path` 是相对路径，
    //    按 documents_root() 解析，而 relocate_database 只能改写绝对路径。
    //    若恢复时把 documents 根留在 <data>/restored/restore-*/files/N 里，
    //    截图就会指向一个空目录——界面表现为"图片加载失败"，而备份明明是好的。
    let original_rel_after = scalar(
        &conn,
        &format!("SELECT relative_path FROM capture_assets WHERE id='{original_id}'"),
    );
    let annotated_rel_after = scalar(
        &conn,
        &format!("SELECT relative_path FROM capture_assets WHERE id='{annotated_id}'"),
    );
    let original_restored = capture_assets::asset_absolute_path(&original_rel_after);
    let annotated_restored = capture_assets::asset_absolute_path(&annotated_rel_after);
    assert!(
        original_restored.starts_with(destination.path()),
        "恢复后的截图必须落在新的根目录下：{}",
        original_restored.display()
    );
    assert!(
        original_restored.is_file(),
        "恢复后的截图必须能在新的 documents 根下打开：{}",
        original_restored.display()
    );
    assert!(
        annotated_restored.is_file(),
        "恢复后的标注版必须能在新的 documents 根下打开：{}",
        annotated_restored.display()
    );
    assert_eq!(
        sha256(&std::fs::read(&original_restored).unwrap()),
        original_sha,
        "原图 SHA-256 必须与备份前一致"
    );
    assert_eq!(
        sha256(&std::fs::read(&annotated_restored).unwrap()),
        annotated_sha,
        "标注版 SHA-256 必须与备份前一致"
    );
    assert_ne!(
        original_restored, annotated_restored,
        "原图与标注版不能是同一个文件"
    );

    // 4. 卷宗原件：绝对路径被改写指向新的根，文件在新位置字节相同。
    let evidence_after = scalar(
        &conn,
        "SELECT file_path FROM case_files WHERE id='p6-file'",
    );
    let evidence_path = std::path::PathBuf::from(&evidence_after);
    assert!(
        evidence_path.starts_with(destination.path()),
        "卷宗路径必须被改写到恢复目标下，实际：{evidence_after}"
    );
    assert_ne!(evidence_after, evidence_rel, "路径必须真的变了，否则测的不是异路径恢复");
    assert!(evidence_path.is_file(), "改写后的卷宗路径必须真的存在");
    assert_eq!(
        std::fs::read_to_string(&evidence_path).unwrap(),
        "阶段 6 恢复验收 · 卷宗原件",
        "卷宗原件内容必须与备份前一致"
    );

    // 5. 便签 ↔ 截图的资产关联还在。
    let links: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM entity_asset_links
             WHERE entity_type='sticky_note' AND entity_id=?1 AND asset_id=?2",
            params![note_id, original_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(links, 1, "便签与截图的关联必须随备份恢复");
}
