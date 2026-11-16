//! 备份 → 恢复 → 失败回滚演练（P1：回滚误报）
//!
//! 全程跑在 `CASY_TEST_DATA_DIR` 指向的一次性目录里：`data_root()/casy.db` 就是
//! 活动库，`data_root()/restored/` 是解包目录，`backups_dir()` 也在 data_root 下。
//! **不设这个变量，这轮演练会写到用户真实的
//! `~/Library/Application Support/Casy/`**（`runtime_paths::data_root()` 只认
//! `--profile-dir` 参数或这个环境变量，`db::enable_test_mode()` 不隔离它）。
//!
//! 演练分两段，中间故意注入两层故障：
//!
//! - 第一段走**真实的两个 Tauri 命令**（`export_full_backup` → `import_full_backup`），
//!   证明备份/恢复在隔离资料库里真的能跑通，并留下解包目录和保护档案。
//! - 第二段注入"换进来的数据库读不了"（自检那一步存在的理由就是这个），
//!   再注入"恢复前的副本也取不回来"，然后断言现场一件不少、报错不说谎。
//!
//! 第二段是重放命令自己的步骤而不是再调一次命令：命令里的自检失败需要磁盘在
//! `fs::copy` 之后、`verify_db_file_integrity` 之前把文件写坏，从外部没有
//! 确定的注入点。重放的顺序与 `import_full_backup` 逐行对应（见下面的注释），
//! 被测的判定逻辑（`rollback_to_previous` / `abort_after_failed_self_check`）
//! 就是命令本身在用的那两个函数。
//!
//! 两个场景必须留在同一个 `#[tokio::test]` 里：它们都要写
//! `CASY_TEST_DATA_DIR`，而环境变量是进程级的，拆成两个测试会互相覆盖。

use casy_lib::commands::backup::{backups_dir, verify_db_file_integrity};
use casy_lib::commands::portable_backup::{
    abort_after_failed_self_check, export_full_backup, import_full_backup, prepare_restore,
    rollback_to_previous, write_archive,
};
use age::secrecy::SecretString;
use casy_lib::db;
use rusqlite::Connection;

const PASSPHRASE: &str = "drill-passphrase-123";

fn passphrase() -> SecretString {
    SecretString::from(PASSPHRASE.to_owned())
}

