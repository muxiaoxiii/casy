//! 任务 09 §1 / §3：拖入文件夹的只读预整理与三级归属（跑道 B 的分析阶段）。
//!
//! 依据：`ADDENDUM_FOLDER_INTAKE_SKELETON.md` §1、§3、§5。
//!
//! 这个模块**只读**：不复制、不移动、不改名、不往来源文件夹写任何字节。
//! 实体组织的写路径在 `skeleton.rs`，且必须经 `dossier_operations` 状态机。
//!
//! 三件事：
//!
//! 1. **全量遍历 + 压缩包透视**（`scan_dropped_tree` / `inspect_zip`）。
//!    不能遇到压缩包只记一个包名就停止——包内条目与包外文件走**同一套**三级归属，
//!    `container_path` + `inner_path` 只是额外的上下文特征。
//! 2. **带序号的精简分组序列**（`group_entries`）。三条折叠规则按优先级叠加：
//!    同父目录 → 同前缀 → 同扩展名族（不跨目录）。目的是压缩序列长度防疲劳，
//!    但组内文件数与路径样例必须可见——不能只给一个「委托书 (N 份)」让人猜。
//! 3. **三级归属判定**（`attribute_entries`）。判定必须读取并利用所在目录名与
//!    兄弟/相邻序号/同前缀文件的关系，**不能只看单个文件名**。
//!
//! ## 三级与 `dossier_intake.confidence` 的映射
//!
//! | 级别 | confidence | 含义 |
//! |---|---|---|
//! | 第一类 `confirmed` | `certain` | 文件名/路径明确匹配，唯一命中 |
//! | 第二类 `inferred_likely` | `likely` | 靠目录名/兄弟/相邻序号推断，或高概率主选 |
//! | 第二类子形态 | `multiple_candidates` | 候选 >1 且无高概率主选 |
//! | 第三类 `doubtful` | `no_evidence` | 证据不足，或**证据冲突** |
//!
//! `multiple_candidates` 是既有第四值，**不得为了凑三级而丢掉它**（追加规格 §3）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::dossier::relative_key;

// ── 常量 ────────────────────────────────────────────────────────────────────

/// 嵌套深度上限。顶层压缩包算第 1 层，包内的包算第 2 层，第 3 层起记
/// `depth_exceeded`——不是不想看，是再看下去就会为了看清单而真的解压。
pub const ZIP_MAX_NEST_DEPTH: usize = 2;

/// 解压总量上限（按条目**声明**大小累计）。zip bomb 的判定发生在读之前，
/// 所以超限时**一个字节都不会真的解压**。
pub const ZIP_MAX_TOTAL_UNCOMPRESSED: u64 = 8 * 1024 * 1024 * 1024;

/// 单个压缩包的条目数上限。防的是「一个包里有几百万条」的另一种耗尽。
pub const ZIP_MAX_ENTRIES: usize = 200_000;

/// 包内的包要整体读进内存才能解析中央目录（zip crate 需要 Read + Seek）。
/// 这个上限保护的是内存，不是磁盘。
pub const ZIP_MAX_NESTED_READ: u64 = 64 * 1024 * 1024;

/// 只完整支持 ZIP。其它容器**不擅自加依赖**：RAR / 7z 没有对应的 Rust crate，
/// 手写解压器等于引入一个需要长期维护安全补丁的组件。
pub const UNSUPPORTED_CONTAINER_EXTENSIONS: [&str; 12] = [
    "rar",
    "7z",
    "tar",
    "tgz",
    "tar.gz",
    "tar.bz2",
    "gz",
    "bz2",
    "xz",
    "zst",
    "cab",
    "iso",
];

/// 骨架 (3) 的六个子类，顺序即目录名前缀。
pub const CASE_CATEGORIES: [&str; 6] = [
    "01-程序与官方文书",
    "02-我方提交与陈述",
    "03-对方材料与证据",
    "04-内部研究与过程稿",
    "05-原始压缩包与交付集合保留区",
    "99-存疑待核查",
];

/// 时间类型（骨架 (2) 的索引维度）。
pub const TIME_TYPES: [&str; 4] = ["drafted", "received", "submitted", "unknown"];

/// 三级归属级别的名字（保留追加规格 §3 的三个名字）。
pub const ATTRIBUTION_LEVELS: [&str; 3] = ["confirmed", "inferred_likely", "doubtful"];

/// 三级 → `dossier_intake.confidence` 的映射。**不新增枚举值。**
pub const CONFIDENCE_FOR_LEVEL: [(&str, &str); 3] = [
    ("confirmed", "certain"),
    ("inferred_likely", "likely"),
    ("doubtful", "no_evidence"),
];

/// 名字编码的三种终态。`unknown` 时**保留原始字节十六进制**，不静默跳过。
pub const NAME_ENCODINGS: [&str; 3] = ["utf-8", "gbk", "unknown"];

// ── 数据结构 ────────────────────────────────────────────────────────────────

/// 拖入树里的一条待分析项：普通文件、压缩包、或压缩包内的条目。
#[derive(Debug, Clone)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DroppedEntry {
    /// 拖入树内的相对路径。包内条目这里是**容器**的路径，条目名看 `inner_path`。
    pub path: String,
    /// 容器（压缩包）在拖入树内的路径。包外文件为 `None`。
    pub container_path: Option<String>,
    /// 包内相对路径。包外文件为 `None`。
    pub inner_path: Option<String>,
    /// 解码后用于展示与判定的名字。编码认不出时是空串，看 `raw_name_hex`。
    pub display_name: String,
    /// 名字编码：`utf-8` / `gbk` / `unknown`。
    pub name_encoding: String,
    /// 编码认不出时的原始字节十六进制。**不静默跳过**的兜底。
    pub raw_name_hex: Option<String>,
    /// 声明大小。包内条目取中央目录里的 `size`；取不到为 `None`。
    pub size: Option<i64>,
    pub is_dir: bool,
    /// 加密条目：记状态与原因，**不尝试破解**。
    pub encrypted: bool,
    /// 受限状态：`depth_exceeded` / `total_exceeded` / `encrypted` /
    /// `entries_exceeded` / `nest_read_too_large` / `unsupported_container` /
    /// `unreadable`。
    pub restricted: Option<String>,
    /// 受限或异常的原因，给人看。
    pub note: Option<String>,
    /// 包内层级（顶层压缩包 = 1）。包外文件为 0。
    pub container_depth: usize,
}

impl DroppedEntry {
    /// 归属判定与分组用的「父目录标识」。
    ///
    /// 包内条目取 `container_path + inner_path 的父目录`，包外文件取相对路径的
    /// 父目录。两条折叠规则都以它为界，所以**同组不跨容器、不跨目录**。
    pub fn parent_key(&self) -> String {
        let base = match (&self.container_path, &self.inner_path) {
            (Some(container), Some(inner)) => {
                let inner_parent = inner.rsplit_once('/').map(|(head, _)| head).unwrap_or("");
                return format!("{container}::{inner_parent}");
            }
            (Some(container), None) => container.clone(),
            _ => self.path.clone(),
        };
        base.rsplit_once('/')
            .map(|(head, _)| head.to_string())
            .unwrap_or_default()
    }

    /// 归属判定用的「名字 + 所在目录」文本。
    ///
    /// 判定**不得只看单个文件名**，所以把目录名一起交给规则（追加规格 §1.4）。
    pub fn context_text(&self) -> String {
        let mut parts = vec![self.display_name.clone()];
        if let Some(inner) = &self.inner_path {
            parts.push(inner.clone());
        }
        if let Some(container) = &self.container_path {
            parts.push(container.clone());
        }
        let parent = self.parent_key();
        if !parent.is_empty() {
            parts.push(parent.replace("::", "/"));
        }
        parts.join(" ")
    }

    /// 归属判定用的名字（不含目录）。包内条目用包内路径的最后一段。
    pub fn bare_name(&self) -> String {
        if let Some(inner) = &self.inner_path {
            return inner
                .rsplit('/')
                .next()
                .unwrap_or(inner)
                .to_string();
        }
        self.path
            .rsplit('/')
            .next()
            .unwrap_or(&self.path)
            .to_string()
    }

    /// 扩展名（小写，不含点）。没有则为空串。
    pub fn extension(&self) -> String {
        self.bare_name()
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default()
    }
}

/// 一个候选归属 + 它的依据。
#[derive(Debug, Clone)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributionCandidate {
    pub category: String,
    /// 为什么是它。**必须可展示**：UI 上看不到依据的推断等于没有推断。
    pub reason: String,
}

/// 一条归属判定。
#[derive(Debug, Clone)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attribution {
    /// 三级名字：`confirmed` / `inferred_likely` / `doubtful`。
    pub level: String,
    /// 映射到 `dossier_intake.confidence`：`certain` / `likely` /
    /// `multiple_candidates` / `no_evidence`。
    pub confidence: String,
    /// 建议归属的骨架子类。第三类为 `None`。
    pub suggested_category: Option<String>,
    /// 候选列表。第二类并列展示全部候选，供快速确认或微调。
    pub candidates: Vec<AttributionCandidate>,
    /// 推断依据，逐条可展示。
    pub evidence: Vec<String>,
    /// 证据冲突时的说明。**冲突不猜**：目录名指向 A、兄弟文件指向 B 时降到第三类。
    pub conflict: Option<String>,
    /// 时间类型（成文/收发/提交）。判不出为 `unknown`——不用 mtime 补。
    pub time_type: String,
    /// 程序阶段线索。没有证据时留空。
    pub process_stage_hint: Option<String>,
}

/// 一个精简分组。
#[derive(Debug, Clone)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileGroup {
    /// 从 1 开始的序号。带序号是为了让人能指着某一组说话。
    pub ordinal: usize,
    /// 用了哪条折叠规则：`same_prefix` / `same_extension` / `single`。
    pub rule: String,
    /// 分组标题，例如「甲案/对方证据 委托书 001–002」。
    pub label: String,
    /// 路径样例。组很大时只留前几条，但**总数始终可见**。
    pub sample_paths: Vec<String>,
    /// 组内条目数。
    pub count: usize,
    /// 组内条目在总列表里的下标。
    pub entry_indices: Vec<usize>,
    /// 这一组的整体归属概览：各级别各多少条。
    pub level_counts: HashMap<String, usize>,
}

/// 扫描选项。
#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// 跳过的目录名（例如 `.git`、`node_modules`）。
    pub excluded_dirs: Vec<String>,
}

