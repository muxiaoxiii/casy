//! 案卷 manifest 导入的规模回归测试（M0 退出条件「11,385 项对账闭合」）。
//!
//! **默认不跑**（`#[ignore]`）：造 11,385 个文件要一分多钟，不该拖慢日常 `cargo test`。
//! 显式运行：
//!
//! ```text
//! cd src-tauri && cargo test --test dossier_manifest_scale -- --ignored --nocapture
//! ```
//!
//! 为什么值得单独立一个文件：这是 M0 唯一一条**规模相关**的退出条件。
//! 单元测试覆盖的是语义（幂等、抽检、对账、移动协调），不覆盖"万级条目下
//! 分批续跑 + 对账基准"这件事——而 D-1 记录的缺陷恰恰只在第 2 批之后才暴露
//! （拿游标窗口当对账基准，把上一批全部误报成"库内多余"）。没有这条规模用例，
//! 将来一次重构就能悄悄把它带回来。

use casy_lib::db::schema::run_migrations;
use casy_lib::dossier::inventory::{
    import_manifest, scan_root, DossierScanMode, DossierScanOptions,
};
use casy_lib::dossier::roots::register_root;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// 浦项总库的真实条目数（实施计划 §14.1 / 设计文档 §12.1）。
const TOTAL: usize = 11_385;

fn conn() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    run_migrations(&conn, 0).unwrap();
    conn
}

fn sha256_of(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, (SystemTime, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let mut out = BTreeMap::new();
    fn visit(dir: &Path, out: &mut BTreeMap<PathBuf, (SystemTime, u64, u64)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = std::fs::symlink_metadata(&path) else { continue };
            out.insert(
                path.clone(),
                (
                    metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    metadata.len(),
                    metadata.ino(),
                ),
            );
            if metadata.is_dir() {
                visit(&path, out);
            }
        }
    }
    let metadata = std::fs::symlink_metadata(root).unwrap();
    out.insert(
        root.to_path_buf(),
        (
            metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            metadata.len(),
            metadata.ino(),
        ),
    );
    visit(root, &mut out);
    out
}

/// M0 硬退出条件：不得对来源根产生任何写入。比对 mtime / size / inode / 条目数。
fn assert_no_writes(before: &BTreeMap<PathBuf, (SystemTime, u64, u64)>, root: &Path) {
    let after = snapshot_tree(root);
    assert_eq!(before.len(), after.len(), "条目数量变化（有新增或删除）");
    for (path, state) in before {
        let now = after.get(path).unwrap_or_else(|| panic!("条目消失: {}", path.display()));
        assert_eq!(state.0, now.0, "mtime 被改动: {}", path.display());
        assert_eq!(state.1, now.1, "size 被改动: {}", path.display());
        assert_eq!(state.2, now.2, "inode 被改动: {}", path.display());
    }
}

fn scalar(conn: &Connection, sql: &str, root_id: &str) -> i64 {
    conn.query_row(sql, rusqlite::params![root_id], |row| row.get(0)).unwrap()
}