#[tokio::test]
async fn backup_restore_and_a_failed_rollback_in_an_isolated_profile() {
    let profile = tempfile::tempdir().unwrap();
    std::env::set_var("CASY_TEST_DATA_DIR", profile.path());
    std::env::remove_var("TEST_ENV");

    // ── 0. 造一个活动库，塞一条能在恢复后认出来的数据 ──────────────────────
    {
        let conn = db::open_db().unwrap();
        db::init_db(&conn).unwrap();
        conn.execute(
            "INSERT INTO cases(id,case_name,client_name) VALUES('drill','恢复前的案件','演练客户')",
            [],
        )
        .unwrap();
    }
    let key = db::get_or_create_encryption_key().unwrap();
    let live = db::get_db_path();
    assert!(live.starts_with(profile.path()), "活动库必须落在隔离目录里");

    // ── 1. 备份：真实命令 ─────────────────────────────────────────────────
    let archive = profile.path().join("drill.casy");
    export_full_backup(
        archive.to_string_lossy().to_string(),
        PASSPHRASE.to_owned(),
    )
    .await
    .unwrap();
    assert!(archive.exists(), "备份必须真的落盘");
    assert!(
        std::fs::read(&archive)
            .unwrap()
            .starts_with(b"age-encryption.org/v1"),
        "备份必须是 age 密文，不能是明文库"
    );

    // ── 2. 恢复：真实命令。解包目录由命令自己 keep 住 ─────────────────────
    import_full_backup(archive.to_string_lossy().to_string(), PASSPHRASE.to_owned())
        .await
        .unwrap();
    let restored_root = profile.path().join("restored");
    let staging = std::fs::read_dir(&restored_root)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().starts_with("restore-"))
                .unwrap_or(false)
        })
        .expect("换库成功后解包目录必须被保留");
    assert!(
        staging.join("database.db").exists(),
        "解包目录里要有换库用的那份库"
    );

    // ── 3. 再来一轮，这次手动重放命令的步骤，好注入故障 ───────────────────
    //
    // 与 `import_full_backup` 逐行对应：
    //   write_archive(..., protection)   → 恢复前的保护档案
    //   prepare_restore(...)             → 解包 + rekey + 自检
    //   copy(restored → next)            → 先落盘
    //   rename(live → previous)          → 旧库让位
    //   rename(next → live)              → 新库上台
    //   verify_db_file_integrity(live)   → 覆盖后自检 ← 故障注入在这之后
    let backups = backups_dir();
    std::fs::create_dir_all(&backups).unwrap();
    let protection = backups.join("pre-restore-drill.casy");
    {
        let conn = db::open_db().unwrap();
        write_archive(&conn, &key, Vec::new(), &protection, passphrase()).unwrap();
    }
    assert!(protection.exists(), "保护档案必须先写好");

    let second_staging = restored_root.join("restore-drill-fault");
    std::fs::create_dir_all(&second_staging).unwrap();
    let restored = prepare_restore(&archive, passphrase(), &second_staging, &key).unwrap();
    // 解包出来的资料要能在断言里认出来：它必须是这份档案解出来的东西
    assert!(second_staging.join("database.db").exists());

    let next = live.with_extension("restore-next");
    let previous = live.with_extension("restore-previous");
    std::fs::copy(&restored, &next).unwrap();
    if previous.exists() {
        std::fs::remove_file(&previous).unwrap();
    }
    std::fs::rename(&live, &previous).unwrap();
    std::fs::rename(&next, &live).unwrap();

    // ── 4. 故障一：换进来的数据库读不了 ──────────────────────────────────
    // 这就是自检那一步存在的理由：文件在磁盘上，但解不开/损坏。
    std::fs::write(&live, b"corrupted database, not even a SQLite header").unwrap();
    let cause = verify_db_file_integrity(&live, &key)
        .expect_err("坏库必须过不了自检，否则这一轮演练没有意义");
    assert!(cause.to_string().contains("解密") || cause.to_string().contains("损坏"));

    // ── 5. 故障二：恢复前的副本也取不回来 ─────────────────────────────────
    // 用"恢复前的副本是个目录"复现"目标被别的进程占用 / 权限被改"那类
    // 复制失败。`fs::copy(dir, file)` 稳定返回 Err，不需要 mock。
    std::fs::remove_file(&previous).unwrap();
    std::fs::create_dir_all(&previous).unwrap();

    let error =
        abort_after_failed_self_check(&live, &previous, &second_staging, &protection, &key, &cause);
    let text = error.to_string();

    // 报错必须说真话：回滚没成，而且绝不能提示"已自动回滚"
    assert!(text.contains("回滚也未成功"), "必须说回滚没成：{text}");
    assert!(
        !text.contains("已自动回滚"),
        "回滚失败时绝不能提示已自动回滚：{text}"
    );
    assert!(text.contains("复制回活动位置失败"), "要带上回滚失败的缘由：{text}");

    // 现场一件不少：本次解包的资料、恢复前的库副本、保护档案
    assert!(
        second_staging.join("database.db").exists(),
        "回滚失败时严禁删除本次解包目录"
    );
    assert!(previous.is_dir(), "恢复前的库副本必须保留");
    assert!(protection.exists(), "保护档案必须保留");
    // 三条路径都要写进错误里，用户才知道去哪儿手工恢复
    assert!(text.contains("restore-drill-fault"), "{text}");
    assert!(text.contains("pre-restore-drill.casy"), "{text}");
    assert!(text.contains("casy.restore-previous"), "{text}");

    // ── 6. 对照：恢复前的副本健康时，回滚真的把活动库换回去了 ────────────
    std::fs::remove_dir_all(&previous).unwrap();
    {
        // 用解包出来的那份当"恢复前状态"：它是同一把 key 的合法库
        std::fs::copy(&restored, &previous).unwrap();
    }
    // 换库残留的伴生文件属于被换掉的库，回滚时必须清掉，否则旧库会重放新库的帧
    std::fs::write(live.with_extension("db-wal"), b"stale frames").unwrap();
    let rollback = rollback_to_previous(&previous, &live, &key);
    assert!(rollback.is_ok(), "健康副本必须回滚成功：{rollback:?}");
    assert!(
        verify_db_file_integrity(&live, &key).is_ok(),
        "回滚后活动库必须真的能解开"
    );
    assert!(
        !live.with_extension("db-wal").exists(),
        "回滚要清掉换库残留的伴生文件，否则旧库会重放新库的帧"
    );
    let conn = Connection::open(&live).unwrap();
    conn.execute_batch(&format!("PRAGMA key = \"x'{key}'\";"))
        .unwrap();
    let cases: i64 = conn
        .query_row("SELECT count(*) FROM cases", [], |row| row.get(0))
        .unwrap();
    assert_eq!(cases, 1, "回滚后数据就是恢复前那一份");
}