/// 一次拖入扫描的结果。
#[derive(Debug, Clone, Default)]
pub struct TriageScan {
    pub entries: Vec<DroppedEntry>,
    pub groups: Vec<FileGroup>,
    pub attributions: Vec<Attribution>,
    /// 读不了的路径数。**不当作缺失**，单独计数让人知道有盲区。
    pub unreadable_count: usize,
    /// 因为受限没能透视的容器数。
    pub restricted_container_count: usize,
    pub note: String,
}

// ── 遍历 ────────────────────────────────────────────────────────────────────

/// 递归只读遍历拖入树。
///
/// 三条硬规则：
/// 1. **不跟随 symlink**——跟着它走可能绕到拖入树外，也可能打成环；
/// 2. **读不了的路径不出现在结果里**，单独计数。一次权限问题不该变成一次
///    假的「文件没了」；
/// 3. **全程只读**：一个字节都不往来源文件夹写。
pub fn scan_dropped_tree(root: &Path, options: &ScanOptions) -> anyhow::Result<TriageScan> {
    if !root.exists() {
        anyhow::bail!("拖入的文件夹不存在：{}", root.display());
    }
    let metadata = std::fs::metadata(root)?;
    if !metadata.is_dir() {
        anyhow::bail!("拖入的不是文件夹：{}", root.display());
    }

    let mut entries: Vec<DroppedEntry> = Vec::new();
    let mut unreadable = 0usize;
    let mut restricted_containers = 0usize;
    walk(root, root, options, &mut entries, &mut unreadable, &mut restricted_containers)?;

    // 目录本身不是待整理项，遍历阶段只用来给文件提供上下文。
    entries.retain(|entry| !entry.is_dir);

    let attributions = attribute_entries(&entries);
    let groups = group_entries(&entries, &attributions);
    Ok(TriageScan {
        entries,
        groups,
        attributions,
        unreadable_count: unreadable,
        restricted_container_count: restricted_containers,
        note: "只读扫描：未复制、未移动、未改名，未往来源文件夹写入任何字节。".to_string(),
    })
}

fn walk(
    base: &Path,
    dir: &Path,
    options: &ScanOptions,
    out: &mut Vec<DroppedEntry>,
    unreadable: &mut usize,
    restricted_containers: &mut usize,
) -> anyhow::Result<()> {
    let reader = match std::fs::read_dir(dir) {
        Ok(reader) => reader,
        Err(_) => {
            *unreadable += 1;
            return Ok(());
        }
    };
    let mut children: Vec<PathBuf> = Vec::new();
    for entry in reader.flatten() {
        let Ok(file_type) = entry.file_type() else {
            *unreadable += 1;
            continue;
        };
        // 不跟随 symlink：跟着它走可能绕到拖入树外，也可能打成环。
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if file_type.is_dir() {
            if options.excluded_dirs.iter().any(|skip| skip == &name) {
                continue;
            }
            children.push(entry.path());
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let entry_path = entry.path();
        let Ok(relative) = entry_path.strip_prefix(base) else {
            *unreadable += 1;
            continue;
        };
        let relative = relative_key(&relative.to_string_lossy());
        let metadata = match std::fs::metadata(entry.path()) {
            Ok(metadata) => metadata,
            Err(_) => {
                *unreadable += 1;
                continue;
            }
        };
        let bare = relative.rsplit('/').next().unwrap_or(&relative).to_string();
        let lower = bare.to_ascii_lowercase();

        if lower.ends_with(".zip") {
            match inspect_zip(&entry.path(), Some(&relative), None, 1) {
                Ok(mut inner) => {
                    // 容器条目本身**不是**加密的、也不是受限的：加密与受限是
                    // 包内每一条自己的状态。把第一条包内条目的 restricted 抄到
                    // 容器上，会让容器在界面上看起来像个打不开的加密文件，
                    // 而它其实被完整透视了。这里只把计数写进 note。
                    let encrypted_count = inner.iter().filter(|item| item.encrypted).count();
                    let note = if encrypted_count == 0 {
                        format!("ZIP 透视：{} 条包内条目", inner.len())
                    } else {
                        format!(
                            "ZIP 透视：{} 条包内条目，其中 {encrypted_count} 条加密（未破解）",
                            inner.len()
                        )
                    };
                    out.push(DroppedEntry {
                        path: relative.clone(),
                        container_path: None,
                        inner_path: None,
                        display_name: bare.clone(),
                        name_encoding: "utf-8".to_string(),
                        raw_name_hex: None,
                        size: Some(metadata.len() as i64),
                        is_dir: false,
                        encrypted: false,
                        restricted: None,
                        note: Some(note),
                        container_depth: 0,
                    });
                    out.append(&mut inner);
                }
                Err(error) => {
                    // 打不开的 zip：仍然登记这个包本身，说明原因。不静默跳过。
                    *restricted_containers += 1;
                    out.push(DroppedEntry {
                        path: relative,
                        container_path: None,
                        inner_path: None,
                        display_name: bare,
                        name_encoding: "utf-8".to_string(),
                        raw_name_hex: None,
                        size: Some(metadata.len() as i64),
                        is_dir: false,
                        encrypted: false,
                        restricted: Some("unreadable".to_string()),
                        note: Some(format!("ZIP 打不开：{error}")),
                        container_depth: 0,
                    });
                }
            }
            continue;
        }

        if UNSUPPORTED_CONTAINER_EXTENSIONS
            .iter()
            .any(|ext| lower.ends_with(&format!(".{ext}")))
        {
            // RAR / 7z / 其它：**不擅自加依赖**。按包名登记，UI 明说暂不支持透视。
            *restricted_containers += 1;
            out.push(DroppedEntry {
                path: relative,
                container_path: None,
                inner_path: None,
                display_name: bare,
                name_encoding: "utf-8".to_string(),
                raw_name_hex: None,
                size: Some(metadata.len() as i64),
                is_dir: false,
                encrypted: false,
                restricted: Some("unsupported_container".to_string()),
                note: Some(
                    "该格式暂不支持透视，仅按包名登记（不擅自加 Rust 依赖）。".to_string(),
                ),
                container_depth: 0,
            });
            continue;
        }

        out.push(DroppedEntry {
            path: relative,
            container_path: None,
            inner_path: None,
            display_name: bare,
            name_encoding: "utf-8".to_string(),
            raw_name_hex: None,
            size: Some(metadata.len() as i64),
            is_dir: false,
            encrypted: false,
            restricted: None,
            note: None,
            container_depth: 0,
        });
    }
    for child in children {
        walk(base, &child, options, out, unreadable, restricted_containers)?;
    }
    Ok(())
}

// ── ZIP 透视 ────────────────────────────────────────────────────────────────

/// 读一个 ZIP 的条目清单。
///
/// `container_path` 为 `Some` 时表示这是**包内的包**（第 2 层），此时
/// `depth` 已经是被透视的层级。第 3 层起一律记 `depth_exceeded`，不再往下看。
///
/// 名字编码兜底：UTF-8（严格，不是 lossy）→ GBK/CP936 → `unknown` + 原始字节十六进制。
/// zip 0.6 对没有 UTF-8 标志位的条目按 **CP437** 解码，中文 Windows 压出来的包
/// （GBK 名、无标志位）会变成乱码——而文件名正是归属推断的证据，所以必须自己兜底。
/// 从磁盘上的 ZIP 里取出一个条目的字节（用于透视包内的包）。
fn read_entry_bytes(zip_path: &Path, inner_name: &str) -> anyhow::Result<Vec<u8>> {
    use zip::ZipArchive;
    let file = std::fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut entry = archive.by_name(inner_name)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut entry, &mut bytes)?;
    Ok(bytes)
}

/// 透视一段内存里的 ZIP。包内的包走这条——**不写任何临时文件**。
pub fn inspect_zip_bytes(
    bytes: &[u8],
    container_path: Option<&str>,
    parent: &DroppedEntry,
    depth: usize,
) -> anyhow::Result<Vec<DroppedEntry>> {
    use zip::ZipArchive;
    if depth > ZIP_MAX_NEST_DEPTH {
        return Ok(vec![restricted_entry(
            container_path,
            parent,
            "depth_exceeded",
            &format!("嵌套深度已达上限 {ZIP_MAX_NEST_DEPTH} 层，第 {depth} 层不再透视"),
            depth,
        )]);
    }
    let cursor = std::io::Cursor::new(bytes.to_vec());
    let mut archive = ZipArchive::new(cursor)?;
    let mut out = collect_zip_entries(&mut archive, container_path, Some(parent), depth)?;
    drop(archive);
    // 包内的包里还可能再套包。这里再走一次 `descend_nested`，第 3 层就会
    // 被记 `depth_exceeded`——**不静默跳过**：少一条记录就等于少一个可能
    // 装着案卷的包。重新开一份 archive 取字节，不碰外面那个。
    descend_nested(&mut out, container_path, depth, |inner_name| {
        use zip::ZipArchive;
        let cursor = std::io::Cursor::new(bytes.to_vec());
        let mut archive = ZipArchive::new(cursor)?;
        let mut entry = archive.by_name(inner_name)?;
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut buf)?;
        Ok(buf)
    })?;
    Ok(out)
}

/// 从磁盘上的 ZIP 里读条目清单，并递归透视包内的包。
pub fn inspect_zip(
    zip_path: &Path,
    container_path: Option<&str>,
    parent: Option<&DroppedEntry>,
    depth: usize,
) -> anyhow::Result<Vec<DroppedEntry>> {
    use zip::ZipArchive;
    if depth > ZIP_MAX_NEST_DEPTH {
        let empty = parent.cloned().unwrap_or_else(empty_entry);
        return Ok(vec![restricted_entry(
            container_path,
            &empty,
            "depth_exceeded",
            &format!("嵌套深度已达上限 {ZIP_MAX_NEST_DEPTH} 层，第 {depth} 层不再透视"),
            depth,
        )]);
    }
    let file = std::fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut out = collect_zip_entries(&mut archive, container_path, parent, depth)?;
    drop(archive);
    descend_nested(&mut out, container_path, depth, |inner_name| {
        read_entry_bytes(zip_path, inner_name)
    })?;
    Ok(out)
}

fn empty_entry() -> DroppedEntry {
    DroppedEntry {
        path: String::new(),
        container_path: None,
        inner_path: None,
        display_name: String::new(),
        name_encoding: "unknown".to_string(),
        raw_name_hex: None,
        size: None,
        is_dir: false,
        encrypted: false,
        restricted: None,
        note: None,
        container_depth: 0,
    }
}

