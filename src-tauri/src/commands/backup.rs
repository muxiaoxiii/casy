//! 数据备份与恢复（R-5 · 本地优先的"不丢数据"承诺）
//!
//! 备份 = `VACUUM INTO` 一致性快照（SQLCipher 加密随库保持）到
//! `<data>/Casy/backups/casy-backup-<时间戳>.db`
//!
//! 恢复 = 独占维护模式锁 + 预检备份完整性 + 自动 pre-restore 快照 + 覆盖后自愈校验

use super::run_blocking;
use crate::db;
use anyhow::{anyhow, Result};
use rusqlite::Connection;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BackupFile {
    pub filename: String,
    pub size_bytes: u64,
    pub modified_at: String,
    pub sha256: Option<String>,
    pub verified: bool,
}

pub fn backups_dir() -> PathBuf {
    db::get_db_path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("backups")
}

/// 计算文件的 SHA-256 校验和
pub fn calculate_file_sha256(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 验证 SQLite / SQLCipher 数据库文件完整性与解密可用性
pub fn verify_db_file_integrity(path: &Path, key: &str) -> Result<()> {
    if !path.exists() {
        return Err(anyhow!("数据库文件不存在: {:?}", path));
    }

    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(anyhow!("数据库密钥格式无效"));
    }
    conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key))?;
    conn.execute_batch("PRAGMA busy_timeout=5000;")?;

    // 1. 测试解密：查询 sqlite_master
    let table_count: Result<i64, _> =
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0));

    if table_count.is_err() {
        return Err(anyhow!("SQLCipher 密钥不匹配或库损坏，无法解密"));
    }

    // 2. 快速完整性校验
    let check_res: String = conn
        .query_row("PRAGMA quick_check;", [], |r| r.get(0))
        .map_err(|e| anyhow!("PRAGMA quick_check 执行失败: {e}"))?;

    if check_res != "ok" {
        return Err(anyhow!("数据库完整性检查未通过: {check_res}"));
    }

    Ok(())
}

/// 创建全量加密快照备份
#[tauri::command]
pub async fn create_backup() -> Result<BackupFile, String> {
    crate::processing::tracked("backup","创建并校验数据库备份",async {
    run_blocking(move || {
        let dir = backups_dir();
        std::fs::create_dir_all(&dir).map_err(|e| anyhow!("创建备份目录失败: {e}"))?;
        let ts = format!("{}-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), uuid::Uuid::new_v4());
        let dest = dir.join(format!("casy-backup-{ts}.db"));

        let key = db::get_or_create_encryption_key()?;

        db::with_conn(|conn| {
            // VACUUM INTO：生成事务一致的快照（含加密），不阻塞后续写入
            conn.execute(
                "VACUUM INTO ?1",
                rusqlite::params![dest.to_string_lossy().as_ref()],
            )
            .map_err(|e| anyhow!("备份执行失败: {e}"))?;
            Ok(())
        })?;

        // 备份落盘后立即执行解密与完整性校验（P1-4）
        if let Err(e) = verify_db_file_integrity(&dest, &key) {
            let _ = std::fs::remove_file(&dest);
            return Err(anyhow!("备份生成后自检失败，已自动销毁损坏文件: {e}"));
        }

        let checksum = calculate_file_sha256(&dest).ok();
        let meta = std::fs::metadata(&dest).map_err(|e| anyhow!("{e}"))?;

        Ok(BackupFile {
            filename: dest
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
            size_bytes: meta.len(),
            modified_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            sha256: checksum,
            verified: true,
        })
    })
    .await

    }).await
}

/// 列出所有备份文件
#[tauri::command]
pub async fn list_backups() -> Result<Vec<BackupFile>, String> {
    run_blocking(move || {
        let dir = backups_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out: Vec<BackupFile> = std::fs::read_dir(&dir)
            .map_err(|e| anyhow!("{e}"))?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                if (!name.starts_with("casy-backup-") && !name.starts_with("pre-restore-") && !name.starts_with("pre-migration-"))
                    || !name.ends_with(".db")
                {
                    return None;
                }
                let meta = entry.metadata().ok()?;
                let modified = meta
                    .modified()
                    .ok()
                    .map(chrono::DateTime::<chrono::Local>::from)
                    .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_default();
                Some(BackupFile {
                    filename: name,
                    size_bytes: meta.len(),
                    modified_at: modified,
                    sha256: None, // 列表展示时按需轻量获取
                    verified: false,
                })
            })
            .collect();
        out.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
        Ok(out)
    })
    .await
}