#[test]
#[ignore = "造 11,385 个文件需一分多钟；日常 cargo test 不跑，见文件头说明"]
fn eleven_thousand_three_hundred_eighty_five_items_reconcile_closed() {
    let dir = tempfile::tempdir().unwrap();
    let root_path = dir.path();

    // 40 个案目录 × 每目录 285 份、分散在 10 个子目录，共 11,385 个文件。
    // 目录名带中文与前导零，与真实案卷的形态一致。
    let mut contents: Vec<(String, Vec<u8>)> = Vec::with_capacity(TOTAL);
    for case in 0..40 {
        for i in 0..285usize {
            if contents.len() == TOTAL {
                break;
            }
            let index = contents.len();
            let relative = format!("甲方案卷{case:02}/子目录{}/材料{index:05}.pdf", i % 10);
            let bytes = format!("content-{index}-{}", "x".repeat(index % 97)).into_bytes();
            contents.push((relative, bytes));
        }
    }
    assert_eq!(contents.len(), TOTAL);

    for (relative, bytes) in &contents {
        let path = root_path.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
    }

    let control = root_path.join(".卷宗控制");
    std::fs::create_dir_all(&control).unwrap();
    let manifest = control.join("manifest.jsonl");
    let mut body = String::new();
    for (relative, bytes) in &contents {
        body.push_str(&format!(
            "{{\"path\":{},\"size\":{},\"sha256\":{}}}\n",
            serde_json::to_string(relative).unwrap(),
            bytes.len(),
            serde_json::to_string(&sha256_of(bytes)).unwrap()
        ));
    }
    std::fs::write(&manifest, &body).unwrap();

    let before = snapshot_tree(root_path);
    let conn = conn();
    let root = register_root(&conn, &root_path.to_string_lossy(), "protected", "readonly").unwrap();

    // ── 分批续跑导入 ─────────────────────────────────────────────────────────
    // 每一批都断言两份对账清单为空。D-1 的缺陷（拿游标窗口当"多余"的基准）
    // 只在第 2 批之后暴露，所以必须真的分批跑，不能一口气导完。
    let mut cursor: Option<String> = None;
    let mut batches = 0usize;
    let mut imported_total = 0usize;
    loop {
        let report =
            import_manifest(&conn, &root.id, &manifest.to_string_lossy(), cursor.clone()).unwrap();
        assert_eq!(report.nas_writes, 0, "分批导入不得产生写入");
        assert!(
            report.missing_in_db.is_empty(),
            "第 {batches} 批缺失: {:?}",
            &report.missing_in_db[..report.missing_in_db.len().min(5)]
        );
        assert!(
            report.extra_in_db.is_empty(),
            "第 {batches} 批多余: {:?}",
            &report.extra_in_db[..report.extra_in_db.len().min(5)]
        );
        imported_total += report.imported;
        batches += 1;
        match report.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert!(batches > 1, "应当分批，实际 {batches} 批（IMPORT_BATCH_SIZE 可能被调大了）");
    assert_eq!(imported_total, TOTAL, "分批导入总数不符");

    // ── 最终不带游标的全量导入：对账必须闭合 ─────────────────────────────────
    let final_report = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
    assert_eq!(final_report.expected, TOTAL);
    assert_eq!(final_report.rejected, 0);
    assert!(final_report.missing_in_db.is_empty(), "{:?}", final_report.missing_in_db);
    assert!(final_report.extra_in_db.is_empty(), "{:?}", final_report.extra_in_db);
    assert_eq!(final_report.nas_writes, 0);

    // ── 条目全部落库，且全部进待归类（C-6） ──────────────────────────────────
    assert_eq!(
        scalar(&conn, "SELECT COUNT(*) FROM case_files WHERE root_id = ?1", &root.id),
        TOTAL as i64
    );
    let intake = scalar(
        &conn,
        "SELECT COUNT(*) FROM dossier_intake i JOIN case_files f ON f.id = i.file_id
         WHERE f.root_id = ?1 AND i.resolution IS NULL",
        &root.id,
    );
    assert_eq!(intake, TOTAL as i64, "每条导入记录都要有一条待归类行（C-6）");
    let distinct_intake = scalar(
        &conn,
        "SELECT COUNT(DISTINCT i.file_id) FROM dossier_intake i
         JOIN case_files f ON f.id = i.file_id WHERE f.root_id = ?1",
        &root.id,
    );
    assert_eq!(distinct_intake, TOTAL as i64, "同一文件不得有两条 triage 行");
    assert_eq!(
        scalar(
            &conn,
            "SELECT COUNT(*) FROM case_files WHERE root_id = ?1 AND blob_sha256 IS NULL",
            &root.id
        ),
        0,
        "manifest 给了哈希的都应带上指针（未抽检的不等于无指针）"
    );

    // ── 导入全程零写入（在制造"计划外文件"之前取证） ─────────────────────────
    assert_no_writes(&before, root_path);

    // ── p4 flush 语义：不扫描就看不到磁盘上多出来的文件 ─────────────────────
    std::fs::write(root_path.join("甲方案卷00/计划外.pdf"), b"extra").unwrap();
    let before2 = snapshot_tree(root_path);
    let pre_scan = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
    assert!(pre_scan.extra_in_db.is_empty(), "不扫描就不该知道磁盘多了文件");

    let scan = scan_root(
        &conn,
        &root.id,
        &DossierScanOptions { mode: DossierScanMode::Quick, excluded_dirs: None, sub_path: None },
    )
    .unwrap();
    assert_eq!(scan.nas_writes, 0, "quick 扫描不得产生写入");
    assert_eq!(scan.newly_registered, 1, "只有计划外文件是新登记的");
    let post_scan = import_manifest(&conn, &root.id, &manifest.to_string_lossy(), None).unwrap();
    assert_eq!(post_scan.extra_in_db, vec!["甲方案卷00/计划外.pdf".to_string()]);
    assert!(post_scan.missing_in_db.is_empty());

    // ── 扫描与二次导入同样零写入 ────────────────────────────────────────────
    assert_no_writes(&before2, root_path);

    // 抽检覆盖率：5% 确定性抽样 + >100MB 全检。合成数据里没有 >100MB 的，
    // 所以应当接近 5%（570 条左右）。
    let spot = final_report.spot_checked;
    assert!(spot > 400 && spot < 800, "抽检数 {spot} 偏离 5% 太远");

    let _ = std::fs::remove_file(root_path.join("甲方案卷00/计划外.pdf"));
    let unique: HashSet<&str> = contents.iter().map(|(relative, _)| relative.as_str()).collect();
    assert_eq!(unique.len(), TOTAL, "合成数据的相对路径必须唯一");

    println!(
        "11,385 合成导入：{batches} 批，导入 {imported_total} 条，抽检 {spot} 条，耗时 {}ms",
        final_report.duration_ms
    );
}