/// 遍历一个已打开 archive 的条目清单。
///
/// `by_index_raw` 只读中央目录、不建解密读取器，所以**加密条目也能拿到名字与
/// 大小**——否则加密条目连名字都会丢，那才是真的静默跳过。
fn collect_zip_entries<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    container_path: Option<&str>,
    parent: Option<&DroppedEntry>,
    depth: usize,
) -> anyhow::Result<Vec<DroppedEntry>> {
    let fallback = parent.cloned().unwrap_or_else(empty_entry);
    let total_entries = archive.len().min(ZIP_MAX_ENTRIES);
    let mut out = Vec::new();
    let mut declared_total: u64 = 0;

    for index in 0..total_entries {
        // 取完数据马上放掉 raw 的借用：下面还要用 by_index 探加密。
        let (name_bytes, declared, is_dir) = match archive.by_index_raw(index) {
            Ok(raw) => {
                let tuple = (raw.name_raw().to_vec(), raw.size(), raw.is_dir());
                drop(raw);
                tuple
            }
            Err(error) => {
                out.push(restricted_entry(
                    container_path,
                    &fallback,
                    "unreadable",
                    &format!("第 {index} 条读不出中央目录：{error}"),
                    depth,
                ));
                continue;
            }
        };
        let decoded = decode_entry_name(&name_bytes);
        let inner_path = crate::dossier::relative_key(&decoded.name);

        // 解压总量上限按**声明**大小累计，在读之前就判——超限时一个字节都不解压。
        declared_total = declared_total.saturating_add(declared);
        if declared_total > ZIP_MAX_TOTAL_UNCOMPRESSED {
            out.push(DroppedEntry {
                path: container_path.unwrap_or_default().to_string(),
                container_path: container_path.map(str::to_string),
                inner_path: Some(inner_path),
                display_name: decoded.name,
                name_encoding: decoded.encoding,
                raw_name_hex: decoded.raw_hex,
                size: Some(declared as i64),
                is_dir,
                encrypted: false,
                restricted: Some("total_exceeded".to_string()),
                note: Some(format!(
                    "累计声明大小超过 {} 字节的上限，已停止读取后续条目（zip bomb 防护）",
                    ZIP_MAX_TOTAL_UNCOMPRESSED
                )),
                container_depth: depth,
            });
            break;
        }

        // 加密：再取一次 by_index，没有密码时 zip crate 会报
        // PASSWORD_REQUIRED——这正是「记状态与原因，不尝试破解」。
        let mut encrypted = false;
        let mut encrypt_note: Option<String> = None;
        if !is_dir {
            match archive.by_index(index) {
                Ok(_) => {}
                Err(error) => {
                    let message = error.to_string();
                    if message.contains("Password required") {
                        encrypted = true;
                        encrypt_note = Some(format!("加密条目，不尝试破解：{message}"));
                    } else {
                        out.push(restricted_entry(
                            container_path,
                            &fallback,
                            "unreadable",
                            &format!("条目读不出：{message}"),
                            depth,
                        ));
                        continue;
                    }
                }
            }
        }

        out.push(DroppedEntry {
            path: container_path.unwrap_or_default().to_string(),
            container_path: container_path.map(str::to_string),
            inner_path: Some(inner_path),
            display_name: decoded.name,
            name_encoding: decoded.encoding,
            raw_name_hex: decoded.raw_hex,
            size: Some(declared as i64),
            is_dir,
            encrypted,
            restricted: if encrypted {
                Some("encrypted".to_string())
            } else {
                None
            },
            note: encrypt_note,
            container_depth: depth,
        });
    }
    Ok(out)
}

/// 递归透视包内的包。
///
/// 第 `depth + 1` 层超过 `ZIP_MAX_NEST_DEPTH` 时**记 `depth_exceeded`**，
/// 不是静默跳过——少一条记录就等于少一个可能装着案卷的包。
///
/// 包内的包读进内存解析（`Cursor<Vec<u8>>` 满足 zip crate 的 Read + Seek），
/// **不写临时文件**：写盘既多余又危险，万一临时目录恰好落在某个登记根里。
fn descend_nested<F>(
    out: &mut Vec<DroppedEntry>,
    container_path: Option<&str>,
    depth: usize,
    mut read_entry: F,
) -> anyhow::Result<()>
where
    F: FnMut(&str) -> anyhow::Result<Vec<u8>>,
{
    let nested: Vec<(usize, String, u64)> = out
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            !item.is_dir
                && item
                    .inner_path
                    .as_deref()
                    .map(|inner| inner.to_ascii_lowercase().ends_with(".zip"))
                    .unwrap_or(false)
        })
        .map(|(index, item)| {
            (
                index,
                item.inner_path.clone().unwrap_or_default(),
                item.size.unwrap_or(0).max(0) as u64,
            )
        })
        .collect();
    for (index, inner_name, declared) in nested {
        let nested_container = format!(
            "{}::{}",
            container_path.unwrap_or_default(),
            out[index].inner_path.as_deref().unwrap_or_default()
        );
        if depth + 1 > ZIP_MAX_NEST_DEPTH {
            out[index].restricted = Some("depth_exceeded".to_string());
            out[index].note = Some(format!(
                "嵌套深度已达上限 {ZIP_MAX_NEST_DEPTH} 层，第 {} 层不再透视",
                depth + 1
            ));
            continue;
        }
        if declared > ZIP_MAX_NESTED_READ {
            out[index].restricted = Some("nest_read_too_large".to_string());
            out[index].note = Some(format!(
                "包内的包声明 {declared} 字节，超过内存读取上限 {ZIP_MAX_NESTED_READ}，不再透视"
            ));
            continue;
        }
        // 重新开一份 archive 取字节：外层那个已经被借走，不能复用。
        let bytes = match read_entry(&inner_name) {
            Ok(bytes) => bytes,
            Err(error) => {
                out[index].restricted = Some("unreadable".to_string());
                out[index].note = Some(format!("包内的包读不出：{error}"));
                continue;
            }
        };
        match inspect_zip_bytes(&bytes, Some(&nested_container), &out[index], depth + 1) {
            Ok(mut inner) => {
                out[index].restricted = Some("nested".to_string());
                out[index].note = Some(format!(
                    "包内的包，已透视第 {} 层：{} 条",
                    depth + 1,
                    inner.len()
                ));
                out.append(&mut inner);
            }
            Err(error) => {
                out[index].restricted = Some("unreadable".to_string());
                out[index].note = Some(format!("包内的包打不开：{error}"));
            }
        }
    }
    Ok(())
}

/// 造一条「受限」条目。用于中央目录读不出、深度超限等情况——
/// **宁可记一条说不清的，也不能静默少一条**。
fn restricted_entry(
    container_path: Option<&str>,
    parent: &DroppedEntry,
    restricted: &str,
    note: &str,
    depth: usize,
) -> DroppedEntry {
    DroppedEntry {
        path: container_path.unwrap_or_default().to_string(),
        container_path: container_path.map(str::to_string),
        inner_path: parent.inner_path.clone(),
        display_name: String::new(),
        name_encoding: "unknown".to_string(),
        raw_name_hex: None,
        size: None,
        is_dir: false,
        encrypted: false,
        restricted: Some(restricted.to_string()),
        note: Some(note.to_string()),
        container_depth: depth,
    }
}

/// 一条 ZIP 条目名的解码结果。
pub struct DecodedName {
    pub name: String,
    /// `utf-8` / `gbk` / `unknown`。
    pub encoding: String,
    /// `unknown` 时的原始字节十六进制。
    pub raw_hex: Option<String>,
}

/// 条目名解码兜底：UTF-8（严格）→ GBK/CP936 → `unknown` + 原始十六进制。
///
/// **不静默跳过**：认不出编码时名字留空、原始字节十六进制留着，条目照样进列表。
pub fn decode_entry_name(raw: &[u8]) -> DecodedName {
    use encoding_rs::{GBK, UTF_8};
    // 第一档：严格 UTF-8。注意不是 from_utf8_lossy——那会把坏字节变成 U+FFFD，
    // 于是「编码认不出」被伪装成「名字里有个 ﻿」。
    if let Ok(text) = std::str::from_utf8(raw) {
        if !text.is_empty() {
            return DecodedName {
                name: text.to_string(),
                encoding: "utf-8".to_string(),
                raw_hex: None,
            };
        }
    }
    // 第二档：GBK / CP936（中文 Windows 压缩包的常见形态）。
    let (decoded, _, malformed) = GBK.decode(raw);
    if !malformed && !decoded.is_empty() {
        return DecodedName {
            name: decoded.to_string(),
            encoding: "gbk".to_string(),
            raw_hex: None,
        };
    }
    let _ = UTF_8;
    // 第三档：认不出。保留原始字节十六进制，让人还能人工核。
    DecodedName {
        name: String::new(),
        encoding: "unknown".to_string(),
        raw_hex: Some(hex::encode(raw)),
    }
}

// ── 精简分组 ────────────────────────────────────────────────────────────────