/// 显式校验某个备份文件的完整性与解密性
#[tauri::command]
pub async fn verify_backup_integrity(filename: String) -> Result<bool, String> {
    run_blocking(move || {
        validate_backup_filename(&filename)?;
        let bdir = backups_dir();
        let src = bdir.join(&filename);
        let key = db::get_or_create_encryption_key()?;
        verify_db_file_integrity(&src, &key)?;
        Ok(true)
    })
    .await
}

/// 严格备份文件名校验（防路径穿越与非法注入）
pub fn validate_backup_filename(filename: &str) -> Result<()> {
    let stem = if let Some(s) = filename.strip_prefix("casy-backup-") {
        s.strip_suffix(".db")
    } else if let Some(s) = filename.strip_prefix("pre-restore-") {
        s.strip_suffix(".db")
    } else if let Some(s) = filename.strip_prefix("pre-migration-") {
        s.strip_suffix(".db")
    } else {
        None
    };

    let stem = match stem {
        Some(s) if !s.is_empty() => s,
        _ => {
            return Err(anyhow!(
                "非法备份文件名: 必须以 casy-backup-、pre-restore- 或 pre-migration- 开头并以 .db 结尾，且时间戳不可为空"
            ))
        }
    };

    if filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
        || filename.contains('[')
        || filename.contains(']')
        || filename.contains('\0')
    {
        return Err(anyhow!("非法备份文件名: 包含非法字符或路径遍历特征"));
    }

    // 仅允许字母、数字、短横线与下划线
    if !stem
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(anyhow!("非法备份文件名: 包含未允许的字符"));
    }

    Ok(())
}

/// 删掉活动库的 WAL / SHM 伴生文件。
///
/// 换库只 rename 了主文件，`casy.db-wal` / `casy.db-shm` 原封不动留在原处。
/// 它们属于**被换掉的旧库**：旧库已提交的内容在第 4 步的 pre-restore 快照里
/// （`VACUUM INTO` 含 WAL 内容），删掉不丢数据；但留着就会让新库去重放旧库的
/// 帧——表现为"恢复完打开是坏库"，或者更糟的静默错数据。
/// 调用点持有维护锁，进程内连接此时已全部关闭，删除是安全的。
pub(crate) fn remove_db_sidecars(db_path: &Path) {
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = db_path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let sidecar = PathBuf::from(sidecar);
        if sidecar.exists() {
            if let Err(error) = std::fs::remove_file(&sidecar) {
                log::warn!("删除数据库伴生文件 {} 失败: {error}", sidecar.display());
            }
        }
    }
}

