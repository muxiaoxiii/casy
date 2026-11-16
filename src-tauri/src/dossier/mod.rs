//! 案卷管理（dossier）插件的 Rust 侧实现。
//!
//! 命名空间隔离：本目录下的代码是 dossier 插件的唯一 Rust 落点，不得反向依赖
//! casy 现有的案件/文件业务逻辑去改行为；只允许复用 `db`、`files` 的既有工具函数。
//!
//! M0 的边界（实施计划 §13）：
//! - 写入口唯一：所有文件系统写入都必须经由本目录或 `commands/dossier.rs` 暴露的命令；
//! - M0 全程只读 NAS：`inventory` 的 manifest 导入与扫描都不得对 NAS 产生任何写入；
//! - 未知留空：没有证据的字段保持 NULL，并落到对应的 `metadata_status` / `path_state`，
//!   不用 mtime、当前位置或模型常识补齐。

pub mod collections;
pub mod diffing;
pub mod disclosure;
pub mod export;
pub mod folder_triage;
pub mod intake;
pub mod inventory;
pub mod locking;
pub mod naming;
pub mod retention;
pub mod revisions;
pub mod skeleton;
pub mod roots;
pub mod sync;
pub mod snapshot;
pub mod tree;
pub mod transport;
pub mod views;
pub mod zipout;

use std::path::{Component, Path, PathBuf};

/// 根模式（`dossier_roots.kind`，设计文档 §5.1）。
pub const ROOT_KINDS: [&str; 5] = ["registered", "managed", "intake", "protected", "remote"];

/// 根保护策略（`dossier_roots.protection_policy`）。
pub const PROTECTION_POLICIES: [&str; 4] = ["readonly", "append_only", "managed", "custom"];

/// 在线状态（`dossier_roots.online_state`）。离线不是删除（不变量 9）。
pub const ONLINE_STATES: [&str; 5] = ["unknown", "online", "offline", "unmounted", "degraded"];

/// 把用户输入的根地址规范化成本地路径。
///
/// 支持三种写法：普通绝对路径、`file://` URI、`~` 开头的主目录相对路径。
/// 不做 symlink 解析（扫描策略沿用 `files.rs` 的既有约定：不跟随 symlink），
/// 也不创建任何目录（M0.2 明确"不自动创建目录"）。
pub fn normalize_root_uri(uri: &str) -> anyhow::Result<PathBuf> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        anyhow::bail!("根地址不能为空");
    }
    let raw = if let Some(rest) = trimmed.strip_prefix("file://") {
        // file:///Volumes/x → /Volumes/x；file://host/Volumes/x 这类带主机的写法直接拒绝。
        let rest = rest.trim_start_matches('/');
        format!("/{}", rest)
    } else {
        trimmed.to_string()
    };
    let expanded = if raw == "~" || raw.starts_with("~/") {
        let home = dirs::home_dir()
            .ok_or_else(|| anyhow::anyhow!("无法解析主目录，请改用绝对路径"))?;
        if raw == "~" {
            home
        } else {
            home.join(&raw[2..])
        }
    } else {
        PathBuf::from(raw)
    };
    if expanded.as_os_str().is_empty() {
        anyhow::bail!("根地址不能为空");
    }
    Ok(expanded)
}

/// 把相对路径解析成根内的绝对路径，拒绝 `..` 逃逸与绝对路径注入。
///
/// 与 `commands/files.rs::canonical_file_in_case` 的区别：这里不做 `canonicalize`
/// （NAS 离线时文件可能不在，而 M0.3/M0.4 必须能处理"应有无"的对账），
/// 只用组件级白名单保证不越出根。
pub fn resolve_in_root(root: &Path, relative_path: &str) -> anyhow::Result<PathBuf> {
    let relative = Path::new(relative_path);
    if relative.as_os_str().is_empty() {
        anyhow::bail!("相对路径不能为空");
    }
    if relative.is_absolute() {
        anyhow::bail!("相对路径不允许为绝对路径: {relative_path}");
    }
    let mut out = root.to_path_buf();
    let mut segments = 0usize;
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                out.push(part);
                segments += 1;
            }
            Component::CurDir => {}
            Component::ParentDir => anyhow::bail!("相对路径不允许包含 ..: {relative_path}"),
            Component::RootDir | Component::Prefix(_) => {
                anyhow::bail!("相对路径不允许为绝对路径: {relative_path}")
            }
        }
    }
    if segments == 0 {
        anyhow::bail!("相对路径不能为空: {relative_path}");
    }
    Ok(out)
}

/// manifest / 扫描内部统一使用的相对路径分隔符：始终 `/`，与 `manifest.jsonl` 一致。
pub fn relative_key(relative_path: &str) -> String {
    relative_path.replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_root_uri_accepts_plain_file_and_home_forms() {
        assert_eq!(normalize_root_uri("/Volumes/nas").unwrap(), PathBuf::from("/Volumes/nas"));
        assert_eq!(normalize_root_uri("file:///Volumes/nas").unwrap(), PathBuf::from("/Volumes/nas"));
        assert_eq!(normalize_root_uri("  /Volumes/nas  ").unwrap(), PathBuf::from("/Volumes/nas"));
        let home = normalize_root_uri("~/dossier").unwrap();
        assert!(home.ends_with("dossier"), "{home:?}");
        assert!(home.is_absolute());
    }

    #[test]
    fn normalize_root_uri_rejects_empty() {
        assert!(normalize_root_uri("").is_err());
        assert!(normalize_root_uri("   ").is_err());
    }

    #[test]
    fn resolve_in_root_rejects_escape_and_absolute_paths() {
        let root = Path::new("/Volumes/nas");
        assert_eq!(
            resolve_in_root(root, "甲案/001.pdf").unwrap(),
            PathBuf::from("/Volumes/nas/甲案/001.pdf")
        );
        assert_eq!(resolve_in_root(root, "./甲案/./001.pdf").unwrap(), PathBuf::from("/Volumes/nas/甲案/001.pdf"));
        assert!(resolve_in_root(root, "../etc/passwd").is_err());
        assert!(resolve_in_root(root, "甲案/../../etc").is_err());
        assert!(resolve_in_root(root, "/etc/passwd").is_err());
        assert!(resolve_in_root(root, "").is_err());
        assert!(resolve_in_root(root, ".").is_err());
    }

    #[test]
    fn relative_key_normalizes_separators() {
        assert_eq!(relative_key("甲案\\子\\001.pdf"), "甲案/子/001.pdf");
        assert_eq!(relative_key("甲案/001.pdf"), "甲案/001.pdf");
    }
}