/// 带序号的精简分组序列。
///
/// 三条折叠规则的实现方式（追加规格 §1.2「按优先级叠加」）：
///
/// 1. **同父目录 / 同包内路径**是分组**键的组成部分**，不是单独一档折叠。
///    把整个目录折成一组在字面上最符合「同父目录者归一组」，但一个 200 份的
///    组说不出里面到底是什么，直接违反「用户要能看出这一组到底是什么」。
///    所以父目录在这里的作用是**边界**：任何组都不跨目录、不跨容器。
/// 2. **同前缀**是主折叠：`(父目录, 去序号/日期/版本后的词干)` 相同者成组。
/// 3. **同扩展名族**折前两条之后的残余，同样不跨目录。
///
/// 这一条解释已登记到 `docs/DOSSIER_ISSUES.md` L 节——规格的三种读法里只有
/// 这一种能同时满足「压缩序列长度」和「组内可见」。
pub fn group_entries(entries: &[DroppedEntry], attributions: &[Attribution]) -> Vec<FileGroup> {
    let mut groups: Vec<FileGroup> = Vec::new();
    let mut assigned: Vec<bool> = vec![false; entries.len()];

    // 规则 1 + 2：(父目录, 词干)。词干为空说明名字里没有可折叠的结构，
    // 留给规则 3。
    let mut by_stem: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if entry.is_dir {
            continue;
        }
        let stem = normalized_stem(entry);
        if stem.is_empty() {
            continue;
        }
        by_stem
            .entry((entry.parent_key(), stem))
            .or_default()
            .push(index);
    }
    let mut stems: Vec<((String, String), Vec<usize>)> = by_stem.into_iter().collect();
    stems.sort_by(|a, b| a.0.cmp(&b.0));
    for ((_parent, stem), mut indices) in stems {
        indices.sort_unstable();
        if indices.len() < 2 {
            continue; // 单条不成组：折它没有收益，反而多一层展开
        }
        for index in &indices {
            assigned[*index] = true;
        }
        groups.push(make_group(
            groups.len() + 1,
            "same_prefix",
            &format!("{stem}（同前缀 {} 份）", indices.len()),
            entries,
            &indices,
            attributions,
        ));
    }

    // 规则 3：同扩展名族残余。同样不跨目录。
    let mut by_extension: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if assigned[index] || entry.is_dir {
            continue;
        }
        by_extension
            .entry((entry.parent_key(), entry.extension()))
            .or_default()
            .push(index);
    }
    let mut extensions: Vec<((String, String), Vec<usize>)> = by_extension.into_iter().collect();
    extensions.sort_by(|a, b| a.0.cmp(&b.0));
    for ((parent, extension), mut indices) in extensions {
        indices.sort_unstable();
        if indices.len() < 2 {
            continue;
        }
        for index in &indices {
            assigned[*index] = true;
        }
        groups.push(make_group(
            groups.len() + 1,
            "same_extension",
            &format!(
                "{} 下其余 .{}（{} 份）",
                display_parent(&parent),
                if extension.is_empty() { "无扩展名" } else { &extension },
                indices.len()
            ),
            entries,
            &indices,
            attributions,
        ));
    }

    // 剩下的单条各自成组：宁可多一行，也不要把它藏进一个说不清的组里。
    for (index, entry) in entries.iter().enumerate() {
        if assigned[index] || entry.is_dir {
            continue;
        }
        groups.push(make_group(
            groups.len() + 1,
            "single",
            &entry_display_path(entry),
            entries,
            &[index],
            attributions,
        ));
    }

    // 折叠出来的组在前，单条在后；组内按标题稳定排序。
    groups.sort_by(|a, b| {
        let rank = |group: &FileGroup| match group.rule.as_str() {
            "same_prefix" => 0,
            "same_extension" => 1,
            _ => 2,
        };
        rank(a).cmp(&rank(b)).then_with(|| a.label.cmp(&b.label))
    });
    for (position, group) in groups.iter_mut().enumerate() {
        group.ordinal = position + 1;
    }
    groups
}

fn make_group(
    ordinal: usize,
    rule: &str,
    label: &str,
    entries: &[DroppedEntry],
    indices: &[usize],
    attributions: &[Attribution],
) -> FileGroup {
    let sample_paths = indices
        .iter()
        .take(3)
        .filter_map(|index| entries.get(*index))
        .map(entry_display_path)
        .collect();
    let mut level_counts: HashMap<String, usize> = HashMap::new();
    for index in indices {
        if let Some(attribution) = attributions.get(*index) {
            *level_counts.entry(attribution.level.clone()).or_insert(0) += 1;
        }
    }
    FileGroup {
        ordinal,
        rule: rule.to_string(),
        label: label.to_string(),
        sample_paths,
        count: indices.len(),
        entry_indices: indices.to_vec(),
        level_counts,
    }
}

/// 分组标题里显示的父目录。根下的文件父目录是空串，显示成「（根目录）」。
pub fn display_parent(parent: &str) -> String {
    let cleaned = parent.replace("::", " / ");
    if cleaned.is_empty() {
        "（根目录）".to_string()
    } else {
        cleaned
    }
}

/// 一条条目在界面上显示的路径。包内条目显示成「包名 :: 包内路径」。
pub fn entry_display_path(entry: &DroppedEntry) -> String {
    match (&entry.container_path, &entry.inner_path) {
        (Some(container), Some(inner)) => format!("{container} :: {inner}"),
        _ => entry.path.clone(),
    }
}

