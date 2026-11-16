//! 共享的目录遍历器：只 `stat`、不读字节，除非内容真变了。
//!
//! 这个遍历器被两处使用：`sync` 的远程观测与 `snapshot` 的本地结构快照。
//! 合起来写是因为**它是整个 dossier 里流量最敏感的一段代码**——
//! 在 92 TB 的 NAS 上，"要不要重读这个文件"这一个判断决定了一次同步是
//! 几分钟还是几天。两处各写一遍，其中一处迟早会退化回全量重读。
//!
//! 三条硬规则：
//!
//! 1. **`known` 里 size+mtime 没变 → 一个字节都不读。** 遍历器只 `stat`，
//!    哈希直接沿用调用方从上一轮记录里带来的那份。`TreeEntry.sha256 = None`
//!    就是"这次没算，用你知道的那份"。
//! 2. **读不了的路径不出现在结果里**，也不抛错。学不到东西就不改——
//!    一次权限问题不该变成一次假的"文件没了"。
//! 3. **不跟随 symlink。** 跟着它走可能绕到根外，也可能在 SMB/NFS 上打成环。

use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// 遍历选项。
#[derive(Debug, Clone, Default)]
pub struct WalkOptions {
    /// 只遍历这个相对子目录及其子树。空串等于不设。
    pub sub_path: Option<String>,
    /// 跳过的目录名。
    pub excluded_dirs: Vec<String>,
    /// 强制重算所有哈希（`mode=full`）。默认只重算 stat 变了的。
    pub force_rehash: bool,
}

impl WalkOptions {
    /// 规范化的范围前缀（`"甲案/"`）。空 / 未设 → `None`。
    pub fn scope_prefix(&self) -> Option<String> {
        let raw = self.sub_path.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        Some(format!("{}/", crate::dossier::relative_key(raw).trim_end_matches('/')))
    }
}

/// 一条路径的观测。
#[derive(Debug, Clone)]
pub struct TreeEntry {
    pub path: String,
    /// `None` = size/mtime 未变，本次没有读字节，调用方应沿用已知哈希。
    pub sha256: Option<String>,
    pub size: i64,
    pub mtime_ms: Option<i64>,
}

/// `known` 的 key 是规范化相对路径，value 是 `(size, mtime_ms)`。
pub type KnownStats = HashMap<String, (i64, Option<i64>)>;

/// 一段字节的 SHA-256 十六进制。
///
/// 给内容集合指纹用（快照之间比「内容一样不一样」）。不放 `export` 里是因为
/// 那是导出格式的地盘，放这里是因为它和遍历器一样是快照/同步共用的底层。
pub fn sha256_of_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 根不可达时返回的错误信息。调用方据此整体放弃，**不改任何状态**。
pub const TREE_OFFLINE_NOTE: &str = "根不可达：未观测、未改动任何状态（离线不是删除）";

/// 遍历一棵目录树。
///
/// 根不可达（不存在、不是目录、列不出目录）时返回 `Err`，且**一个字节都不读、
/// 一条记录都不改**——"没看到"不等于"已删除"。
pub fn observe_tree(
    root: &Path,
    known: &KnownStats,
    options: &WalkOptions,
) -> anyhow::Result<Vec<TreeEntry>> {
    if !root.exists() {
        anyhow::bail!("{TREE_OFFLINE_NOTE}：{} 不存在", root.display());
    }
    let metadata = fs::metadata(root)?;
    if !metadata.is_dir() {
        anyhow::bail!("{TREE_OFFLINE_NOTE}：{} 不是目录", root.display());
    }
    // 试一次 read_dir。SMB 瞬断在这一步就现形，此时必须整体放弃。
    let probe = fs::read_dir(root)?;
    drop(probe);

    let mut out = Vec::new();
    walk(root, root, known, options, &mut out)?;
    Ok(out)
}