/// 恢复备份：独占维护模式 + 完整性前置校验 + pre-restore 快照 + 失败自愈回滚
#[tauri::command]
pub async fn restore_backup(filename: String) -> Result<bool, String> {
    run_blocking(move || {
        // 1. 严格防路径穿越校验
        validate_backup_filename(&filename)?;

        let bdir = backups_dir();
        let src = bdir.join(&filename);
        if !src.exists() {
            return Err(anyhow!("备份文件不存在: {}", filename));
        }

        // 验证规范化路径在 backups_dir 内
        let can_src = src
            .canonicalize()
            .map_err(|e| anyhow!("备份源路径校验失败: {e}"))?;
        let can_dir = bdir
            .canonicalize()
            .map_err(|e| anyhow!("备份目录校验失败: {e}"))?;
        if !can_src.starts_with(&can_dir) {
            return Err(anyhow!("备份路径非法越界"));
        }

        let key = db::get_or_create_encryption_key()?;

        // 2. 恢复前置校验：在动活动库前，先对源备份做解密与完整性检验
        verify_db_file_integrity(&can_src, &key)
            .map_err(|e| anyhow!("目标备份文件损坏或密码不匹配，已中止恢复: {e}"))?;

        // 3. 申请系统独占维护锁（阻止所有并发 IPC 读写并释放共享连接文件句柄）
        let _guard = db::enter_maintenance()?;

        let live = db::get_db_path();
        let conn = db::open_db_encrypted()?;
        // 必须确认 checkpoint 真的完成。rusqlite 的 `execute_batch` 对
        // `PRAGMA wal_checkpoint` 这种会返回行的语句只 step 一次就把结果扔掉
        // （lib.rs:555，`extra_check` feature 没开），于是 busy=1 —— 有别的
        // 进程（第二个 Casy、外部数据库工具）持着读锁、一帧都没搬过来 ——
        // 也照样返回 Ok。旧库的帧随后跟着新库被重放。
        let checkpoint: (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(|e| anyhow!("恢复前写入检查点失败: {e}"))?;
        if checkpoint.0 != 0 {
            return Err(anyhow!(
                "数据库正被其他程序占用（检查点未完成），已中止恢复；请关闭其他数据库工具后重试"
            ));
        }

        // 4. 恢复前自保快照：pre-restore-<ts>.db
        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let pre_restore_path = bdir.join(format!("pre-restore-{ts}.db"));
        if live.exists() {
            conn.execute("VACUUM INTO ?1", [pre_restore_path.to_string_lossy().as_ref()])?;
        }
        drop(conn);

        // 5. 覆盖活动数据库文件
        let next = live.with_extension("restore-next");
        let previous = live.with_extension("restore-previous");
        std::fs::copy(&can_src, &next)?;
        std::fs::OpenOptions::new().write(true).open(&next)?.sync_all()?;
        if previous.exists() { std::fs::remove_file(&previous)?; }
        std::fs::rename(&live, &previous)?;
        if let Err(error) = std::fs::rename(&next, &live) {
            std::fs::rename(&previous, &live)?;
            return Err(error.into());
        }
        // 5b. 清掉旧库留下的伴生文件。回滚路径（上面那个 rename 失败）不能删：
        // 那时 live 又变回旧库，它的伴生文件正是对的。
        remove_db_sidecars(&live);

        // 6. 覆盖后活动库一致性再确认
        if let Err(e) = verify_db_file_integrity(&live, &key) {
            log::error!("恢复后活动库自检未通过: {e:#}");
            // 回滚本身也可能失败。原来是 `let _ = std::fs::copy(...)` 之后
            // 无条件报"已自动回滚至恢复前状态"：复制失败时用户在坏库上继续用，
            // 而唯一的修复材料（pre-restore 快照）刚刚被一句假话掩盖了。
            // 与 import_full_backup 共用同一套"回滚必须验过才算回滚"的判定。
            return Err(
                super::portable_backup::rollback_to_previous(&pre_restore_path, &live, &key)
                    .map(|()| anyhow!("恢复后数据库自检失败，已自动回滚至恢复前状态: {e:#}"))
                    .unwrap_or_else(|rollback| {
                        log::error!("回滚未成功，保留 pre-restore 快照: {rollback:#}");
                        anyhow!(
                            "恢复后数据库自检失败（{e:#}），自动回滚也未成功（{rollback:#}）。\
                             恢复前的数据库快照保留在 {pre_restore_path:?}，请先手动恢复再重启应用。"
                        )
                    }),
            );
        }

        log::info!("Database restore completed successfully from {}", filename);
        Ok(true) // UI 提示重启生效
    })
    .await
}

#[cfg(test)]
mod restore_safety_tests {
    use super::*;

    /// 换库只 rename 主文件，伴生文件原封不动。留着旧库的 -wal/-shm 会让新库
    /// 重放旧库的帧（表现为"恢复完打开是坏库"或静默错数据），所以必须删，
    /// 且只删这两个后缀、不碰别的文件。
    #[test]
    fn only_the_wal_and_shm_sidecars_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("casy.db");
        std::fs::write(&live, b"db").unwrap();
        std::fs::write(dir.path().join("casy.db-wal"), b"stale frames").unwrap();
        std::fs::write(dir.path().join("casy.db-shm"), b"stale index").unwrap();
        std::fs::write(dir.path().join("casy.db.key"), b"key").unwrap();
        std::fs::write(dir.path().join("casy-backup-x.db"), b"backup").unwrap();

        remove_db_sidecars(&live);

        assert!(live.exists(), "主库文件不能被删");
        assert!(!dir.path().join("casy.db-wal").exists());
        assert!(!dir.path().join("casy.db-shm").exists());
        assert!(dir.path().join("casy.db.key").exists(), "密钥文件不能被删");
        assert!(dir.path().join("casy-backup-x.db").exists(), "别的备份不能被删");
    }

    /// 没有伴生文件时调用必须是空操作（恢复一个从未写过 WAL 的库）。
    #[test]
    fn removing_sidecars_is_a_noop_when_they_do_not_exist() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("casy.db");
        std::fs::write(&live, b"db").unwrap();
        remove_db_sidecars(&live);
        assert!(live.exists());
    }

    /// `PRAGMA wal_checkpoint` 的 busy 标志必须读得出来。
    ///
    /// 原来用 `execute_batch` 跑这条 PRAGMA：rusqlite 的 execute_batch 对返回
    /// 行的语句只 step 一次就把结果扔掉（`extra_check` feature 没开），于是
    /// busy=1（有读者持锁、一帧都没搬）也返回 Ok。这条测试钉住"busy 是可观测的"，
    /// 恢复流程靠它区分"检查点完成"和"检查点没完成"。
    #[test]
    fn a_busy_wal_checkpoint_is_observable_rather_than_silently_ok() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("casy.db");
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        writer.execute_batch("PRAGMA busy_timeout=200;").unwrap();
        writer.execute("CREATE TABLE t(a INTEGER)", []).unwrap();
        writer.execute("INSERT INTO t VALUES (1)", []).unwrap();

        // 没人占锁时 busy 必须是 0，且 WAL 被截断
        let free: (i64, i64, i64) = writer
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(free.0, 0, "无并发读者时不该 busy");

        // 持一个显式读事务，再写一帧：TRUNCATE 这会儿必然 busy
        let reader = Connection::open(&path).unwrap();
        reader.execute_batch("PRAGMA busy_timeout=200;").unwrap();
        let held: i64 = reader
            .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
            .unwrap();
        assert_eq!(held, 1);
        reader.execute_batch("BEGIN").unwrap();
        let _held_row: i64 = reader
            .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
            .unwrap();
        writer.execute("INSERT INTO t VALUES (2)", []).unwrap();

        let busy: (i64, i64, i64) = writer
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(busy.0, 1, "有读者持锁时 busy 必须是 1——这正是要中止恢复的那种情况");

        // 对照：同样的并发状态下 execute_batch 照样返回 Ok，而 busy 其实还是 1。
        // 这就是原来那行代码的问题——它区分不出"检查点完成"和"一帧都没搬"。
        reader.execute_batch("ROLLBACK").unwrap();
        writer.execute("INSERT INTO t VALUES (3)", []).unwrap();
        reader.execute_batch("BEGIN").unwrap();
        let _ = reader.query_row("SELECT count(*) FROM t", [], |row| row.get::<_, i64>(0));
        writer.execute("INSERT INTO t VALUES (4)", []).unwrap();
        writer
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("execute_batch 在 busy 时也返回 Ok——原来的写法发现不了");
        let still_busy: (i64, i64, i64) = writer
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(
            still_busy.0, 1,
            "读者还持着锁，所以 busy 仍然是 1；execute_batch 却刚刚返回了 Ok"
        );
        reader.execute_batch("ROLLBACK").unwrap();
    }

    /// 备份文件名校验：三个合法前缀放行，穿越与奇怪字符一律拒绝。
    #[test]
    fn backup_filenames_are_validated_strictly() {
        assert!(validate_backup_filename("casy-backup-20261115-101500-abc.db").is_ok());
        assert!(validate_backup_filename("pre-restore-20261115-101500.db").is_ok());
        assert!(validate_backup_filename("pre-migration-v3-1.db").is_ok());

        assert!(validate_backup_filename("../../etc/passwd").is_err());
        assert!(validate_backup_filename("casy-backup-../x.db").is_err());
        assert!(validate_backup_filename("casy-backup-.db").is_err(), "时间戳不可为空");
        assert!(validate_backup_filename("other-backup-x.db").is_err(), "未知前缀");
        assert!(validate_backup_filename("casy-backup-中文.db").is_err(), "只允许 ASCII 字母数字与 - _");
        assert!(validate_backup_filename("").is_err());
    }

    /// 核心回归：换库之后，**旧库的 WAL 帧不能跟着新库一起活过来**。
    ///
    /// 复现路径（不需要任何真实凭据，纯 SQLite 语义）：
    /// 1. 活动库在 WAL 模式，有 1 行；
    /// 2. `VACUUM INTO` 出快照——**注意它的 header 版本是 1（回滚日志），不是 WAL**；
    /// 3. 活动库继续写 2 行，这些帧只落在 `casy.db-wal` 里；
    /// 4. 换库只 rename 主文件，`-wal` 原封不动留在原处；
    /// 5. 重新打开：**数出来是 3 行，不是 1 行**——旧库那 2 行被重放到了快照上。
    ///
    /// 用户侧后果：恢复一份上周的备份想撤销误操作，而被撤销的改动又回来了，
    /// 而且没有任何报错。实测这条路径（去掉下面的 `remove_db_sidecars` 调用）
    /// 拿到的就是 3。
    #[test]
    fn a_stale_wal_from_the_replaced_database_must_not_be_replayed() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("casy.db");
        let snapshot = dir.path().join("snap.db");

        let writer = Connection::open(&live).unwrap();
        writer.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        writer.execute("CREATE TABLE t(a INTEGER)", []).unwrap();
        writer.execute("INSERT INTO t VALUES (1)", []).unwrap();
        writer
            .execute(&format!("VACUUM INTO '{}'", snapshot.display()), [])
            .unwrap();

        // 快照之后活动库又写了两行：它们只存在于 -wal 里，快照没有。
        writer.execute("INSERT INTO t VALUES (2)", []).unwrap();
        writer.execute("INSERT INTO t VALUES (3)", []).unwrap();
        let wal = {
            let mut name = live.as_os_str().to_os_string();
            name.push("-wal");
            std::path::PathBuf::from(name)
        };
        assert!(
            std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0) > 0,
            "前置条件：旧库的 -wal 必须非空，否则这个测试什么都没测"
        );
        drop(writer);

        // 换库：只动主文件，和 restore_backup / import_full_backup 的步骤 5 一样。
        std::fs::rename(&live, dir.path().join("casy.db.restore-previous")).unwrap();
        std::fs::copy(&snapshot, &live).unwrap();

        remove_db_sidecars(&live);

        let reopened = Connection::open(&live).unwrap();
        // 与 open_db_encrypted 同配置：先 key（这里没加密，跳过）再 journal_mode。
        reopened.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        let rows: i64 = reopened
            .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1, "恢复出来的必须是快照的内容，旧库后来写的行不能回来");
    }
}