/// 从**文件名本身**读出一个年月，供 `01-时间类型分类索引/` 分组用。
///
/// 铁律 3（未知留空）在这里的边界：写进文件名的日期是**可观测证据**，与
/// mtime、当前位置、模型常识都无关，所以可以取；取不到就返回 `None`，
/// 调用方把它归到「未知日期」，**绝不拿 mtime 顶上**。
///
/// 认这五种写法（按出现顺序取第一个命中的）：
/// - `2026-01-05` / `2026.01.05` / `2026/01/05`
/// - `20260105`
/// - `2026年1月5日` / `2026年01月`
/// - `2026-01` / `2026.01`
/// - `2026年`
///
/// 返回值统一成 `YYYY-MM`。**不返回日**：阶段一没有证据判断这个日期是成文日、
/// 收发日还是提交日，把「日」单独拿出来会诱导阶段二按日排期，而那需要人判。
pub fn filename_date_hint(bare_name: &str) -> Option<String> {
    let chars: Vec<char> = bare_name.chars().collect();
    // 「2026年1月5日」「2026年01月」「2026年」——中文年月日在 ASCII 数字之外，
    // 单独一条路径处理。
    if let Some(hint) = chinese_year_month(&chars) {
        return Some(hint);
    }
    // ASCII 形态：扫描所有数字段，段间允许 - . / _ 四种分隔符（或没有）。
    let digits: Vec<(usize, usize)> = {
        let mut runs = Vec::new();
        let mut start = None;
        for (index, ch) in chars.iter().enumerate() {
            if ch.is_ascii_digit() {
                if start.is_none() {
                    start = Some(index);
                }
            } else if let Some(begin) = start.take() {
                runs.push((begin, index));
            }
        }
        if let Some(begin) = start {
            runs.push((begin, chars.len()));
        }
        runs
    };
    let is_separator = |ch: char| matches!(ch, '-' | '.' | '/' | '_');
    for (position, (begin, end)) in digits.iter().enumerate() {
        let run: String = chars[*begin..*end].iter().collect();
        if run.len() == 4 && (1900..=2100).contains(&run.parse::<u32>().unwrap_or(0)) {
            // 四位数年份。后面可以跟 -MM / -MM-DD，也可以单独一个年份。
            let mut month: Option<u32> = None;
            if let Some((next_begin, next_end)) = digits.get(position + 1) {
                let separated = *next_begin > *end
                    && chars[*end..*next_begin].iter().all(|ch| is_separator(*ch));
                if separated {
                    let value: String = chars[*next_begin..*next_end].iter().collect();
                    let parsed = value.parse::<u32>().unwrap_or(0);
                    if (1..=12).contains(&parsed) {
                        month = Some(parsed);
                    }
                }
            }
            return Some(match month {
                Some(month) => format!("{run}-{month:02}"),
                None => run.clone(),
            });
        }
        // `20260105`：8 位连续，前四位是年份、5-6 位是月份。
        if run.len() == 8 {
            let year: u32 = run[0..4].parse().unwrap_or(0);
            let month: u32 = run[4..6].parse().unwrap_or(0);
            let day: u32 = run[6..8].parse().unwrap_or(0);
            if (1900..=2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
            {
                return Some(format!("{year:04}-{month:02}"));
            }
        }
    }
    None
}

/// 中文年月日写法。`2026年1月5日` / `2026年01月` / `2026年`。
fn chinese_year_month(chars: &[char]) -> Option<String> {
    for (index, ch) in chars.iter().enumerate() {
        if *ch != '年' {
            continue;
        }
        // 往前收集连续数字作为年份。
        let mut begin = index;
        while begin > 0 && chars[begin - 1].is_ascii_digit() {
            begin -= 1;
        }
        let year: String = chars[begin..index].iter().collect();
        if year.len() != 4 {
            continue;
        }
        let parsed_year: u32 = year.parse().unwrap_or(0);
        if !(1900..=2100).contains(&parsed_year) {
            continue;
        }
        // 「年」之后如果紧跟 1-2 位数字再一个「月」，取月份；否则只有年。
        let mut cursor = index + 1;
        let month_start = cursor;
        while cursor < chars.len() && chars[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor > month_start && cursor < chars.len() && chars[cursor] == '月' {
            let month: String = chars[month_start..cursor].iter().collect();
            let parsed_month: u32 = month.parse().unwrap_or(0);
            if (1..=12).contains(&parsed_month) {
                return Some(format!("{year}-{parsed_month:02}"));
            }
        }
        return Some(year);
    }
    None
}

/// 去掉尾缀序号 / 日期 / 版本标记后的词干。
///
/// `001_委托书.pdf` → `委托书`；`报告_v1.pdf` → `报告`；
/// `起诉状_20260101.pdf` → `起诉状`；`说明(1).docx` → `说明`。
/// 认不出序号结构时返回整个词干——此时同前缀规则自然折不起来，交给扩展名规则。
pub fn normalized_stem(entry: &DroppedEntry) -> String {
    let bare = entry.bare_name();
    let stem = bare.rsplit_once('.').map(|(head, _)| head).unwrap_or(&bare);
    let mut current = stem.trim().to_string();
    loop {
        let before = current.clone();
        // 尾缀版本：_v1 / -v2 / v1.2 / 第2版 / 副本 / 最终版
        for suffix in [
            "_最终版", "-最终版", "最终版", "_定稿", "-定稿", "定稿", "_副本", "-副本", "副本",
        ] {
            if let Some(head) = current.strip_suffix(suffix) {
                current = head.trim_end_matches(['_', '-', ' ', '.']).to_string();
            }
        }
        if let Some(head) = strip_trailing_version(&current) {
            current = head;
        }
        if let Some(head) = strip_trailing_sequence(&current) {
            current = head;
        }
        if let Some(head) = strip_leading_sequence(&current) {
            current = head;
        }
        if current == before {
            break;
        }
    }
    if current.is_empty() {
        stem.to_string()
    } else {
        current
    }
}

/// 去掉尾部的 `_v1` / `-v2` / `v1.2` / ` 第2版`。
fn strip_trailing_version(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    for separator in ['_', '-', ' ', '(', '（'] {
        if let Some(position) = lower.rfind(separator) {
            let tail = lower[position + 1..].trim();
            if is_version_token(tail) {
                let head = text[..position].trim_end_matches(['_', '-', ' ', '(', '（']);
                if !head.is_empty() {
                    return Some(head.to_string());
                }
            }
        }
    }
    None
}

fn is_version_token(token: &str) -> bool {
    let token = token.trim_matches([')', '）', '.', ' ']);
    if token.is_empty() {
        return false;
    }
    let stripped = token.strip_prefix('v').unwrap_or(token);
    !stripped.is_empty()
        && stripped
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '.')
        && stripped.chars().any(|ch| ch.is_ascii_digit())
}

/// 去掉尾部的序号段：`_001` / `-12` / ` 3` / `（三）`。
fn strip_trailing_sequence(text: &str) -> Option<String> {
    let trimmed = text.trim_end();
    let chars: Vec<char> = trimmed.chars().collect();
    let cut = chars
        .iter()
        .rev()
        .take_while(|ch| ch.is_ascii_digit() || ch.is_whitespace() || **ch == '_' || **ch == '-')
        .count();
    if cut == 0 || cut >= chars.len() {
        return None;
    }
    // **数字段前面必须有分隔符。** 「起诉状_001」的 001 是序号，「起诉状2」的 2
    // 更可能是名字的一部分（「起诉状2」与「起诉状」未必同族）——砍错了会把两个
    // 不同的东西折成一组，而那正是精简序列最不该犯的错。
    let boundary = chars[chars.len() - cut - 1];
    if !matches!(boundary, '_' | '-' | ' ' | '\t' | '(' | '（') {
        return None;
    }
    // 按字符切，不按字节：词干里全是中文，按字节切会切在字符中间直接 panic。
    let head: String = chars[..chars.len() - cut].iter().collect();
    let head = head.trim_end_matches(['_', '-', ' ', '.', '(', '（']);
    if head.is_empty() {
        return None;
    }
    Some(head.to_string())
}

/// 去掉头部的序号段：`001_` / `01-` / `1.`。
fn strip_leading_sequence(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    let digits = trimmed
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let rest = &trimmed[digits..];
    let rest = rest.trim_start_matches(['_', '-', ' ', '.', '、']);
    if rest.is_empty() {
        return None;
    }
    Some(rest.to_string())
}

// ── 三级归属 ────────────────────────────────────────────────────────────────

/// 类别关键词。**只收确定无疑的词**：宁可不判，不要判错。
///
/// 每条 `(关键词, 类别)` 的命中都成为一条可展示的依据。两个不同类别同时命中
/// 时不是「猜一个」，而是走 `multiple_candidates` 或直接降为第三类。
const CATEGORY_KEYWORDS: &[(&str, &str)] = &[
    // 01-程序与官方文书
    ("受理通知书", "01-程序与官方文书"),
    ("审查意见", "01-程序与官方文书"),
    ("审查意见通知书", "01-程序与官方文书"),
    ("补正通知", "01-程序与官方文书"),
    ("授予专利权", "01-程序与官方文书"),
    ("驳回决定", "01-程序与官方文书"),
    ("受理", "01-程序与官方文书"),
    ("传票", "01-程序与官方文书"),
    ("庭审", "01-程序与官方文书"),
    ("开庭", "01-程序与官方文书"),
    ("裁定", "01-程序与官方文书"),
    ("判决", "01-程序与官方文书"),
    ("决定书", "01-程序与官方文书"),
    ("通知书", "01-程序与官方文书"),
    ("官文", "01-程序与官方文书"),
    // 02-我方提交与陈述
    ("意见陈述书", "02-我方提交与陈述"),
    ("陈述意见", "02-我方提交与陈述"),
    ("意见陈述", "02-我方提交与陈述"),
    ("答辩状", "02-我方提交与陈述"),
    ("代理词", "02-我方提交与陈述"),
    ("委托书", "02-我方提交与陈述"),
    ("权利要求书", "02-我方提交与陈述"),
    ("说明书", "02-我方提交与陈述"),
    ("答复", "02-我方提交与陈述"),
    ("申诉", "02-我方提交与陈述"),
    ("质证", "02-我方提交与陈述"),
    ("我方提交", "02-我方提交与陈述"),
    // 03-对方材料与证据
    ("对方", "03-对方材料与证据"),
    ("被申请人", "03-对方材料与证据"),
    ("被告", "03-对方材料与证据"),
    ("第三人", "03-对方材料与证据"),
    ("无效宣告请求", "03-对方材料与证据"),
    ("公证书", "03-对方材料与证据"),
    ("证据", "03-对方材料与证据"),
    ("跨案", "03-对方材料与证据"),
    // 04-内部研究与过程稿
    ("草稿", "04-内部研究与过程稿"),
    ("过程稿", "04-内部研究与过程稿"),
    ("内部", "04-内部研究与过程稿"),
    ("研究", "04-内部研究与过程稿"),
    ("备忘", "04-内部研究与过程稿"),
    ("分析", "04-内部研究与过程稿"),
    ("笔记", "04-内部研究与过程稿"),
    ("讨论", "04-内部研究与过程稿"),
    ("测算", "04-内部研究与过程稿"),
    ("draft", "04-内部研究与过程稿"),
    ("internal", "04-内部研究与过程稿"),
];

/// 目录名到类别的强映射。目录名是**结构性**证据，比文件名更可靠，
/// 但它只在没有与文件名冲突时单独定案。
const DIRECTORY_HINTS: &[(&str, &str)] = &[
    ("对方证据", "03-对方材料与证据"),
    ("对方材料", "03-对方材料与证据"),
    ("证据", "03-对方材料与证据"),
    ("官方", "01-程序与官方文书"),
    ("官文", "01-程序与官方文书"),
    ("程序", "01-程序与官方文书"),
    ("通知书", "01-程序与官方文书"),
    ("提交", "02-我方提交与陈述"),
    ("陈述", "02-我方提交与陈述"),
    ("我方", "02-我方提交与陈述"),
    ("过程稿", "04-内部研究与过程稿"),
    ("草稿", "04-内部研究与过程稿"),
    ("内部", "04-内部研究与过程稿"),
    ("研究", "04-内部研究与过程稿"),
    ("存疑", "99-存疑待核查"),
    ("待核查", "99-存疑待核查"),
    ("未分类", "99-存疑待核查"),
];

/// 没有信息量的默认文件名。命中这些**不产生任何证据**——
/// 它们只说明「这个文件从没被命名过」。
const MEANINGLESS_NAMES: &[&str] = &[
    "新建文档",
    "新建文本文档",
    "文档1",
    "文档 1",
    "工作表1",
    "未命名",
    "无标题",
    "untitled",
    "document1",
    "document 1",
    "scan",
    "scan_",
    "img_",
    "image",
    "截图",
    "图片",
    "临时",
    "temp",
    "tmp",
    "备份",
    "副本",
    "新建",
];

/// 时间类型线索。**判不出就 `unknown`**——不用 mtime 补（不变量 3）。
const TIME_TYPE_KEYWORDS: &[(&str, &str)] = &[
    ("提交日", "submitted"),
    ("递交", "submitted"),
    ("寄出", "submitted"),
    ("发文", "submitted"),
    ("收文", "received"),
    ("收到", "received"),
    ("受理", "received"),
    ("成文", "drafted"),
    ("起草", "drafted"),
    ("定稿日", "drafted"),
    ("撰写", "drafted"),
];

/// 程序阶段线索。没有证据时留空，不写「相关阶段」这类占位词。
const PROCESS_STAGE_KEYWORDS: &[(&str, &str)] = &[
    ("受理", "受理"),
    ("实审", "实质审查"),
    ("实质审查", "实质审查"),
    ("公开", "早期公开"),
    ("初审", "初步审查"),
    ("授权", "授权"),
    ("年费", "维持"),
    ("无效", "无效程序"),
    ("诉讼", "诉讼"),
    ("庭审", "庭审"),
    ("复审", "复审"),
    ("答复", "审查意见答复"),
];

/// 对全部条目做三级归属判定。
pub fn attribute_entries(entries: &[DroppedEntry]) -> Vec<Attribution> {
    entries
        .iter()
        .map(|entry| attribute_one(entry, Some(entries)))
        .collect()
}

/// 判定单条。
///
/// 顺序很重要：先收集**全部**证据，再看证据指向几个类别，最后才定级。
/// 反过来写（找到一个就返回）会漏掉冲突，而冲突不猜是硬约束。
pub fn attribute_one(entry: &DroppedEntry, entries: Option<&[DroppedEntry]>) -> Attribution {
    // 压缩包本身：直接第一类，归属保留区。透视结果另外算条目。
    if entry.container_path.is_none() && entry.container_depth == 0 {
        let lower = entry.bare_name().to_ascii_lowercase();
        if lower.ends_with(".zip")
            || UNSUPPORTED_CONTAINER_EXTENSIONS
                .iter()
                .any(|ext| lower.ends_with(&format!(".{ext}")))
        {
            return Attribution {
                level: "confirmed".to_string(),
                confidence: "certain".to_string(),
                suggested_category: Some("05-原始压缩包与交付集合保留区".to_string()),
                candidates: vec![AttributionCandidate {
                    category: "05-原始压缩包与交付集合保留区".to_string(),
                    reason: "压缩包/交付集合按追加规格 §2.2(3) 原样进保留区，不拆包不改名不重组"
                        .to_string(),
                }],
                evidence: vec![format!("{} 是压缩包", entry.bare_name())],
                conflict: None,
                time_type: "unknown".to_string(),
                process_stage_hint: None,
            };
        }
    }

    // **名字证据与目录证据必须分开收集。** 早期实现把目录名也并进 context 一起搜，
    // 于是「乙案/对方证据/材料一.pdf」会因为路径里含「对方」而判成第一类——
    // 目录名本该是第二类的关联推断依据，混在一起就既看不出冲突、也看不出依据。
    let bare = entry.bare_name();
    let bare_lower = bare.to_ascii_lowercase();
    let parent = entry.parent_key();
    // 包内条目：包内目录名同样是结构性证据，但它属于"目录"那一侧。
    let inner_dir = entry
        .inner_path
        .as_deref()
        .and_then(|inner| inner.rsplit_once('/').map(|(head, _)| head))
        .unwrap_or("")
        .to_string();
    // 时间/阶段线索可以从整条路径找——它们不参与类别冲突判定。
    let context = entry.context_text();

    // 默认名不产生证据。
    let meaningless = MEANINGLESS_NAMES.iter().any(|name| {
        bare_lower == name.to_ascii_lowercase()
            || bare_lower.starts_with(&format!("{}_", name.to_ascii_lowercase()))
            || bare_lower == format!("{}1", name.to_ascii_lowercase())
    });

    // 文件名证据：只搜**文件名本身**。
    let mut name_hits: Vec<AttributionCandidate> = Vec::new();
    if !meaningless {
        for (keyword, category) in CATEGORY_KEYWORDS {
            if bare.contains(keyword) {
                let reason = format!("文件名含「{keyword}」");
                if !name_hits
                    .iter()
                    .any(|candidate| candidate.category == *category)
                {
                    name_hits.push(AttributionCandidate {
                        category: (*category).to_string(),
                        reason,
                    });
                }
            }
        }
    }

    // 目录名证据。目录名与文件名分开收集——冲突要能说清是哪两边冲突。
    // 包内条目把容器路径与包内目录都算目录证据：装证据的包，包名也是证据。
    let mut dir_hits: Vec<AttributionCandidate> = Vec::new();
    let mut dir_scopes: Vec<String> = Vec::new();
    if !parent.is_empty() {
        dir_scopes.push(parent.replace("::", " "));
    }
    if !inner_dir.is_empty() {
        dir_scopes.push(inner_dir.clone());
    }
    for scope in &dir_scopes {
        for (keyword, category) in DIRECTORY_HINTS {
            if scope.contains(keyword) {
                let reason = format!("所在目录名含「{keyword}」");
                if !dir_hits.iter().any(|hit| hit.category == *category) {
                    dir_hits.push(AttributionCandidate {
                        category: (*category).to_string(),
                        reason,
                    });
                }
            }
        }
    }

    // 兄弟/相邻序号证据：同组里其它条目的强命中，作为关联推断的依据。
    let sibling_categories = match entries {
        Some(all) => sibling_categories_for(entry, all),
        None => Vec::new(),
    };
    let sibling_hits: Vec<AttributionCandidate> = sibling_categories
        .iter()
        .map(|(category, count)| AttributionCandidate {
            category: category.clone(),
            reason: format!("同组有 {count} 个文件指向同一类别（兄弟/相邻序号关联）"),
        })
        .collect();

    let time_type = TIME_TYPE_KEYWORDS
        .iter()
        .find(|(keyword, _)| context.contains(keyword))
        .map(|(_, value)| (*value).to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let process_stage_hint = PROCESS_STAGE_KEYWORDS
        .iter()
        .find(|(keyword, _)| context.contains(keyword))
        .map(|(_, value)| (*value).to_string());

    // ── 汇总定级 ──
    //
    // 第一类：文件名明确命中，且**只有一个**类别。
    //
    // 注意这里**不把「文件名与目录名不一致」当成冲突**。追加规格 §3.1 的
    // 「冲突不猜」字面上只覆盖「目录名指向 A、兄弟文件指向 B」。文件名是
    // 关于这份文件本身最直接的证据，目录名是关于来处；一份叫「陈述意见」的
    // 文件装在「对方证据」目录里，按规格文件名赢。这条读法已登记到 ISSUES L 节。
    if name_hits.len() == 1 {
        let candidate = name_hits.into_iter().next().unwrap();
        return Attribution {
            level: "confirmed".to_string(),
            confidence: "certain".to_string(),
            suggested_category: Some(candidate.category.clone()),
            candidates: vec![candidate],
            evidence: collect_evidence(&dir_hits, &sibling_hits, &entry.bare_name()),
            conflict: None,
            time_type,
            process_stage_hint,
        };
    }

    // 文件名命中多个类别 → 候选并列。有目录名或兄弟文件给出高概率主选时用
    // `likely`，否则 `multiple_candidates`（第二类子形态，不丢）。
    if name_hits.len() > 1 {
        let winner = pick_winner(&name_hits, &dir_hits, &sibling_hits);
        let (confidence, suggested) = match &winner {
            Some(candidate) => (
                "likely".to_string(),
                Some(candidate.category.clone()),
            ),
            None => ("multiple_candidates".to_string(), None),
        };
        return Attribution {
            level: "inferred_likely".to_string(),
            confidence,
            suggested_category: suggested,
            candidates: name_hits.clone(),
            evidence: collect_evidence(&dir_hits, &sibling_hits, &bare),
            conflict: Some(format!(
                "文件名同时命中 {} 个类别：{}",
                name_hits.len(),
                name_hits
                    .iter()
                    .map(|candidate| candidate.category.clone())
                    .collect::<Vec<_>>()
                    .join("、")
            )),
            time_type,
            process_stage_hint,
        };
    }

    // 文件名没命中：靠目录名 / 兄弟文件推断（第二类）。
    if !dir_hits.is_empty() || !sibling_hits.is_empty() {
        let combined: Vec<AttributionCandidate> = dir_hits
            .iter()
            .chain(sibling_hits.iter())
            .cloned()
            .collect();
        let distinct = distinct_categories(&combined);
        // **冲突不猜**：目录名与兄弟文件指向不同类别时不选一个，降到第三类。
        if distinct.len() > 1 && dir_hits.len() == 1 && sibling_hits.len() == 1 {
            return Attribution {
                level: "doubtful".to_string(),
                confidence: "no_evidence".to_string(),
                suggested_category: None,
                candidates: combined,
                evidence: collect_evidence(&dir_hits, &sibling_hits, &bare),
                conflict: Some(format!(
                    "目录名指向 {}，同组文件指向 {}：冲突，不猜",
                    dir_hits[0].category, sibling_hits[0].category
                )),
                time_type,
                process_stage_hint,
            };
        }
        let winner = pick_winner(&combined, &[], &[]);
        let (confidence, suggested) = match &winner {
            Some(candidate) if distinct.len() == 1 => (
                "likely".to_string(),
                Some(candidate.category.clone()),
            ),
            Some(candidate) => (
                "multiple_candidates".to_string(),
                Some(candidate.category.clone()),
            ),
            None => ("multiple_candidates".to_string(), None),
        };
        return Attribution {
            level: "inferred_likely".to_string(),
            confidence,
            suggested_category: suggested,
            candidates: combined,
            evidence: collect_evidence(&dir_hits, &sibling_hits, &bare),
            conflict: None,
            time_type,
            process_stage_hint,
        };
    }

    // 什么证据都没有 → 第三类。
    Attribution {
        level: "doubtful".to_string(),
        confidence: "no_evidence".to_string(),
        suggested_category: None,
        candidates: Vec::new(),
        evidence: if meaningless {
            vec![format!("「{bare}」是没有信息量的默认文件名")]
        } else {
            vec!["文件名、目录名与邻近关联均不足以判定".to_string()]
        },
        conflict: None,
        time_type,
        process_stage_hint,
    }
}

fn distinct_categories(candidates: &[AttributionCandidate]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for candidate in candidates {
        if !out.contains(&candidate.category) {
            out.push(candidate.category.clone());
        }
    }
    out
}

fn collect_evidence(
    dir_hits: &[AttributionCandidate],
    sibling_hits: &[AttributionCandidate],
    bare: &str,
) -> Vec<String> {
    let mut evidence: Vec<String> = dir_hits
        .iter()
        .map(|candidate| candidate.reason.clone())
        .collect();
    evidence.extend(
        sibling_hits
            .iter()
            .map(|candidate| candidate.reason.clone()),
    );
    if evidence.is_empty() {
        evidence.push(format!("文件名「{bare}」明确匹配"));
    }
    evidence
}

/// 从若干组候选里挑高概率主选：目录名优先，其次兄弟文件。
fn pick_winner(
    primary: &[AttributionCandidate],
    dir_hits: &[AttributionCandidate],
    sibling_hits: &[AttributionCandidate],
) -> Option<AttributionCandidate> {
    for group in [dir_hits, sibling_hits] {
        if group.len() == 1 {
            let category = &group[0].category;
            if primary
                .iter()
                .any(|candidate| &candidate.category == category)
            {
                return Some(group[0].clone());
            }
        }
    }
    None
}

/// 同组（同父目录 + 同词干）里其它条目给出的类别线索。
fn sibling_categories_for(
    entry: &DroppedEntry,
    entries: &[DroppedEntry],
) -> Vec<(String, usize)> {
    let stem = normalized_stem(entry);
    let parent = entry.parent_key();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for other in entries {
        if other.is_dir {
            continue;
        }
        if other.parent_key() != parent {
            continue;
        }
        if entry_display_path(other) == entry_display_path(entry) {
            continue;
        }
        // 同词干，或序号相邻（001 / 002 这类）——两者都算关联。
        let same_stem = normalized_stem(other) == stem && !stem.is_empty();
        let adjacent = sequences_adjacent(&entry.bare_name(), &other.bare_name());
        if !same_stem && !adjacent {
            continue;
        }
        let attribution = attribute_shallow(other);
        if let Some(category) = attribution.suggested_category {
            *counts.entry(category).or_insert(0) += 1;
        }
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// 两个文件名里的序号是否相邻（差 1）。序号认不出时返回 false。
fn sequences_adjacent(left: &str, right: &str) -> bool {
    let a = leading_sequence(left);
    let b = leading_sequence(right);
    match (a, b) {
        (Some(a), Some(b)) => a.abs_diff(b) == 1,
        _ => false,
    }
}

fn leading_sequence(name: &str) -> Option<u32> {
    let stem = name.rsplit_once('.').map(|(head, _)| head).unwrap_or(name);
    let digits: String = stem
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        // 也认一下 `xxx_001.pdf` 这种中段序号。
        let tail: String = stem
            .rsplit(['_', '-', ' '])
            .next()
            .unwrap_or("")
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect();
        if tail.is_empty() {
            return None;
        }
        return tail.parse().ok();
    }
    digits.parse().ok()
}

/// 兄弟推断用的**浅**判定：只看文件名与目录名，不看兄弟。
///
/// 必须浅：如果兄弟也去问它的兄弟，一棵大树会指数级展开，而且 A 的依据
/// 会依赖 B 的依据、B 又依赖 A——循环论证，最后谁都不算有依据。
fn attribute_shallow(entry: &DroppedEntry) -> Attribution {
    attribute_one(entry, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sandbox(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("casy-triage-{name}-{}", crate::db::new_id()));
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn write(dir: &Path, relative: &str, bytes: &[u8]) {
        let path = dir.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
    }

    fn scan_of(dir: &Path) -> TriageScan {
        scan_dropped_tree(dir, &ScanOptions::default()).unwrap()
    }

    fn entry_named<'a>(scan: &'a TriageScan, name: &str) -> &'a DroppedEntry {
        scan.entries
            .iter()
            .find(|entry| entry.display_name == name || entry.bare_name() == name)
            .unwrap_or_else(|| panic!("找不到条目 {name}"))
    }

    fn index_of(scan: &TriageScan, name: &str) -> usize {
        scan.entries
            .iter()
            .position(|entry| entry_display_path(entry).ends_with(name))
            .unwrap_or_else(|| panic!("找不到条目 {name}"))
    }

    /// 造一个 zip。`entries` 是 `(包内路径, 字节)`。
    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        use zip::write::FileOptions;
        use zip::ZipWriter;
        let file = fs::File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        for (name, bytes) in entries {
            writer.start_file(*name, FileOptions::default()).unwrap();
            std::io::Write::write_all(&mut writer, bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    /// 把一个 zip 的所有「常规用途标志位」的第 0 位（加密）置起来。
    ///
    /// 数据仍是明文，但 zip crate 会据此判定为加密并不再给密码时报
    /// PASSWORD_REQUIRED——正是 `inspect_zip` 要走的那个分支。
    /// 比手写 ZipCrypto 可靠：我们想测的是「casy 怎么对待加密包」，
    /// 不是「我们会不会实现 ZipCrypto」。
    fn mark_encrypted(path: &Path) {
        let mut bytes = fs::read(path).unwrap();
        // 本地文件头 PK\x03\x04：signature(4) + version(2) + flags(2)
        let mut position = 0;
        while let Some(found) = find(&bytes, &[0x50, 0x4B, 0x03, 0x04], position) {
            bytes[found + 6] |= 0x01;
            position = found + 4;
        }
        // 中央目录记录 PK\x01\x02：signature(4) + version_made_by(2) + version_needed(2) + flags(2)
        position = 0;
        while let Some(found) = find(&bytes, &[0x50, 0x4B, 0x01, 0x02], position) {
            bytes[found + 8] |= 0x01;
            position = found + 4;
        }
        fs::write(path, bytes).unwrap();
    }

    fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
        haystack
            .windows(needle.len())
            .skip(from)
            .position(|window| window == needle)
            .map(|offset| offset + from)
    }

    // ── 自检 2：压缩包透视 ────────────────────────────────────────────────

    #[test]
    fn a_zip_is_transparent_not_just_registered_by_name() {
        let base = sandbox("zip-basic");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        write(&tree, "甲案/对方证据/证据一.pdf", b"evidence");
        make_zip(&tree.join("材料包.zip"), &[
            ("委托书.pdf", b"poa"),
            ("子目录/附图.pdf", b"figure"),
        ]);

        let scan = scan_of(&tree);
        let paths: Vec<String> = scan
            .entries
            .iter()
            .map(entry_display_path)
            .collect();
        // 包本身登记，包内条目也要进序列——不能遇到压缩包只记一个包名就停止。
        assert!(paths.iter().any(|path| path == "材料包.zip"), "{paths:?}");
        assert!(
            paths.iter().any(|path| path.ends_with("材料包.zip :: 委托书.pdf")),
            "包内条目必须进带序号的精简分组序列：{paths:?}"
        );
        assert!(
            paths.iter().any(|path| path.ends_with("子目录/附图.pdf")),
            "包内子目录条目也要进：{paths:?}"
        );
        // 包内条目带 container_path + inner_path，与包外文件走同一套三级归属。
        let inner = entry_named(&scan, "委托书.pdf");
        assert_eq!(inner.container_path.as_deref(), Some("材料包.zip"));
        assert_eq!(inner.inner_path.as_deref(), Some("委托书.pdf"));
        // 委托书 → 第一类，说明包内条目走的是同一套判定。
        assert_eq!(scan.attributions[index_of(&scan, "委托书.pdf")].level, "confirmed");
    }

    #[test]
    fn a_gbk_entry_name_is_decoded_rather_than_left_as_mojibake() {
        // 「委托书.pdf」的 GBK 字节。zip 0.6 对没有 UTF-8 标志位的条目按 CP437
        // 解码，中文 Windows 压出来的包会变成乱码——而文件名正是归属推断的证据。
        let gbk: &[u8] = &[0xCE, 0xAF, 0xCD, 0xD0, 0xCA, 0xE9, 0x2E, 0x70, 0x64, 0x66];
        let decoded = decode_entry_name(gbk);
        assert_eq!(decoded.encoding, "gbk");
        assert_eq!(decoded.name, "委托书.pdf");
        assert!(decoded.raw_hex.is_none());
    }

    #[test]
    fn an_undecodable_entry_name_is_kept_as_unknown_with_raw_hex() {
        // 0xFF 在 GBK / GB18030 里根本不是合法字节（既不是 ASCII、不是单字节
        // 扩展、也不是前导），在 UTF-8 里也不是——**两边都认不出**，才验得到
        // 第三档。
        //
        // 这里踩过两个坑，都记下来免得后人再踩：
        // - 0x80 不行：CP936 把 0x80 单射成欧元号，GBK 会「认出来」；
        // - `[0x81, 0x30, 0x81, 0x30]` 也不行：0x81 0x30 0x81 0x30 是合法的
        //   GB18030 **四字节**序列（映射到 U+0080），encoding_rs 的 GBK 解码器
        //   认 GB18030，于是又不 malformed 了。
        let junk: &[u8] = &[0xFF, 0xFF];
        let decoded = decode_entry_name(junk);
        assert_eq!(decoded.encoding, "unknown");
        assert!(decoded.name.is_empty(), "认不出就留空，不放一个 U+FFFD 冒充");
        assert_eq!(decoded.raw_hex.as_deref(), Some(hex::encode(junk).as_str()));
    }

    #[test]
    fn utf8_names_are_decoded_strictly_not_lossily() {
        let decoded = decode_entry_name("意见陈述书.pdf".as_bytes());
        assert_eq!(decoded.encoding, "utf-8");
        assert_eq!(decoded.name, "意见陈述书.pdf");
        // 严格 UTF-8：名字里出现坏字节时**不许**走 from_utf8_lossy——那会把坏
        // 字节换成 U+FFFD，于是「编码认不出」被伪装成「名字里有个 ﻿」，
        // 而这样一个名字会照样通过后面的断言、悄悄进入分组序列。
        // 这里用「法.pdf」前面多一个坏字节：GBK 也不认，正好两边都失败。
        let broken: &[u8] = &[0xC4, 0xFA, 0xFF, 0x2E, 0x70, 0x64, 0x66];
        let fallback = decode_entry_name(broken);
        assert_ne!(fallback.encoding, "utf-8");
        assert!(
            !fallback.name.contains('\u{FFFD}'),
            "不许用 U+FFFD 冒充名字：{:?}",
            fallback.name
        );
    }

    #[test]
    fn an_encrypted_entry_is_recorded_with_a_reason_and_never_cracked() {
        let base = sandbox("encrypted");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        let zip_path = tree.join("加密包.zip");
        make_zip(&zip_path, &[("普通.pdf", b"plain"), ("密件.pdf", b"secret")]);
        mark_encrypted(&zip_path);

        let scan = scan_of(&tree);
        let encrypted: Vec<&DroppedEntry> =
            scan.entries.iter().filter(|entry| entry.encrypted).collect();
        assert!(!encrypted.is_empty(), "加密条目必须被记下来");
        for entry in encrypted {
            assert_eq!(entry.restricted.as_deref(), Some("encrypted"));
            assert!(entry.note.as_deref().unwrap_or("").contains("不尝试破解"));
        }
        // 名字还在：加密不等于不存在。
        assert!(scan.entries.iter().any(|entry| entry.bare_name() == "密件.pdf"));
    }

    #[test]
    fn nested_zips_are_read_to_depth_two_and_the_third_layer_is_marked() {
        let base = sandbox("nested");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        // 第 3 层的包。
        let level3 = base.join("level3.zip");
        make_zip(&level3, &[("最深层.pdf", b"deepest")]);
        // 第 2 层的包里装着第 3 层的包。
        let level2_bytes = {
            let buffer = Vec::new();
            let cursor = std::io::Cursor::new(buffer);
            let mut writer = zip::ZipWriter::new(cursor);
            writer
                .start_file("level3.zip", zip::write::FileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut writer, &fs::read(&level3).unwrap()).unwrap();
            writer.finish().unwrap().into_inner()
        };
        let level2 = base.join("level2.zip");
        {
            let file = fs::File::create(&level2).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file("level2.zip", zip::write::FileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut writer, &level2_bytes).unwrap();
            writer.finish().unwrap();
        }
        fs::rename(&level2, tree.join("材料包.zip")).unwrap();

        let scan = scan_of(&tree);
        let depth_exceeded = scan
            .entries
            .iter()
            .find(|entry| entry.restricted.as_deref() == Some("depth_exceeded"));
        assert!(
            depth_exceeded.is_some(),
            "第 3 层必须记 depth_exceeded，不能静默跳过"
        );
        // 第 2 层被透视了：它的 note 说明看到了第 2 层。
        let nested = scan
            .entries
            .iter()
            .find(|entry| entry.restricted.as_deref() == Some("nested"));
        assert!(nested.is_some(), "第 2 层的包必须被透视");
        assert!(nested.unwrap().note.as_deref().unwrap_or("").contains("第 2 层"));
        // 最深层那条因为第 3 层不再看，所以只以 depth_exceeded 的形式出现一次。
        assert!(!scan
            .entries
            .iter()
            .any(|entry| entry.bare_name() == "最深层.pdf" && entry.restricted.is_none()));
    }

    #[test]
    fn a_zip_bomb_is_stopped_by_declared_size_before_any_decompression() {
        let base = sandbox("bomb");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        // 声明一个超过上限的大小。zip crate 的中央目录里的 size 是可信的声明值，
        // 而我们在读之前就按它累计——所以这里不需要真的造 8 GiB 数据。
        //
        // 注意不能直接写 u32::MAX：0xFFFFFFFF 在 zip 里是 ZIP64 的哨兵值，
        // zip crate 会改道去 extra field 读真正的 8 字节长度，测的就不是
        // 「按声明大小累计」了。所以每条都写一个**足够大但不是哨兵**的值，
        // 靠条数把累计值顶过上限。
        let zip_path = tree.join("炸弹.zip");
        make_zip(
            &zip_path,
            &[
                ("a.pdf", b"x"),
                ("b.pdf", b"y"),
                ("c.pdf", b"z"),
                ("d.pdf", b"w"),
                ("e.pdf", b"v"),
            ],
        );
        let near_max = 0x7FFF_FFF0_u32; // ≈ 2 GiB，5 条 ≈ 10 GiB > 8 GiB 上限
        let mut bytes = fs::read(&zip_path).unwrap();
        let mut position = 0;
        while let Some(central) = find(&bytes, &[0x50, 0x4B, 0x01, 0x02], position) {
            // 中央目录记录：signature(4)+version_made_by(2)+version_needed(2)+flags(2)
            //               +method(2)+time(2)+date(2)+crc(4)+compressed(4)+uncompressed(4)
            let size_field = central + 24;
            bytes[size_field..size_field + 4].copy_from_slice(&near_max.to_le_bytes());
            position = central + 4;
        }
        fs::write(&zip_path, bytes).unwrap();

        let scan = scan_of(&tree);
        let stopped = scan
            .entries
            .iter()
            .find(|entry| entry.restricted.as_deref() == Some("total_exceeded"));
        assert!(stopped.is_some(), "超过解压总量上限必须停下并记录");
        assert!(stopped
            .unwrap()
            .note
            .as_deref()
            .unwrap_or("")
            .contains("zip bomb"));
        // 已读出的部分仍在——不能因为超限就把前面读到的也丢掉。
        assert!(scan
            .entries
            .iter()
            .any(|entry| entry.bare_name() == "a.pdf"));
    }

    #[test]
    fn an_unsupported_container_is_registered_by_name_with_a_clear_reason() {
        let base = sandbox("rar");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        write(&tree, "交付.rar", b"not-a-real-rar");
        write(&tree, "归档.7z", b"not-a-real-7z");

        let scan = scan_of(&tree);
        for name in ["交付.rar", "归档.7z"] {
            let entry = entry_named(&scan, name);
            assert_eq!(entry.restricted.as_deref(), Some("unsupported_container"));
            assert!(entry
                .note
                .as_deref()
                .unwrap_or("")
                .contains("暂不支持透视"));
        }
        assert_eq!(scan.restricted_container_count, 2);
    }

    // ── 自检 2：三级归属 ─────────────────────────────────────────────────

    #[test]
    fn the_three_levels_map_onto_dossier_intake_confidence() {
        let base = sandbox("levels");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        // 第一类：文件名明确匹配，唯一命中。
        write(&tree, "甲案/受理通知书.pdf", b"official");
        // 第二类：文件名不明确，靠目录名 + 兄弟文件。
        write(&tree, "乙案/对方证据/材料一.pdf", b"a");
        write(&tree, "乙案/对方证据/材料二.pdf", b"b");
        // 第三类：无意义命名，目录也没有信息。
        write(&tree, "丙案/新建文档.docx", b"blank");

        let scan = scan_of(&tree);
        let official = scan.attributions[index_of(&scan, "受理通知书.pdf")].clone();
        assert_eq!(official.level, "confirmed");
        assert_eq!(official.confidence, "certain");
        assert_eq!(
            official.suggested_category.as_deref(),
            Some("01-程序与官方文书")
        );

        let material = scan.attributions[index_of(&scan, "材料一.pdf")].clone();
        assert_eq!(material.level, "inferred_likely");
        assert!(
            material.confidence == "likely" || material.confidence == "multiple_candidates",
            "第二类子形态 multiple_candidates 不许被丢掉，实际 {:?}",
            material.confidence
        );
        assert!(!material.evidence.is_empty(), "推断依据必须可展示");
        assert!(material
            .evidence
            .iter()
            .any(|reason| reason.contains("对方证据")),
            "依据要说清是目录名给的：{:?}",
            material.evidence
        );

        let blank = scan.attributions[index_of(&scan, "新建文档.docx")].clone();
        assert_eq!(blank.level, "doubtful");
        assert_eq!(blank.confidence, "no_evidence");
        assert!(blank.suggested_category.is_none(), "第三类不给建议归属");
    }

    #[test]
    fn conflicting_evidence_drops_to_the_third_level_without_guessing() {
        // 目录名说「对方证据」，同组兄弟文件的强命中说「我方陈述」→ 冲突，降第三类。
        let base = sandbox("conflict");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        write(&tree, "冲突/对方证据/001_陈述意见.pdf", b"a");
        write(&tree, "冲突/对方证据/002_材料.pdf", b"b");

        let scan = scan_of(&tree);
        // 002_材料.pdf 没有文件名证据，只有目录（对方证据→03）与兄弟（陈述意见→02）
        // 两个互相矛盾的来源 → 追加规格 §3.1 边界 3 的原文情形，必须降到第三类。
        let material = scan.attributions[index_of(&scan, "002_材料.pdf")].clone();
        assert_eq!(
            material.level, "doubtful",
            "目录与兄弟冲突时必须降到第三类，不能猜一个：{:?}",
            material.candidates
        );
        assert!(
            material.conflict.is_some(),
            "冲突必须写出来，不能只降级不说明为什么"
        );
        assert!(
            material.suggested_category.is_none(),
            "第三类不给建议归属"
        );
        // 001_陈述意见.pdf 的文件名本身是强命中。追加规格 §3.1 边界 3 的「冲突不猜」
        // 字面上只覆盖「目录名指向 A、兄弟文件指向 B」，所以这里按字面执行：
        // 文件名赢。这条读法登记在 docs/DOSSIER_ISSUES.md L 节。
        let statement = scan.attributions[index_of(&scan, "001_陈述意见.pdf")].clone();
        assert_eq!(statement.level, "confirmed");
        assert_eq!(
            statement.suggested_category.as_deref(),
            Some("02-我方提交与陈述")
        );
    }

    #[test]
    fn an_inferred_attribution_never_lands_on_disk_by_itself() {
        // 第二类的硬约束：推断永不自动落盘。这个模块只产出 Attribution，
        // 没有任何写文件的调用——用「函数签名里没有路径写入」来钉住它。
        let base = sandbox("no-auto-land");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        write(&tree, "乙案/对方证据/材料一.pdf", b"a");
        let before = fingerprint(&tree);
        let scan = scan_of(&tree);
        assert_eq!(before, fingerprint(&tree), "判定阶段不许写任何字节");
        assert!(scan.note.contains("只读"));
    }

    // ── 精简分组 ─────────────────────────────────────────────────────────

    #[test]
    fn groups_fold_by_directory_then_prefix_then_extension_without_crossing_directories() {
        let base = sandbox("groups");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        // 规则 2（同前缀）：去掉尾缀序号后词干相同。
        write(&tree, "甲案/001_委托书.pdf", b"a");
        write(&tree, "甲案/002_委托书.pdf", b"b");
        // 规则 3（同扩展名残余）：同目录、同扩展名，但**词干不可折叠**——
        // 「scan」与「新建文档」去掉序号/日期/版本后仍是两个不同的词干。
        // 这两个词干各自只有一条，所以规则 2 折不起来，正好留给规则 3。
        write(&tree, "甲案/scan_001.pdf", b"d");
        write(&tree, "甲案/新建文档.pdf", b"e");
        // 另一个目录：不许被跨目录折进来。
        write(&tree, "乙案/003_委托书.pdf", b"c");

        let scan = scan_of(&tree);
        let rules: Vec<&str> = scan.groups.iter().map(|group| group.rule.as_str()).collect();
        assert!(rules.contains(&"same_prefix"), "同前缀要折：{rules:?}");
        assert!(rules.contains(&"same_extension"), "同扩展名残余要折：{rules:?}");
        // 规则 1（同父目录）是分组键的**边界**：任何一组里的条目必须同父目录。
        // 用「组内是否同父目录」断言，而不是在组名里找目录名——组名是给人看的
        // 文案，拿文案当不变量太脆。
        for group in &scan.groups {
            let parents: Vec<String> = group
                .entry_indices
                .iter()
                .map(|index| scan.entries[*index].parent_key())
                .collect();
            assert!(
                parents.windows(2).all(|pair| pair[0] == pair[1]),
                "不许跨目录折：{} 的条目来自 {:?}",
                group.label,
                parents
            );
        }
        // 序号连续且从 1 开始。
        for (position, group) in scan.groups.iter().enumerate() {
            assert_eq!(group.ordinal, position + 1, "序号必须从 1 连续");
        }
        // 组内文件数与路径样例可见。
        for group in &scan.groups {
            assert_eq!(group.count, group.entry_indices.len());
            assert!(!group.sample_paths.is_empty(), "路径样例必须可见");
        }
        // 组名要能说出这一组到底是什么：同前缀组的组名里带词干与份数。
        let prefix_group = scan.groups.iter().find(|g| g.rule == "same_prefix").unwrap();
        assert!(prefix_group.label.contains("委托书"), "{}", prefix_group.label);
        assert!(prefix_group.label.contains('2'), "{}", prefix_group.label);
        assert_eq!(prefix_group.count, 2);
        // 同扩展名组把甲案剩下那两份 PDF 折在一起，且不含 001/002。
        let extension_group = scan
            .groups
            .iter()
            .find(|g| g.rule == "same_extension")
            .unwrap();
        assert_eq!(extension_group.count, 2);
        assert!(extension_group
            .sample_paths
            .iter()
            .all(|path| path.starts_with("甲案/")));
    }

    #[test]
    fn normalized_stem_strips_sequence_date_and_version_markers() {
        let entry = |name: &str| DroppedEntry {
            path: name.to_string(),
            container_path: None,
            inner_path: None,
            display_name: name.to_string(),
            name_encoding: "utf-8".to_string(),
            raw_name_hex: None,
            size: None,
            is_dir: false,
            encrypted: false,
            restricted: None,
            note: None,
            container_depth: 0,
        };
        assert_eq!(normalized_stem(&entry("001_委托书.pdf")), "委托书");
        assert_eq!(normalized_stem(&entry("002_委托书.pdf")), "委托书");
        assert_eq!(normalized_stem(&entry("报告_v1.pdf")), "报告");
        assert_eq!(normalized_stem(&entry("报告_v2.pdf")), "报告");
        assert_eq!(normalized_stem(&entry("起诉状_20260101.pdf")), "起诉状");
        assert_eq!(normalized_stem(&entry("说明书_最终版.docx")), "说明书");
        assert_eq!(normalized_stem(&entry("答复(1).pdf")), "答复");
        // 没有序号结构的名字原样留下——同前缀规则自然折不起来。
        assert_eq!(normalized_stem(&entry("权利要求书.pdf")), "权利要求书");
        // 没有分隔符的数字不砍：「起诉状2」与「起诉状」未必同族。
        assert_eq!(normalized_stem(&entry("起诉状2.pdf")), "起诉状2");
    }

    // ── 只读 ─────────────────────────────────────────────────────────────

    #[test]
    fn scanning_never_writes_to_the_source_tree() {
        let base = sandbox("readonly");
        let tree = base.join("tree");
        fs::create_dir_all(&tree).unwrap();
        write(&tree, "甲案/a.pdf", b"payload");
        make_zip(&tree.join("包.zip"), &[("x.pdf", b"x")]);

        let before = fingerprint(&tree);
        let _ = scan_of(&tree);
        let after = fingerprint(&tree);
        assert_eq!(before, after, "扫描必须全程只读：条目数、大小、mtime 都不许变");
    }

    fn fingerprint(dir: &Path) -> Vec<(String, u64, i64)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            let Ok(reader) = fs::read_dir(&current) else {
                continue;
            };
            for entry in reader.flatten() {
                let path = entry.path();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_dir() {
                    stack.push(path);
                    continue;
                }
                let metadata = fs::symlink_metadata(&path).unwrap();
                let mtime = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|elapsed| elapsed.as_millis() as i64)
                    .unwrap_or_default();
                out.push((
                    path.strip_prefix(dir).unwrap().to_string_lossy().to_string(),
                    metadata.len(),
                    mtime,
                ));
            }
        }
        out.sort();
        out
    }
}