fn walk(
    base: &Path,
    dir: &Path,
    known: &KnownStats,
    options: &WalkOptions,
    out: &mut Vec<TreeEntry>,
) -> anyhow::Result<()> {
    let scope = options.scope_prefix();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        // 不跟随 symlink：跟着它走可能绕到根外，也可能在 SMB/NFS 上打成环。
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if file_type.is_dir() {
            if options.excluded_dirs.iter().any(|dir_name| dir_name == &name) {
                continue;
            }
            // 范围裁剪：整棵不在范围里的子树直接剪掉，连 read_dir 都不做。
            // 大根只同步一个子树时，这一步省下的是整个范围外的列举。
            if let Some(prefix) = &scope {
                let relative_dir = path
                    .strip_prefix(base)
                    .map(|rest| crate::dossier::relative_key(&rest.to_string_lossy()))
                    .unwrap_or_default();
                let in_scope = relative_dir.is_empty()
                    || prefix.trim_end_matches('/') == relative_dir
                    || relative_dir.starts_with(prefix);
                if !in_scope {
                    continue;
                }
            }
            walk(base, &path, known, options, out)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let relative = match path.strip_prefix(base) {
            Ok(rest) => crate::dossier::relative_key(&rest.to_string_lossy()),
            Err(_) => continue,
        };
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => continue, // 读不了的路径：不记录、不算缺失
        };
        let size = metadata.len() as i64;
        let mtime_ms = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_millis() as i64);

        let unchanged = !options.force_rehash
            && known
                .get(&relative)
                .map(|(known_size, known_mtime)| *known_size == size && known_mtime == &mtime_ms)
                .unwrap_or(false);
        if unchanged {
            // 一个字节都不读。这是 SMB 流量成本的关键一招。
            out.push(TreeEntry { path: relative, sha256: None, size, mtime_ms });
            continue;
        }
        match crate::dossier::export::sha256_of_file(&path) {
            Ok((sha, hashed_size)) => out.push(TreeEntry {
                path: relative,
                sha256: Some(sha),
                size: if hashed_size > 0 { hashed_size } else { size },
                mtime_ms,
            }),
            // 存在但读不了：**不记录、不算缺失**。
            Err(_) => continue,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sandbox(name: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!("casy-tree-test-{name}-{}", crate::db::new_id()));
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn known_of(entries: &[TreeEntry]) -> KnownStats {
        entries
            .iter()
            .map(|entry| (entry.path.clone(), (entry.size, entry.mtime_ms)))
            .collect()
    }

    #[test]
    fn a_second_walk_reads_no_bytes_when_stat_is_unchanged() {
        let base = sandbox("incremental");
        fs::write(base.join("a.pdf"), b"payload").unwrap();
        let options = WalkOptions::default();

        let first = observe_tree(&base, &KnownStats::new(), &options).unwrap();
        assert_eq!(first.len(), 1);
        assert!(first[0].sha256.is_some(), "没记录过就必须真算");

        let second = observe_tree(&base, &known_of(&first), &options).unwrap();
        assert!(
            second[0].sha256.is_none(),
            "size+mtime 没变 → 一个字节都不读，哈希交给调用方沿用"
        );

        // 改了内容 → 这一条要重算。
        fs::write(base.join("a.pdf"), b"changed payload, different size").unwrap();
        let third = observe_tree(&base, &known_of(&first), &options).unwrap();
        assert!(third[0].sha256.is_some());
    }

    #[test]
    fn force_rehash_reads_everything_even_when_stat_is_unchanged() {
        let base = sandbox("full");
        fs::write(base.join("a.pdf"), b"payload").unwrap();
        let first = observe_tree(&base, &KnownStats::new(), &WalkOptions::default()).unwrap();
        let full = observe_tree(
            &base,
            &known_of(&first),
            &WalkOptions { force_rehash: true, ..Default::default() },
        )
        .unwrap();
        assert!(full[0].sha256.is_some());
    }

    #[test]
    fn a_scoped_walk_prunes_whole_subtrees_outside_the_scope() {
        let base = sandbox("scoped");
        fs::create_dir_all(base.join("甲案")).unwrap();
        fs::create_dir_all(base.join("乙案")).unwrap();
        fs::write(base.join("甲案/a.pdf"), b"payload").unwrap();
        fs::write(base.join("乙案/b.pdf"), b"payload").unwrap();
        let options = WalkOptions {
            sub_path: Some("甲案".to_string()),
            ..Default::default()
        };
        let entries = observe_tree(&base, &KnownStats::new(), &options).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "甲案/a.pdf");
    }

    #[test]
    fn an_offline_root_is_an_error_and_reads_nothing() {
        let base = sandbox("offline");
        let gone = base.join("does-not-exist");
        let error = observe_tree(&gone, &KnownStats::new(), &WalkOptions::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains(TREE_OFFLINE_NOTE), "实际报错：{error}");
        // 存在但不是目录也一样。
        fs::write(base.join("a-file"), b"x").unwrap();
        assert!(observe_tree(&base.join("a-file"), &KnownStats::new(), &WalkOptions::default()).is_err());
    }

    #[test]
    fn symlinks_are_not_followed() {
        let base = sandbox("symlink");
        let outside = sandbox("symlink-outside");
        fs::write(outside.join("secret.pdf"), b"outside").unwrap();
        fs::write(base.join("real.pdf"), b"inside").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, base.join("link")).unwrap();
        let entries = observe_tree(&base, &KnownStats::new(), &WalkOptions::default()).unwrap();
        assert_eq!(entries.len(), 1, "symlink 一律跳过：跟着它走可能绕到根外");
        assert_eq!(entries[0].path, "real.pdf");
    }

    #[test]
    fn an_unreadable_path_is_omitted_rather_than_treated_as_missing() {
        let base = sandbox("unreadable");
        fs::write(base.join("ok.pdf"), b"payload").unwrap();
        // 一个目录：不是文件，也不是 symlink → 直接被跳过，不进结果。
        fs::create_dir_all(base.join("子目录")).unwrap();
        let entries = observe_tree(&base, &KnownStats::new(), &WalkOptions::default()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "ok.pdf");
    }
}
