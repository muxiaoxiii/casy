//! 任务 09 §5：标准案卷核心骨架的阶段一实体组织，以及阶段二派生。
//!
//! 依据：`ADDENDUM_FOLDER_INTAKE_SKELETON.md` §5；双跑道分工定稿第 2、3 条。
//!
//! ## 双跑道分工
//!
//! 本模块只处理**跑道 B**——拖入的现成案件文件夹。跑道 A（历史存量根，
//! 如 NAS 92 GB 浦项总库）原地只读登记、不搬动，那是 `inventory` / `roots` 的事。
//! 两条跑道在这里**不得混做**：`plan_skeleton` 会拒绝把骨架根指向任何登记根之内。
//!
//! ## 阶段一：四部分底座
//!
//! ```text
//! <骨架 managed 根>/
//! ├── 00-进程与时间进度总览.md      ← 人读
//! ├── 00-进程与时间进度总览.json    ← 机读权威
//! ├── 01-时间类型分类索引/          ← 索引，不是物理时间树
//! ├── 02-案件相关实体卷宗/          ← 唯一物理字节主树，六个子类
//! │   ├── 01-程序与官方文书/
//! │   ├── 02-我方提交与陈述/
//! │   ├── 03-对方材料与证据/
//! │   ├── 04-内部研究与过程稿/
//! │   ├── 05-原始压缩包与交付集合保留区/
//! │   └── 99-存疑待核查/
//! └── .dossier-skeleton.json        ← 绑定
//! ```
//!
//! **物理字节只存一份**（按 blob 去重）。禁止软链接、硬链接、reflink——
//! `01-时间类型分类索引/` 与 `.dossier-skeleton.json` 里的 `locations` 就是
//! 「另有 N 个位置」的落地方式。
//!
//! ## 阶段二：派生不落第二套物理树
//!
//! 界面内即时切换的投影是**虚拟的**（`project_skeleton`，只算不写）。
//! 要物理产物必须走 `derivations` 表 + 导出引擎，且目标经
//! `export::ensure_target_outside_all_roots` 硬检查在骨架根与所有登记根之外。
//!
//! ## 写入口
//!
//! 全部物理写入都在 `run_skeleton` / `materialize_derivation` 里，且必须经
//! §11 `dossier_operations` 状态机。**不覆盖**：目标已存在即停那一项并报错，
//! 绝不自动追加 `-1`。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::dossier::folder_triage::{
    self, filename_date_hint, scan_dropped_tree, Attribution, DroppedEntry, ScanOptions,
    TriageScan, CASE_CATEGORIES, CONFIDENCE_FOR_LEVEL, TIME_TYPES,
};
use crate::dossier::{export, relative_key};

// ── 常量 ────────────────────────────────────────────────────────────────────

/// 骨架版本。写进 `.dossier-skeleton.json` 与 `dossier_skeleton_builds.skeleton_version`。
/// 结构变了就升版，旧版骨架要能按版本号被识别出来。
pub const SKELETON_VERSION: i64 = 1;

/// 机读权威绑定文件名。
pub const SKELETON_MANIFEST_NAME: &str = ".dossier-skeleton.json";

/// 进程与时间进度总览（人读 / 机读两份，同源）。
pub const OVERVIEW_MD_NAME: &str = "00-进程与时间进度总览.md";
pub const OVERVIEW_JSON_NAME: &str = "00-进程与时间进度总览.json";

/// 时间类型分类索引。**索引不是物理时间目录树**——要物理时间树属于阶段二导出物。
pub const TIME_INDEX_DIR: &str = "01-时间类型分类索引";

/// 唯一物理字节主树。
pub const ENTITY_TREE_DIR: &str = "02-案件相关实体卷宗";

/// 原始压缩包与交付集合保留区：原样保留，不拆包不改名不重组。
pub const RAW_CONTAINER_DIR: &str = "05-原始压缩包与交付集合保留区";

/// 第三类在人工核查前的临时落点，确认后迁入对应子类。
pub const DOUBTFUL_DIR: &str = "99-存疑待核查";

/// 骨架四部分的名字，界面按这个顺序展示落点。
pub const SKELETON_PARTS: [&str; 4] = [
    OVERVIEW_MD_NAME,
    OVERVIEW_JSON_NAME,
    TIME_INDEX_DIR,
    ENTITY_TREE_DIR,
];

/// 阶段二的四种虚拟投影（`dossier_saved_views.projection` 的四个既有取值）。
pub const PROJECTIONS: [&str; 4] = ["by_case", "by_stage", "by_evidence", "by_batch"];

/// 时间类型的中文标签。索引文件名用它，界面也用它。
pub const TIME_TYPE_LABELS: [(&str, &str); 4] = [
    ("drafted", "成文"),
    ("received", "收发"),
    ("submitted", "提交"),
    ("unknown", "时间未知"),
];

/// 没有年月证据时的索引分组名。**不用 mtime 顶**。
pub const UNKNOWN_PERIOD: &str = "未知日期";

// ── 两档护栏 ────────────────────────────────────────────────────────────────

/// 重档的六种情形（追加规格 §6）。逐值对应一个 `GuardrailCase`，便于测试逐个点名。
pub const HEAVY_GUARD_CASES: [&str; 6] = [
    "conflicting_overwrite",
    "cross_case_merge",
    "information_preservation_warning",
    "finalize",
    "external_export",
    "delete",
];

/// 一动作落在哪一档。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum GuardrailTier {
    /// 轻档：第一类 `confirmed` 按分组一键批量采纳，暂存不强制 `change_note`。
    Light,
    /// 重档：六种情形之一，一律完整强制确认。
    Heavy,
}

/// 一次动作触发的护栏判定结果。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GuardrailDecision {
    pub tier: GuardrailTier,
    /// 命中的重档情形；轻档为 `None`。
    pub heavy_case: Option<String>,
    /// 给人看的原因。空字符串等于没解释，界面不许出现。
    pub reason: String,
    /// `change_note` 是否必须手填（不许默认占位文本提交）。
    pub change_note_required: bool,
}

/// 判定一次批量采纳动作落在哪一档。
///
/// 追加规格 §6：轻档允许 `confirmed` 分组批量采纳、暂存不强制 `change_note`；
/// 重档六种情形「一律完整确认，不因轻档设置而豁免」。
///
/// `case_count > 1` 时算「跨案合并」——这是**按数据判**的，不是按用户意图判的：
/// 同一批里出现两个案件的分类，无论用户想干什么都要走重档。
pub fn guardrail_for_adoption(
    levels: &[String],
    case_count: usize,
    has_information_preservation_warning: bool,
) -> GuardrailDecision {
    let all_confirmed = !levels.is_empty()
        && levels
            .iter()
            .all(|level| level == "confirmed");
    if !all_confirmed {
        return GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("conflicting_overwrite".to_string()),
            reason: "分组里含非第一类（inferred_likely / doubtful）条目：批量采纳只对 \
                     第一类开放，其余必须逐条确认。"
                .to_string(),
            change_note_required: true,
        };
    }
    if case_count > 1 {
        return GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("cross_case_merge".to_string()),
            reason: format!(
                "这一批覆盖 {case_count} 个案件的分类：追加规格 §3.1 边界 4「不跨案合并」，\
                 两个请求方共用同一专利号的材料不因编号相同就并成一份。"
            ),
            change_note_required: true,
        };
    }
    if has_information_preservation_warning {
        return GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("information_preservation_warning".to_string()),
            reason: "这一批带信息保留警告（渲染前比对发现有字段会丢）。先看警告再确认。"
                .to_string(),
            change_note_required: true,
        };
    }
    GuardrailDecision {
        tier: GuardrailTier::Light,
        heavy_case: None,
        reason: "第一类 confirmed 分组，轻档可一键批量采纳。".to_string(),
        change_note_required: false,
    }
}

/// 六种重档情形逐一判定（界面逐项展示，测试逐项点名）。
///
/// 与 `guardrail_for_adoption` 分开是有意的：后者回答「我现在这个动作走哪档」，
/// 前者回答「这六种情形各自长什么样、要不要 change_note」——后者是给界面做
/// 说明文案和给测试做覆盖清单用的。
pub fn guardrail_matrix() -> Vec<GuardrailDecision> {
    vec![
        GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("conflicting_overwrite".to_string()),
            reason: "目标已存在，或哈希/路径冲突。铁律 4：不覆盖、不改名。".to_string(),
            change_note_required: true,
        },
        GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("cross_case_merge".to_string()),
            reason: "跨案合并。追加规格 §3.1 边界 4。".to_string(),
            change_note_required: true,
        },
        GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("information_preservation_warning".to_string()),
            reason: "信息保留警告（M1.2 渲染前比对发现有字段会丢）。".to_string(),
            change_note_required: true,
        },
        GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("finalize".to_string()),
            reason: "定稿（final / regulatory）。追加规格 §6 ④。".to_string(),
            change_note_required: true,
        },
        GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("external_export".to_string()),
            reason: "对外导出（M1.5 披露事件）。追加规格 §6 ⑤。".to_string(),
            change_note_required: true,
        },
        GuardrailDecision {
            tier: GuardrailTier::Heavy,
            heavy_case: Some("delete".to_string()),
            reason: "删除。删除不默认传播。".to_string(),
            change_note_required: true,
        },
    ]
}

// ── 计划 ────────────────────────────────────────────────────────────────────

/// 计划输入。
#[derive(Debug, Clone)]
pub struct SkeletonPlanInput {
    /// 拖入的现成案件文件夹（**全程只读**）。
    pub source_root: String,
    /// 独立的 managed 骨架根。必须不在任何登记根之内。
    pub skeleton_root: String,
    pub actor: String,
    /// 扫描时要跳过的目录名（如 `.git`、`node_modules`）。
    pub excluded_dirs: Vec<String>,
}

/// 计划里的一条。**一条对应一个 blob**（不是一次出现）。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonPlanItem {
    pub file_id: String,
    /// 源文件的绝对路径（包内条目是包外路径 + `inner_path` 的组合，见 `container_path`）。
    pub source_path: String,
    /// 相对拖入根的原始路径。**证据**：拖入树永不修改。
    pub original_path: String,
    pub original_name: String,
    pub category: String,
    pub time_type: String,
    pub time_period: Option<String>,
    pub process_stage: Option<String>,
    pub attribution_level: String,
    pub attribution_confidence: String,
    pub evidence: Vec<String>,
    pub blob_sha256: String,
    pub size: i64,
    /// 相对骨架根的落点。`02-案件相关实体卷宗/` 或保留区之下。
    pub destination: String,
    /// 同一 blob 的全部原始出现位置，第一条是物理副本那一份。
    pub locations: Vec<String>,
    pub container_path: Option<String>,
    pub inner_path: Option<String>,
    pub name_encoding: String,
    /// 是否真的写一份物理字节。同一 blob 的第二次出现为 `false`：
    /// 只记 `locations`，不写第二份（追加规格 §5 硬约束）。
    pub physical: bool,
    /// 非空 = 这一项不进骨架，原因是这句话。
    pub excluded_because: Option<String>,
}

/// 一处需要在计划预览里让人看一眼的冲突/警告。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonWarning {
    /// `conflict` / `preservation` / `missing` / `doubtful` / `unreadable`。
    pub kind: String,
    /// 涉及的原始路径（可能多条）。
    pub paths: Vec<String>,
    pub detail: String,
}

/// 阶段一的执行计划。**只读阶段算出来的全部事实**，没有它不落一笔。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonPlan {
    pub skeleton_root: String,
    pub source_root: String,
    pub actor: String,
    pub skeleton_version: i64,
    pub items: Vec<SkeletonPlanItem>,
    /// 相对骨架根、需要被创建出来的目录（按创建顺序）。
    pub directories: Vec<String>,
    /// 拖入树里的文件总数（含包内条目与容器本身）。
    pub source_file_count: usize,
    /// 实际要写的物理副本数（按 blob 去重后）。
    pub physical_copy_count: usize,
    pub total_bytes: u64,
    pub warnings: Vec<SkeletonWarning>,
    pub plan_hash: String,
}

/// 从一份已有的扫描结果算出计划。**不碰磁盘、不算哈希**——用于
/// 「先看看会怎么分」的只读预览，那时候还没有骨架根，也不该去读文件内容。
pub fn plan_from_scan(
    scan: &TriageScan,
    attributions: &[Attribution],
    input: &SkeletonPlanInput,
) -> anyhow::Result<SkeletonPlan> {
    build_plan(scan, attributions, input, Path::new(""), &|_entry, _root| {
        // 只读预览不需要内容指纹：分组与归属只依赖路径与名字。
        // 给一个确定的空指纹，让去重逻辑不炸即可。
        Ok(None)
    })
}

/// 从拖入树算出阶段一执行计划。**纯读**：不建目录、不复制、不写库。
pub fn plan_skeleton(
    conn: &rusqlite::Connection,
    input: &SkeletonPlanInput,
) -> anyhow::Result<SkeletonPlan> {
    let source_root = PathBuf::from(&input.source_root);
    if !source_root.is_dir() {
        anyhow::bail!(
            "拖入文件夹读不到：{}。请确认路径存在且是目录。",
            source_root.display()
        );
    }
    let skeleton_root = PathBuf::from(&input.skeleton_root);
    if skeleton_root.as_os_str().is_empty() {
        anyhow::bail!("骨架根不能为空");
    }
    // 双跑道硬边界：骨架根不得落在任何登记根之内（M1.4 同一条硬检查复用）。
    export::ensure_target_outside_all_roots(conn, &skeleton_root)?;
    // 也不许把骨架根指向拖入树里面或上面：那会让「复制」变成「原地整理」，
    // 而原地整理会破坏拖入树的原始结构——原结构本身是证据。
    let comparable_source = comparable(&source_root);
    let comparable_target = comparable(&skeleton_root);
    if path_within(&comparable_target, &comparable_source)
        || path_within(&comparable_source, &comparable_target)
    {
        anyhow::bail!(
            "骨架根 {} 与拖入文件夹 {} 互相嵌套。骨架必须是独立的一棵树，\
             否则「复制进骨架」会变成原地整理拖入树，而原结构是证据。",
            skeleton_root.display(),
            source_root.display()
        );
    }

    let scan = scan_dropped_tree(
        &source_root,
        &ScanOptions {
            excluded_dirs: input.excluded_dirs.clone(),
        },
    )?;
    let attributions = folder_triage::attribute_entries(&scan.entries);
    build_plan(&scan, &attributions, input, &source_root, &hash_file_for_entry)
}

/// 把扫描结果整理成计划。独立出来是为了测试不必先建一棵目录树。
fn build_plan(
    scan: &TriageScan,
    attributions: &[Attribution],
    input: &SkeletonPlanInput,
    source_root: &Path,
    hash: &dyn Fn(&DroppedEntry, &Path) -> anyhow::Result<Option<BlobFacts>>,
) -> anyhow::Result<SkeletonPlan> {
    let mut items: Vec<SkeletonPlanItem> = Vec::new();
    let mut warnings: Vec<SkeletonWarning> = Vec::new();
    // blob → 已有条目的位置。同一 blob 只写一份物理字节。
    let mut seen_blobs: BTreeMap<String, usize> = BTreeMap::new();
    let mut directories: BTreeSet<String> = BTreeSet::new();
    let mut source_file_count = 0usize;
    let mut total_bytes: u64 = 0;

    for (index, entry) in scan.entries.iter().enumerate() {
        if entry.is_dir {
            continue;
        }
        source_file_count += 1;
        let attribution = &attributions[index];
        // 原路径用「容器 :: 包内路径」的形式：一个 zip 条目的原始位置**就是**
        // 这两段，只记容器名会把「哪个条目」丢掉，而总览的存疑清单要点名到人。
        let original_path = folder_triage::entry_display_path(entry);
        let bare = entry.bare_name();

        // 容器本身（.zip / .rar / .7z …）进保留区，原样保留、不拆包不改名。
        // 但 zip 的**包内条目**要另外落一份物理字节——容器与条目是不同的 blob，
        // 各存一份不违反「同一 blob 只有一份物理字节」。
        let is_container = entry.container_path.is_none()
            && (bare.to_ascii_lowercase().ends_with(".zip")
                || folder_triage::UNSUPPORTED_CONTAINER_EXTENSIONS
                    .iter()
                    .any(|ext| bare.to_ascii_lowercase().ends_with(&format!(".{ext}"))));
        let category = if is_container {
            RAW_CONTAINER_DIR.to_string()
        } else {
            attribution
                .suggested_category
                .clone()
                .unwrap_or_else(|| DOUBTFUL_DIR.to_string())
        };

        // 加密条目**先拦下来**，不去试哈希：试了只会拿到一句 "Password required"，
        // 那句对用户毫无意义。真正该说的是「不尝试破解」。
        if entry.encrypted {
            warnings.push(SkeletonWarning {
                kind: "unreadable".to_string(),
                paths: vec![original_path.clone()],
                detail: restricted_reason(entry),
            });
            continue;
        }
        // 取不到哈希（读不出、深度超限、容器不支持透视等）就不能进骨架：
        // 没有 blob_sha256 的物理副本将来无法与任何东西对账，
        // 等于在骨架里埋一个说不清的文件。
        let blob = match hash(entry, source_root) {
            Ok(Some(blob)) => blob,
            Ok(None) => {
                warnings.push(SkeletonWarning {
                    kind: "unreadable".to_string(),
                    paths: vec![original_path.clone()],
                    detail: restricted_reason(entry),
                });
                continue;
            }
            Err(error) => {
                warnings.push(SkeletonWarning {
                    kind: "unreadable".to_string(),
                    paths: vec![original_path.clone()],
                    detail: format!("读不出内容，无法计算哈希：{error}"),
                });
                continue;
            }
        };

        let (level, confidence) = if is_container {
            // 容器本身没有「归属」可言，它是原始交付物。但它也不是第三类——
            // 它是被明确保留的东西。用 confirmed + 保留区，别让它进存疑清单。
            ("confirmed".to_string(), "certain".to_string())
        } else {
            (
                attribution.level.clone(),
                attribution.confidence.clone(),
            )
        };

        let time_type = if is_container {
            "unknown".to_string()
        } else {
            attribution.time_type.clone()
        };
        let time_period = if is_container {
            None
        } else {
            filename_date_hint(&bare)
        };

        // 落点：分类 / 原始父目录 / 原名。保留原始父目录不是「改名」——
        // 它是一个确定的函数，而且 `00-进程与时间进度总览.md` 本来就要求
        // 「原路径映射」。真正需要改名是阶段二命名策略的事。
        let parent = original_parent_of(entry);
        let destination = if parent.is_empty() {
            format!("{ENTITY_TREE_DIR}/{category}/{}", sanitize_component(&bare))
        } else {
            format!(
                "{ENTITY_TREE_DIR}/{category}/{}/{}",
                sanitize_relative(&parent),
                sanitize_component(&bare)
            )
        };

        let locations = vec![original_path.clone()];
        let mut excluded_because: Option<String> = None;
        let mut physical = true;
        if let Some(existing) = seen_blobs.get(&blob.sha256) {
            // 同一 blob 的第二次出现：只记位置，不写第二份字节。
            // **同时记下为什么它不复制**——「将排除哪些」是计划预览的必备项，
            // 而排除是静默发生的。不说出来，界面上的「缺失」和「去重跳过」
            // 长得一模一样，人没法分辨。
            physical = false;
            let existing = &mut items[*existing];
            existing.locations.push(original_path.clone());
            excluded_because = Some(format!(
                "内容重复（{}）：物理字节已复制到 {}，这一处只记位置",
                &blob.sha256[..8.min(blob.sha256.len())],
                existing.destination
            ));
            if !is_container && existing.category != category {
                // 两次出现的归属不一致——这不是错误，但必须让人看见：
                // 同一份字节被两个目录分别当成不同的东西，其中至少一个是错的。
                warnings.push(SkeletonWarning {
                    kind: "doubtful".to_string(),
                    paths: existing.locations.clone(),
                    detail: format!(
                        "同一份内容（{}）在两处出现，归属判定不一致：{} 与 {}。\
                         物理字节只保留前一处，后一处只记位置。哪一处为准需要人判。",
                        &blob.sha256[..8.min(blob.sha256.len())],
                        existing.category,
                        category
                    ),
                });
            }
        }

        if physical {
            directories.insert(parent_of(&destination).to_string());
            total_bytes = total_bytes.saturating_add(blob.size.max(0) as u64);
        }

        items.push(SkeletonPlanItem {
            file_id: crate::db::new_id(),
            source_path: entry_source_path(entry, source_root),
            original_path,
            original_name: bare,
            category,
            time_type,
            time_period,
            process_stage: attribution.process_stage_hint.clone(),
            attribution_level: level,
            attribution_confidence: confidence,
            evidence: attribution.evidence.clone(),
            blob_sha256: blob.sha256.clone(),
            size: blob.size,
            destination,
            locations,
            // 容器链存**绝对**路径：`run_skeleton` 要按它真的去开文件。
            // `original_path` 才是相对拖入根的那一份证据，两者不要混。
            container_path: entry
                .container_path
                .as_ref()
                .map(|container| absolute_container_chain(container, source_root)),
            inner_path: entry.inner_path.clone(),
            name_encoding: entry.name_encoding.clone(),
            physical,
            excluded_because,
        });
        // 只在第一次见到这个 blob 时记索引位：重复出现的那一条不是主条目，
        // 后面再有重复要追加到**主条目**的 locations 上。
        seen_blobs.entry(blob.sha256.clone()).or_insert(items.len() - 1);
    }

    // 不支持的容器格式（RAR / 7z …）：容器本身能算哈希、会进保留区，
    // 但**包内有什么完全不知道**——这是一个已知的未知，必须说出来。
    for entry in &scan.entries {
        if entry.restricted.as_deref() != Some("unsupported_container") {
            continue;
        }
        warnings.push(SkeletonWarning {
            kind: "unreadable".to_string(),
            paths: vec![relative_key(&entry.path)],
            detail: format!(
                "{}。包内文件未清点：casy 不支持透视这个格式，也不擅自加解压依赖。\
                 包本身已原样进 {}，要清点包内请人工处理。",
                entry
                    .note
                    .clone()
                    .unwrap_or_else(|| "不支持的容器格式".to_string()),
                RAW_CONTAINER_DIR
            ),
        });
    }

    // 缺失项：序号断档。`001_起诉状.pdf` 与 `003_答辩状.pdf` 都在而 002 不在时，
    // 002 大概率是存在的——「少了文件」必须和「规则排掉了」分得开。
    warnings.extend(missing_sequence_warnings(scan));

    // 存疑项：第三类。
    for item in &items {
        if item.attribution_level == "doubtful" {
            warnings.push(SkeletonWarning {
                kind: "doubtful".to_string(),
                paths: vec![item.original_path.clone()],
                detail: "三级归属 doubtful：证据不足或证据冲突，需人工核查或 AI 初筛后核查。"
                    .to_string(),
            });
        }
    }

    // 六个子类**无条件**建出来。追加规格 §5 要求「02-案件相关实体卷宗/ 六个子目录」；
    // 一个空目录也是分类框架的一部分，这一轮没有 04 类的文件不代表这个类别不存在。
    for category in CASE_CATEGORIES {
        directories.insert(format!("{ENTITY_TREE_DIR}/{category}"));
    }
    let mut sorted_directories: Vec<String> = directories.into_iter().collect();
    sorted_directories.sort();
    let physical_copy_count = items.iter().filter(|item| item.physical).count();
    let plan = SkeletonPlan {
        actor: input.actor.clone(),
        skeleton_root: input.skeleton_root.clone(),
        source_root: input.source_root.clone(),
        skeleton_version: SKELETON_VERSION,
        items,
        directories: sorted_directories,
        source_file_count,
        physical_copy_count,
        total_bytes,
        warnings,
        plan_hash: String::new(),
    };
    Ok(SkeletonPlan {
        plan_hash: plan_hash(&plan),
        ..plan
    })
}

/// 一条内容指纹 + 大小。
struct BlobFacts {
    sha256: String,
    size: i64,
}

/// 算一个条目的内容哈希。包内条目从包里读出来算，**不落临时文件**。
///
/// 返回 `Ok(None)` = 有条目但没有可读内容（加密、深度超限、容器不支持透视）。
/// 这种情况**不算错误**，是已知的未知——调用方记警告。
fn hash_file_for_entry(entry: &DroppedEntry, root: &Path) -> anyhow::Result<Option<BlobFacts>> {
    match (&entry.container_path, &entry.inner_path) {
        (Some(container), Some(inner)) => {
            let bytes = read_nested_zip_entry(&absolute_container_chain(container, root), inner)?;
            Ok(Some(BlobFacts {
                sha256: hex::encode(Sha256::digest(&bytes)),
                size: bytes.len() as i64,
            }))
        }
        _ => {
            let path = root.join(&entry.path);
            if !path.is_file() {
                return Ok(None);
            }
            Ok(Some(hash_file(&path)?))
        }
    }
}

/// 按 `::` 链一层层剥出最内层条目的字节。
///
/// 每剥一层都要把上一层的字节整体读进内存（zip crate 的中央目录要 Read + Seek，
/// 而 `ZipArchive` 只能持有一个 reader）。嵌套上限 `ZIP_MAX_NEST_DEPTH = 2`，
/// 所以最多两层，内存压力有界。
pub fn read_nested_zip_entry(container_chain: &str, inner: &str) -> anyhow::Result<Vec<u8>> {
    let segments: Vec<&str> = container_chain.split("::").collect();
    let mut bytes: Option<Vec<u8>> = None;
    for (index, segment) in segments.iter().enumerate() {
        let is_last = index + 1 == segments.len();
        let name = if is_last { inner } else { segments[index + 1] };
        bytes = Some(read_zip_entry_bytes_at(segment, name, bytes.as_deref())?);
    }
    bytes.ok_or_else(|| anyhow::anyhow!("容器链是空的：{container_chain}"))
}

/// 从一段 zip 字节或一个 zip 文件里读一个条目的字节。
fn read_zip_entry_bytes_at(
    container: &str,
    inner: &str,
    parent_bytes: Option<&[u8]>,
) -> anyhow::Result<Vec<u8>> {
    use zip::ZipArchive;
    // 两种 reader 类型不同，所以不能共用一个 `archive` 变量。
    match parent_bytes {
        Some(parent) => read_by_index_or_name(
            ZipArchive::new(std::io::Cursor::new(parent.to_vec()))
                .map_err(|error| anyhow::anyhow!("压缩包打不开：{error}"))?,
            inner,
            container,
        ),
        None => {
            let file = std::fs::File::open(container)
                .map_err(|error| anyhow::anyhow!("打不开压缩包 {container}：{error}"))?;
            read_by_index_or_name(
                ZipArchive::new(file)
                    .map_err(|error| anyhow::anyhow!("压缩包 {container} 打不开：{error}"))?,
                inner,
                container,
            )
        }
    }
}

/// 先 `by_name`，找不到再按索引扫。
///
/// **不能只用 `by_name`。** zip crate 的 `by_name` 用它自己的 CP437 解码建索引，
/// 而我们对没有 UTF-8 标志位的名字走的是 GBK 兜底——两条路解出来的字符串不同。
/// 少了这一步，GBK 名的包内条目会「读得出名字」却「读不出字节」，
/// 而这种错只在真机上遇到中文 Windows 压的包时才暴露。
fn read_by_index_or_name<R: std::io::Read + std::io::Seek>(
    mut archive: zip::ZipArchive<R>,
    inner: &str,
    container: &str,
) -> anyhow::Result<Vec<u8>> {
    // zip 0.6 没有 index_for_name，所以「按名字」就是直接 by_name 试一次。
    let named = archive.by_name(inner).is_ok();
    let index = if named {
        (0..archive.len()).find(|index| {
            archive
                .by_index_raw(*index)
                .ok()
                .map(|raw| raw.name_raw() == inner.as_bytes())
                .unwrap_or(false)
        })
    } else {
        None
    }
    .or_else(|| {
        (0..archive.len()).find(|index| {
            archive
                .by_index_raw(*index)
                .ok()
                .map(|raw| {
                    crate::dossier::folder_triage::decode_entry_name(raw.name_raw()).name == inner
                })
                .unwrap_or(false)
        })
    });
    let index =
        index.ok_or_else(|| anyhow::anyhow!("压缩包 {container} 里找不到 {inner}"))?;
    let mut entry = archive
        .by_index(index)
        .map_err(|error| anyhow::anyhow!("压缩包 {container} 里读不出 {inner}：{error}"))?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut entry, &mut bytes)?;
    Ok(bytes)
}

/// 流式算一个磁盘文件的 SHA-256。整份读进内存对大文件不友好，
/// 而拖入的现成案件文件夹里出现几百 MB 的扫描件是常态。
fn hash_file(path: &Path) -> anyhow::Result<BlobFacts> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|error| anyhow::anyhow!("打不开 {}：{error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| anyhow::anyhow!("读 {} 失败：{error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as u64;
    }
    Ok(BlobFacts {
        sha256: hex::encode(hasher.finalize()),
        size: total as i64,
    })
}

/// 一条受限条目为什么没有可读内容。
fn restricted_reason(entry: &DroppedEntry) -> String {
    match entry.restricted.as_deref() {
        Some("encrypted") => "加密条目。不尝试破解，所以内容未知、不参与组织。".to_string(),
        Some("depth_exceeded") => {
            "嵌套深度超过上限，包内条目未清点。".to_string()
        }
        Some("nest_read_too_large") => {
            "包内的包超过内存读取上限，未透视。".to_string()
        }
        Some("total_exceeded") => {
            "压缩包解压总量超过上限，只读出了部分条目。".to_string()
        }
        Some("unsupported_container") => entry
            .note
            .clone()
            .unwrap_or_else(|| "不支持的容器格式，未透视。".to_string()),
        Some("unreadable") => entry
            .note
            .clone()
            .unwrap_or_else(|| "读不出中央目录。".to_string()),
        Some(other) => format!("受限状态 {other}。"),
        None => "内容不可读。".to_string(),
    }
}

/// 序号断档检测。
///
/// 只在**同父目录、同词干**的序列里查：跨目录或跨词干的序号没有可比性
/// （`甲案/001` 与 `乙案/001` 断不断号都说明不了任何事）。
fn missing_sequence_warnings(scan: &TriageScan) -> Vec<SkeletonWarning> {
    #[derive(Default)]
    struct Bucket {
        present: BTreeSet<u32>,
        paths: BTreeMap<u32, String>,
    }
    let mut buckets: BTreeMap<String, Bucket> = BTreeMap::new();
    for entry in &scan.entries {
        if entry.is_dir || entry.container_path.is_some() {
            continue;
        }
        // 只收**有头部序号**的文件。`001_起诉状.pdf` 与 `002_答辩状.pdf` 序号
        // 连续而词干不同，正是追加规格举的原文例子——所以聚合作父目录，
        // 不是「父目录 + 词干」。按词干聚合会把最有用的信号过滤掉。
        if let Some(sequence) = leading_sequence_of(&entry.bare_name()) {
            let bucket = buckets
                .entry(entry.parent_key())
                .or_default();
            bucket.present.insert(sequence);
            bucket.paths.insert(sequence, entry.path.clone());
        }
    }
    let mut out = Vec::new();
    for (parent, bucket) in buckets {
        if bucket.present.len() < 3 {
            continue; // 太短的序列，断不断号都说明不了什么
        }
        let max = *bucket.present.iter().next_back().unwrap();
        let min = *bucket.present.iter().next().unwrap();
        let mut gaps = Vec::new();
        for value in min..=max {
            if !bucket.present.contains(&value) {
                gaps.push(value);
            }
        }
        if gaps.is_empty() {
            continue;
        }
        out.push(SkeletonWarning {
            kind: "missing".to_string(),
            paths: bucket.paths.values().cloned().collect(),
            detail: format!(
                "{} 下的文件序号从 {min} 到 {max} 缺了 {}：可能漏交、可能没扫描到。\
                 casy 不自动补，请人工确认是本来就没有。",
                folder_triage::display_parent(&parent),
                gaps.iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>()
                    .join("、")
            ),
        });
    }
    out
}

/// 取文件名头部的序号段。`001_起诉状.pdf` → `Some(1)`；`起诉状.pdf` → `None`。
fn leading_sequence_of(bare_name: &str) -> Option<u32> {
    let stem = bare_name
        .rsplit_once('.')
        .map(|(head, _)| head)
        .unwrap_or(bare_name);
    let digits: String = stem
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u32>().ok()
}

/// 一个条目的源路径（**绝对路径**）。包内条目没有自己的磁盘路径，
/// 用「包绝对路径 :: 包内路径」表示，读取时按 `::` 一层层剥。
fn entry_source_path(entry: &DroppedEntry, root: &Path) -> String {
    match &entry.container_path {
        Some(container) => absolute_container_chain(container, root),
        None => root.join(&entry.path).to_string_lossy().to_string(),
    }
}

/// 把 `材料包.zip::level2.zip` 这样的容器链的第一段换成绝对路径。
fn absolute_container_chain(container: &str, root: &Path) -> String {
    match container.split_once("::") {
        Some((first, rest)) => {
            format!("{}::{rest}", root.join(first).to_string_lossy())
        }
        None => root.join(container).to_string_lossy().to_string(),
    }
}

/// 一个条目相对拖入根的父目录。包内条目算包内的目录。
fn original_parent_of(entry: &DroppedEntry) -> String {
    match (&entry.container_path, &entry.inner_path) {
        (Some(container), Some(inner)) => {
            let inner_dir = inner.rsplit_once('/').map(|(head, _)| head).unwrap_or("");
            if inner_dir.is_empty() {
                container.clone()
            } else {
                format!("{container}/{inner_dir}")
            }
        }
        _ => entry
            .path
            .rsplit_once('/')
            .map(|(head, _)| relative_key(head))
            .unwrap_or_default(),
    }
}

/// 计划指纹。与 `export::blob_set_fingerprint` 同一思路：内容定了指纹就定了。
fn plan_hash(plan: &SkeletonPlan) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("v{}\n", plan.skeleton_version).as_bytes());
    hasher.update(plan.skeleton_root.as_bytes());
    hasher.update(b"\n");
    hasher.update(plan.source_root.as_bytes());
    hasher.update(b"\n");
    for item in &plan.items {
        hasher.update(item.blob_sha256.as_bytes());
        hasher.update(b"\x01");
        hasher.update(item.destination.as_bytes());
        hasher.update(b"\x01");
        hasher.update(item.original_path.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

fn parent_of(relative: &str) -> &str {
    relative.rsplit_once('/').map(|(head, _)| head).unwrap_or("")
}

/// 把一段相对路径净化成安全的路径分量。拒绝 `..`、绝对路径、空段。
fn sanitize_relative(text: &str) -> String {
    text.split('/')
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .map(sanitize_component)
        .collect::<Vec<_>>()
        .join("/")
}

/// 净化单个路径分量：去掉分隔符与控制字符，截断过长名字。
fn sanitize_component(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '/' | '\\' | '\0' | ':'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "未命名".to_string()
    } else if trimmed.chars().count() > 120 {
        trimmed.chars().take(120).collect()
    } else {
        trimmed.to_string()
    }
}

/// 路径比较用：去掉末尾分隔符，不做 symlink 解析（NAS 离线时文件可能不在）。
fn comparable(path: &Path) -> PathBuf {
    let text = path.to_string_lossy().to_string();
    let trimmed = text.trim_end_matches('/');
    PathBuf::from(if trimmed.is_empty() { "/" } else { trimmed })
}

fn path_within(inner: &Path, outer: &Path) -> bool {
    inner == outer || inner.starts_with(outer)
}

// ── 骨架四部分的生成 ────────────────────────────────────────────────────────

/// `.dossier-skeleton.json`：机读权威绑定。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonManifest {
    pub skeleton_version: i64,
    pub build_id: String,
    pub source_root: String,
    pub skeleton_root: String,
    pub actor: String,
    pub created_at: String,
    pub parts: Vec<String>,
    pub entries: Vec<SkeletonManifestEntry>,
    pub summary: SkeletonSummary,
}

/// 一条绑定。字段名与追加规格 §5 的点名逐一对应。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonManifestEntry {
    pub file_id: String,
    pub blob_sha256: String,
    pub original_name: String,
    pub original_path: String,
    pub time_type: String,
    pub time_period: Option<String>,
    pub case_category: String,
    pub process_stage: Option<String>,
    pub attribution_level: String,
    pub attribution_confidence: String,
    pub evidence: Vec<String>,
    pub destination: String,
    pub locations: Vec<String>,
    pub container_path: Option<String>,
    pub inner_path: Option<String>,
    pub name_encoding: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonSummary {
    pub source_file_count: usize,
    pub entry_count: usize,
    pub blob_count: usize,
    pub total_bytes: u64,
    pub by_category: BTreeMap<String, usize>,
    pub by_time_type: BTreeMap<String, usize>,
    pub by_level: BTreeMap<String, usize>,
    pub missing_count: usize,
    pub doubtful_count: usize,
    pub warning_count: usize,
}

/// 生成 `.dossier-skeleton.json` 的内容。
pub fn render_manifest(plan: &SkeletonPlan, build_id: &str, actor: &str) -> SkeletonManifest {
    // **只收物理条目。** 同一 blob 的第二次出现不单独成条——它已经记在
    // 主条目的 `locations` 里了（追加规格 §5：「其它出现位置只记索引与 locations」）。
    // 两条指向同一份字节的条目，会让人以为骨架里有两份东西。
    let entries: Vec<SkeletonManifestEntry> = plan
        .items
        .iter()
        .filter(|item| item.physical)
        .map(|item| SkeletonManifestEntry {
            file_id: item.file_id.clone(),
            blob_sha256: item.blob_sha256.clone(),
            original_name: item.original_name.clone(),
            original_path: item.original_path.clone(),
            time_type: item.time_type.clone(),
            time_period: item.time_period.clone(),
            case_category: item.category.clone(),
            process_stage: item.process_stage.clone(),
            attribution_level: item.attribution_level.clone(),
            attribution_confidence: item.attribution_confidence.clone(),
            evidence: item.evidence.clone(),
            destination: item.destination.clone(),
            locations: item.locations.clone(),
            container_path: item.container_path.clone(),
            inner_path: item.inner_path.clone(),
            name_encoding: item.name_encoding.clone(),
        })
        .collect();
    let blob_count = entries
        .iter()
        .map(|entry| entry.blob_sha256.as_str())
        .collect::<BTreeSet<_>>()
        .len();
    SkeletonManifest {
        skeleton_version: plan.skeleton_version,
        build_id: build_id.to_string(),
        source_root: plan.source_root.clone(),
        skeleton_root: plan.skeleton_root.clone(),
        actor: actor.to_string(),
        created_at: crate::db::now_local(),
        parts: SKELETON_PARTS.iter().map(|part| part.to_string()).collect(),
        summary: SkeletonSummary {
            source_file_count: plan.source_file_count,
            entry_count: entries.len(),
            blob_count,
            total_bytes: plan.total_bytes,
            by_category: tally(&entries, |entry| entry.case_category.clone()),
            by_time_type: tally(&entries, |entry| entry.time_type.clone()),
            by_level: tally(&entries, |entry| entry.attribution_level.clone()),
            missing_count: plan
                .warnings
                .iter()
                .filter(|warning| warning.kind == "missing")
                .count(),
            doubtful_count: plan
                .warnings
                .iter()
                .filter(|warning| warning.kind == "doubtful")
                .count(),
            warning_count: plan.warnings.len(),
        },
        entries,
    }
}

fn tally<F>(entries: &[SkeletonManifestEntry], key: F) -> BTreeMap<String, usize>
where
    F: Fn(&SkeletonManifestEntry) -> String,
{
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for entry in entries {
        *out.entry(key(entry)).or_insert(0) += 1;
    }
    out
}

/// `00-进程与时间进度总览.md`：人读的那一份。
///
/// 追加规格 §5 硬约束：**必须显式列出缺失与存疑项**，不能只报「已整理 N 项」。
/// 所以这张表的骨架就是四个小节：有什么、按什么分、缺什么、要人看什么。
pub fn render_overview_md(manifest: &SkeletonManifest, plan: &SkeletonPlan) -> String {
    let mut out = String::new();
    out.push_str("# 进程与时间进度总览\n\n");
    out.push_str(&format!(
        "> 本文件由 casy 在标准案卷核心骨架构建时生成（build `{}`，骨架版本 {}）。\n\
         > **不要手改**：机读权威是同目录的 `{}` 与 `{}`。\n\n",
        manifest.build_id, manifest.skeleton_version, OVERVIEW_JSON_NAME, SKELETON_MANIFEST_NAME
    ));
    out.push_str(&format!("- 拖入来源：`{}`\n", manifest.source_root));
    out.push_str(&format!("- 骨架根：`{}`\n", manifest.skeleton_root));
    out.push_str(&format!("- 整理人：{}\n", non_empty_or_unknown(&manifest.actor)));
    out.push_str(&format!("- 生成时间：{}\n\n", manifest.created_at));

    out.push_str("## 一、这一轮整理了什么\n\n");
    let summary = &manifest.summary;
    out.push_str(&format!(
        "| 指标 | 值 |\n| --- | --- |\n\
         | 拖入树里的文件（含包内条目） | {} |\n\
         | 骨架条目（按内容去重） | {} |\n\
         | 不同内容（blob） | {} |\n\
         | 物理字节总量 | {} |\n\n",
        summary.source_file_count,
        summary.entry_count,
        summary.blob_count,
        human_bytes(summary.total_bytes)
    ));

    out.push_str("## 二、按案件分类\n\n");
    out.push_str("| 分类 | 条数 |\n| --- | --- |\n");
    for category in CASE_CATEGORIES {
        let count = summary.by_category.get(category).copied().unwrap_or(0);
        out.push_str(&format!("| {category} | {count} |\n"));
    }
    for (category, count) in &summary.by_category {
        if !CASE_CATEGORIES.contains(&category.as_str()) {
            out.push_str(&format!("| {category} | {count} |\n"));
        }
    }
    out.push('\n');

    out.push_str("## 三、按时间类型\n\n");
    out.push_str("时间类型是**分类**，不是日期。日期只在文件名里写得出来时才取，\
取不到一律「时间未知」——casy 不用修改时间、不用当前位置猜日期。\n\n");
    out.push_str("| 时间类型 | 条数 |\n| --- | --- |\n");
    for (value, label) in TIME_TYPE_LABELS {
        let count = summary.by_time_type.get(value).copied().unwrap_or(0);
        out.push_str(&format!("| {label}（{value}） | {count} |\n"));
    }
    out.push('\n');

    out.push_str("## 四、按三级归属\n\n");
    out.push_str("| 级别 | 条数 |\n| --- | --- |\n");
    for level in ["confirmed", "inferred_likely", "doubtful"] {
        let count = summary.by_level.get(level).copied().unwrap_or(0);
        out.push_str(&format!("| {level} | {count} |\n"));
    }
    out.push('\n');

    out.push_str("## 五、原路径映射\n\n");
    out.push_str("拖入树从未被修改。每一份内容都能从这里回溯到它拖进来时的位置。\n\n");
    out.push_str("| 骨架落点 | 原路径 | 另有位置 |\n| --- | --- | --- |\n");
    for entry in &manifest.entries {
        let extra = entry.locations.len().saturating_sub(1);
        out.push_str(&format!(
            "| `{}` | `{}` | {} |\n",
            entry.destination,
            entry.original_path,
            if extra == 0 {
                "—".to_string()
            } else {
                format!("另有 {extra} 处")
            }
        ));
    }
    out.push('\n');

    out.push_str("## 六、缺失项\n\n");
    let missing: Vec<&SkeletonWarning> =
        plan.warnings.iter().filter(|w| w.kind == "missing").collect();
    if missing.is_empty() {
        out.push_str("本轮未发现序号断档。\n\n");
    } else {
        out.push_str("序号断档**不等于**文件丢失，但它是最容易被漏掉的缺失形态：\n\n");
        for warning in missing {
            out.push_str(&format!(
                "- {}\n  - 相关路径：{}\n",
                warning.detail,
                warning.paths.join("、")
            ));
        }
        out.push('\n');
    }

    out.push_str("## 七、存疑与待核查项\n\n");
    let doubtful: Vec<_> = plan
        .warnings
        .iter()
        .filter(|w| w.kind == "doubtful")
        .collect();
    let unreadable: Vec<_> = plan
        .warnings
        .iter()
        .filter(|w| w.kind == "unreadable")
        .collect();
    if doubtful.is_empty() && unreadable.is_empty() {
        out.push_str("本轮没有存疑项。\n\n");
    } else {
        out.push_str(&format!(
            "共 {} 项存疑、{} 项读不出内容。这些内容已落在 `{}`，\
**未经人工核查不会迁入正式分类**。\n\n",
            doubtful.len(),
            unreadable.len(),
            DOUBTFUL_DIR
        ));
        for warning in doubtful.iter().chain(unreadable.iter()) {
            out.push_str(&format!(
                "- **{}**：{}\n  - 路径：{}\n",
                warning.kind,
                warning.detail,
                warning.paths.join("、")
            ));
        }
        out.push('\n');
    }

    out.push_str("## 八、信息保留警告\n\n");
    let preservation: Vec<_> = plan
        .warnings
        .iter()
        .filter(|w| w.kind == "preservation" || w.kind == "conflict")
        .collect();
    if preservation.is_empty() {
        out.push_str("本轮没有信息保留警告。\n\n");
    } else {
        for warning in preservation {
            out.push_str(&format!(
                "- {}\n  - 路径：{}\n",
                warning.detail,
                warning.paths.join("、")
            ));
        }
        out.push('\n');
    }

    out.push_str("## 九、四条硬边界\n\n");
    out.push_str(
        "1. 物理字节只在 `02-案件相关实体卷宗/` 下存一份；同一内容的其它出现位置只记索引与 `locations`。\n\
         2. 没有软链接、硬链接、reflink。\n\
         3. 拖入树全程只读——本文件的「原路径映射」之所以可信，就是因为那边一个字节都没动。\n\
         4. 目标冲突即停那一项并报错，绝不自动追加 `-1`。\n",
    );
    out
}

fn non_empty_or_unknown(text: &str) -> &str {
    if text.trim().is_empty() {
        "（未记录）"
    } else {
        text
    }
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// `00-进程与时间进度总览.json`：同源的机读版。
pub fn render_overview_json(manifest: &SkeletonManifest, plan: &SkeletonPlan) -> serde_json::Value {
    serde_json::json!({
        "skeleton_version": manifest.skeleton_version,
        "build_id": manifest.build_id,
        "source_root": manifest.source_root,
        "skeleton_root": manifest.skeleton_root,
        "actor": manifest.actor,
        "created_at": manifest.created_at,
        "summary": manifest.summary,
        "missing": plan.warnings.iter()
            .filter(|warning| warning.kind == "missing")
            .collect::<Vec<_>>(),
        "doubtful": plan.warnings.iter()
            .filter(|warning| warning.kind == "doubtful")
            .collect::<Vec<_>>(),
        "unreadable": plan.warnings.iter()
            .filter(|warning| warning.kind == "unreadable")
            .collect::<Vec<_>>(),
        "preservation": plan.warnings.iter()
            .filter(|warning| warning.kind == "preservation" || warning.kind == "conflict")
            .collect::<Vec<_>>(),
    })
}

/// `01-时间类型分类索引/` 下的一个索引文件。
#[derive(Debug, Clone)]
pub struct TimeIndexFile {
    /// 相对 `01-时间类型分类索引/` 的路径。
    pub relative_path: String,
    pub content: String,
}

/// 生成时间类型分类索引。**索引不是物理时间目录树**。
///
/// 两层分组：时间类型 → 年月。年月只在文件名里写得出来时才分组，
/// 其余一律进「未知日期」——不用 mtime 顶。
pub fn render_time_index(manifest: &SkeletonManifest) -> Vec<TimeIndexFile> {
    let mut grouped: BTreeMap<(String, String), Vec<&SkeletonManifestEntry>> = BTreeMap::new();
    for entry in &manifest.entries {
        let period = entry
            .time_period
            .clone()
            .unwrap_or_else(|| UNKNOWN_PERIOD.to_string());
        grouped
            .entry((entry.time_type.clone(), period))
            .or_default()
            .push(entry);
    }
    let mut files = Vec::new();
    let mut readme = String::new();
    readme.push_str("# 时间类型分类索引\n\n");
    readme.push_str(
        "**这是一个索引，不是物理目录树。** 物理字节只有一份，在 \
         `02-案件相关实体卷宗/` 之下；这里只记「按时间怎么看」与跳转映射。\n\n\
         如果你要一套物理的时间目录树，那属于阶段二导出物，请走派生导出，\
         不要在这里手动建目录。\n\n",
    );
    readme.push_str("| 时间类型 | 年月 | 条数 | 索引 |\n| --- | --- | --- | --- |\n");
    for ((time_type, period), entries) in &grouped {
        let relative = format!("{time_type}/{period}.md");
        readme.push_str(&format!(
            "| {} | {} | {} | [{}]({}) |\n",
            time_type_label(time_type),
            period,
            entries.len(),
            relative,
            relative
        ));
        let mut body = String::new();
        body.push_str(&format!(
            "# {label} / {period}\n\n",
            label = time_type_label(time_type)
        ));
        body.push_str(&format!(
            "{} 条。时间类型「{time_type}」是**分类**，年月只在文件名里写得出来时才取。\n\n",
            entries.len()
        ));
        body.push_str("| 骨架落点 | 原名 | 原路径 | 归属 | 依据 |\n| --- | --- | --- | --- | --- |\n");
        for entry in entries {
            body.push_str(&format!(
                "| `{}` | {} | `{}` | {} | {} |\n",
                entry.destination,
                entry.original_name,
                entry.original_path,
                entry.attribution_level,
                if entry.evidence.is_empty() {
                    "（无）".to_string()
                } else {
                    entry.evidence.join("；")
                }
            ));
        }
        body.push('\n');
        files.push(TimeIndexFile {
            relative_path: relative,
            content: body,
        });
    }
    files.insert(
        0,
        TimeIndexFile {
            relative_path: "README.md".to_string(),
            content: readme,
        },
    );
    files
}

fn time_type_label(value: &str) -> &str {
    TIME_TYPE_LABELS
        .iter()
        .find(|(candidate, _)| *candidate == value)
        .map(|(_, label)| *label)
        .unwrap_or("未知")
}

// ── 阶段二：虚拟投影 ────────────────────────────────────────────────────────

/// 一个虚拟投影组。
///
/// 注意与 `views::ProjectionGroup` **不是同一个东西**：那边是记录层的投影分组，
/// 带 `children` / `cases` / `linked_patent_groups`，回答"卷宗里有哪些案件"；
/// 这边只回答"骨架条目按这个投影怎么分堆"，所以另起一个名字。
/// 同名会让 specta 直接报 DuplicateTypeName。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonProjectionGroup {
    pub key: String,
    pub label: String,
    pub file_ids: Vec<String>,
    pub count: usize,
}

/// 一个虚拟投影。**只算不写**：界面内即时切换，不生成第二套物理目录树。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonProjection {
    pub projection: String,
    pub groups: Vec<SkeletonProjectionGroup>,
    /// 没有归进任何组的条目数（未知分类等）。
    pub ungrouped: usize,
}

/// 按追加规格 §5 阶段二的四种投影之一，把骨架条目虚拟分组。
///
/// 这里刻意**不建物理目录**。派生实体目录必须经导出引擎输出到骨架根与所有
/// 已登记根之外，并在 `dossier_derivations` / `dossier_process_events` 留痕——
/// 见 `materialize_derivation`。
pub fn project_skeleton(manifest: &SkeletonManifest, projection: &str) -> SkeletonProjection {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut ungrouped = 0usize;
    for entry in &manifest.entries {
        let key = match projection {
            "by_case" => entry
                .process_stage
                .clone()
                .or_else(|| entry.case_category.split('-').next().map(|part| part.to_string()))
                .unwrap_or_default(),
            "by_stage" => entry
                .process_stage
                .clone()
                .unwrap_or_else(|| "阶段未知".to_string()),
            "by_evidence" => entry.case_category.clone(),
            "by_batch" => entry
                .container_path
                .clone()
                .unwrap_or_else(|| "散文件".to_string()),
            _ => {
                ungrouped += 1;
                continue;
            }
        };
        if key.trim().is_empty() {
            ungrouped += 1;
            continue;
        }
        grouped.entry(key).or_default().push(entry.file_id.clone());
    }
    let groups: Vec<SkeletonProjectionGroup> = grouped
        .into_iter()
        .map(|(key, file_ids)| SkeletonProjectionGroup {
            label: key.clone(),
            count: file_ids.len(),
            key,
            file_ids,
        })
        .collect();
    SkeletonProjection {
        projection: projection.to_string(),
        groups,
        ungrouped,
    }
}

// ── 第三类 AI 初筛（追加规格 §4.3 路径 2） ─────────────────────────────────

/// AI 初筛**只送这么多字符**。追加规格写的是「仅取首页/关键片段」。
///
/// 为什么不送整篇：一份 500 页扫描案卷整篇送出去，既是分钟级延迟也是实打实的
/// 费用，而初筛只需要回答"这大概是什么"。更要紧的是——整篇送出去意味着把
/// 整份案卷原文交出去，而初筛的判断依据一页就够。
pub const SCREEN_EXCERPT_CHARS: usize = 4000;

/// 第三类 AI 初筛的请求。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DoubtfulScreenRequest {
    /// 骨架构建批次。第三类条目挂在批次下。
    pub build_id: String,
    /// 批次内的 file_id（`dossier_skeleton_items.file_id`）。
    pub file_id: String,
    /// 谁发起的初筛。写进观察记录，不虚构。
    pub actor: String,
}

/// 第三类 AI 初筛的结果。
///
/// `needs_human_confirmation` **恒为 true**——追加规格 §4.3 路径 2 的硬约束：
/// 初筛结果不得跳过人工确认直接落盘。把它做成字段而不是在界面上写死 `true`，
/// 是为了让测试能断言这条约束，而不是只断言一个按钮存在。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DoubtfulScreenResult {
    pub build_id: String,
    pub file_id: String,
    pub original_name: String,
    /// 建议归属。六个案件分类之一，或 `unknown`。
    pub suggestion: String,
    /// 类型判断（AI 认为这是什么文书）。
    pub doc_type: String,
    /// AI 给出的原文依据。
    pub rationale: String,
    /// **实际送出去的片段**。留痕是为了让人知道 AI 到底看了什么——
    /// 看不到输入就没法判断输出可不可信。
    pub excerpt: String,
    pub excerpt_chars: usize,
    /// 写进 `dossier_field_observations` 的 id（`source_type='ai'`）。
    pub observation_id: Option<String>,
    /// 恒 true。
    pub needs_human_confirmation: bool,
    /// 降级原因。AI 没配、抽不出文本层，都在这里说清，**不猜一个归属顶上**。
    pub degraded: Option<String>,
}

/// 一段首页/关键片段的抽取结果。
///
/// `NoTextLayer` 是**合法结果不是错误**：扫描件、图片、加密条目就是这个下场。
/// 此时说"取不到原文"比顺着文件名猜一个归属诚实得多。
pub enum Excerpt {
    Text { text: String, source: &'static str },
    NoTextLayer { reason: String },
}

/// 取首页/关键片段。**不整篇读**。
///
/// `container_chain` / `inner_path` 都给出时走包内条目：字节从包里读出来后在
/// 内存里抽，不落临时文件——临时文件会出现在别人的目录里。
pub async fn excerpt_for_item(
    source_path: &Path,
    container_chain: Option<&str>,
    inner_path: Option<&str>,
) -> Excerpt {
    if let (Some(container), Some(inner)) = (container_chain, inner_path) {
        let container = container.to_string();
        let inner = inner.to_string();
        // zip 读字节是同步 IO，丢进阻塞池，别占住 async worker。
        let bytes = tokio::task::spawn_blocking({
            let container = container.clone();
            let inner = inner.clone();
            move || read_nested_zip_entry(&container, &inner).map(|value| value.to_vec())
        })
        .await;
        return match bytes {
            Ok(Ok(bytes)) => excerpt_from_bytes(&bytes, &inner),
            Ok(Err(error)) => Excerpt::NoTextLayer {
                reason: format!("包内条目读不出：{error}"),
            },
            Err(error) => Excerpt::NoTextLayer {
                reason: format!("读取包内条目的任务被打断：{error}"),
            },
        };
    }

    if !source_path.is_file() {
        return Excerpt::NoTextLayer {
            reason: format!("文件不在预期位置：{}", source_path.display()),
        };
    }
    let lower = source_path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if lower == "pdf" {
        return match crate::parse::pdf_extractor::extract_pdf_to_markdown(source_path).await {
            Ok(markdown) => classify_excerpt(markdown, "pdf"),
            Err(error) => Excerpt::NoTextLayer {
                reason: format!("PDF 抽不出文本层（可能是扫描件）：{error}"),
            },
        };
    }
    if crate::parse::text_document::supports(source_path) {
        let path = source_path.to_path_buf();
        let read = tokio::task::spawn_blocking(move || {
            crate::parse::text_document::extract_markdown(&path)
        })
        .await;
        return match read {
            Ok(Ok(markdown)) => classify_excerpt(markdown, "document"),
            Ok(Err(error)) => Excerpt::NoTextLayer {
                reason: format!("文档抽不出文本：{error}"),
            },
            Err(error) => Excerpt::NoTextLayer {
                reason: format!("读取文档的任务被打断：{error}"),
            },
        };
    }
    Excerpt::NoTextLayer {
        reason: format!("casy 不为 .{lower} 抽文本层——不擅自加解析依赖"),
    }
}

/// 从内存字节抽片段（包内条目走这条）。
fn excerpt_from_bytes(bytes: &[u8], name: &str) -> Excerpt {
    let lower = name
        .rsplit(['/', '.'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if lower == "pdf" {
        return match pdf_extract::extract_text_from_mem(bytes) {
            Ok(text) => classify_excerpt(text, "pdf"),
            Err(error) => Excerpt::NoTextLayer {
                reason: format!("包内 PDF 抽不出文本层：{error}"),
            },
        };
    }
    let format = anydoc::Format::from_extension(&lower)
        .or_else(|| anydoc::Format::from_bytes(bytes))
        .unwrap_or(anydoc::Format::Doc);
    match anydoc::to_markdown_bytes(bytes, format) {
        Ok(markdown) => classify_excerpt(markdown, "document"),
        Err(error) => Excerpt::NoTextLayer {
            reason: format!("包内文档抽不出文本：{error}"),
        },
    }
}

/// 裁到 `SCREEN_EXCERPT_CHARS`。空文本层按 `NoTextLayer` 算。
fn classify_excerpt(text: String, source: &'static str) -> Excerpt {
    let trimmed = text.trim();
    if trimmed.chars().count() < 20 {
        return Excerpt::NoTextLayer {
            reason: format!("{source} 的文本层几乎是空的（可能是扫描件或空文件）"),
        };
    }
    let excerpt: String = trimmed.chars().take(SCREEN_EXCERPT_CHARS).collect();
    Excerpt::Text { text: excerpt, source }
}

/// 把一次 AI 初筛写进 `dossier_field_observations`（`source_type='ai'`）。
///
/// **只写观察记录，不动骨架。** 追加规格 §4.3 路径 2：初筛结果不得跳过人工
/// 确认直接落盘。所以这个函数没有任何一条 UPDATE `dossier_skeleton_items`
/// 的语句——不是忘了，是不能有。
pub fn record_doubtful_screen(
    conn: &rusqlite::Connection,
    request: &DoubtfulScreenRequest,
    result: &DoubtfulScreenResult,
) -> anyhow::Result<String> {
    let id = crate::db::new_id();
    let now = crate::db::now_local();
    conn.execute(
        "INSERT INTO dossier_field_observations
           (id, file_id, field, raw_value, normalized_value, source_type, source_locator,
            extractor, status, created_at)
         VALUES (?1, ?2, 'case_category', ?3, ?4, 'ai', ?5, ?6, 'current', ?7)",
        rusqlite::params![
            id,
            request.file_id,
            // raw_value 存 AI 给的依据 + 实际送出去的片段：看不到输入就没法判断输出。
            format!(
                "依据：{}\n--- 实际送出的片段（{} 字符，{}） ---\n{}",
                result.rationale, result.excerpt_chars, result.excerpt, result.excerpt
            ),
            result.suggestion,
            format!("{}#{}", request.build_id, request.file_id),
            // extractor 记「哪个工具 + 谁发起的」。发起者留空时写「未记录」，
            // 不拿当前登录用户顶上——未知留空。
            format!(
                "dossier-skeleton-screen:{}",
                if request.actor.trim().is_empty() {
                    "未记录"
                } else {
                    request.actor.trim()
                }
            ),
            now,
        ],
    )?;
    Ok(id)
}

// ── 命令层用的输入/输出 ─────────────────────────────────────────────────────

/// 计划预览（给界面）。字段与 `SkeletonPlan` 一一对应，但 `items` 只带
/// 界面要看的列——整份 manifest 太大，不该整份塞进 IPC。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonPlanPreview {
    pub skeleton_root: String,
    pub source_root: String,
    pub skeleton_version: i64,
    pub plan_hash: String,
    pub source_file_count: usize,
    pub physical_copy_count: usize,
    pub total_bytes: u64,
    pub directories: Vec<String>,
    pub part_targets: Vec<(String, String)>,
    pub warnings: Vec<SkeletonWarning>,
    pub groups: Vec<SkeletonPreviewGroup>,
    /// **将排除哪些**，逐项带理由。
    ///
    /// 追加需求 §7 要求计划预览显示「将排除哪些」。这一项不能省：
    /// 排除是静默发生的——一个文件没进骨架，人必须能看出它是被排除了、
    /// 以及为什么，否则「缺失」和「被排除」在界面上长得一模一样。
    pub excluded: Vec<SkeletonExcludedItem>,
}

/// 一条被排除的源文件，以及排除它的理由。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonExcludedItem {
    pub path: String,
    pub reason: String,
}

/// 预览里的一个精简分组。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonPreviewGroup {
    pub ordinal: usize,
    pub rule: String,
    pub label: String,
    pub count: usize,
    pub sample_paths: Vec<String>,
    pub category: Option<String>,
    pub attribution_level: String,
    pub attribution_confidence: String,
    pub evidence: Vec<String>,
    pub file_ids: Vec<String>,
}

/// 一次派生执行的结果。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DerivationResult {
    pub derivation_id: String,
    pub process_event_id: String,
    pub projection: String,
    pub target_path: String,
    pub written: usize,
    pub total_bytes: u64,
}

/// 一处「重档」判定需要在执行前停下来。
#[derive(Debug, Clone)]
pub struct GuardrailError {
    pub heavy_case: String,
    pub reason: String,
}

impl std::fmt::Display for GuardrailError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}（{}）", self.reason, self.heavy_case)
    }
}

impl std::error::Error for GuardrailError {}

/// 把 `GuardrailDecision` 变成错误。重档不放行。
pub fn require_tier(decision: &GuardrailDecision) -> anyhow::Result<()> {
    if decision.tier == GuardrailTier::Heavy {
        return Err(GuardrailError {
            heavy_case: decision
                .heavy_case
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
            reason: decision.reason.clone(),
        }
        .into());
    }
    Ok(())
}

/// 三级归属 → `dossier_intake.confidence`。
pub fn confidence_for_level(level: &str) -> &'static str {
    CONFIDENCE_FOR_LEVEL
        .iter()
        .find(|(candidate, _)| *candidate == level)
        .map(|(_, confidence)| *confidence)
        .unwrap_or("no_evidence")
}

/// 时间类型的合法取值（界面与迁移的 CHECK 共用一份）。
pub fn is_time_type(value: &str) -> bool {
    TIME_TYPES.contains(&value)
}

/// 归属级别的合法取值。
pub fn is_attribution_level(value: &str) -> bool {
    matches!(value, "confirmed" | "inferred_likely" | "doubtful")
}

/// 一个条目在哪个投影键下（界面筛选用）。
pub fn projection_key_of(entry: &SkeletonManifestEntry, projection: &str) -> Option<String> {
    let manifest = SkeletonManifest {
        skeleton_version: SKELETON_VERSION,
        build_id: String::new(),
        source_root: String::new(),
        skeleton_root: String::new(),
        actor: String::new(),
        created_at: String::new(),
        parts: Vec::new(),
        entries: vec![entry.clone()],
        summary: empty_summary(),
    };
    let projection = project_skeleton(&manifest, projection);
    projection.groups.into_iter().next().map(|group| group.key)
}

fn empty_summary() -> SkeletonSummary {
    SkeletonSummary {
        source_file_count: 0,
        entry_count: 0,
        blob_count: 0,
        total_bytes: 0,
        by_category: BTreeMap::new(),
        by_time_type: BTreeMap::new(),
        by_level: BTreeMap::new(),
        missing_count: 0,
        doubtful_count: 0,
        warning_count: 0,
    }
}

// ── 阶段一执行：§11 状态机 ──────────────────────────────────────────────────

/// 一条骨架构建批次（库里的那一行）。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonBuild {
    pub id: String,
    pub operation_id: String,
    pub skeleton_root: String,
    pub source_root: String,
    pub skeleton_version: i64,
    pub state: String,
    pub actor: String,
    pub source_file_count: usize,
    pub item_count: usize,
    pub blob_count: usize,
    pub total_bytes: u64,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 执行结果。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonBuildReport {
    pub build_id: String,
    pub state: String,
    pub written: usize,
    pub skipped: usize,
    pub failed: usize,
    pub total_bytes: u64,
    /// 已写出的四部分各自的落点（相对骨架根）。
    pub part_targets: Vec<(String, String)>,
    pub error: Option<String>,
}

/// §11 状态机的十个状态（与 `dossier_operations.state` / `dossier_exports.state` 同一套）。
pub const OPERATION_STATES: [&str; 10] = [
    "draft",
    "planned",
    "validating",
    "fs_prepared",
    "fs_moved",
    "db_committed",
    "verified",
    "completed",
    "needs_recovery",
    "failed",
];

fn state_rank(state: &str) -> usize {
    OPERATION_STATES
        .iter()
        .position(|candidate| *candidate == state)
        .unwrap_or(0)
}

fn set_build_state(
    conn: &rusqlite::Connection,
    build_id: &str,
    state: &str,
    error: Option<&str>,
) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE dossier_skeleton_builds SET state = ?2, error = ?3,
           updated_at = datetime('now','localtime') WHERE id = ?1",
        rusqlite::params![build_id, state, error],
    )?;
    // 操作批次的状态跟着走。两边一一对应但不共用 id 空间。
    conn.execute(
        "UPDATE dossier_operations SET state = ?2, updated_at = datetime('now','localtime')
         WHERE id = (SELECT operation_id FROM dossier_skeleton_builds WHERE id = ?1)",
        rusqlite::params![build_id, state],
    )?;
    Ok(())
}

/// 建一条构建批次。计划先行，**一个字节都不写**。
pub fn create_skeleton_build(
    conn: &rusqlite::Connection,
    plan: &SkeletonPlan,
    actor: &str,
) -> anyhow::Result<String> {
    if plan.items.is_empty() {
        anyhow::bail!(
            "计划是空的：{} 下没有可组织的内容。",
            plan.source_root
        );
    }
    let build_id = crate::db::new_id();
    let operation_id = format!("op-{build_id}");
    let now = crate::db::now_local();
    let manifest_json = serde_json::to_string(plan)?;
    conn.execute(
        "INSERT OR REPLACE INTO dossier_operations
           (id, plan_hash, state, actor, reason, created_at, updated_at)
         VALUES (?1, ?2, 'planned', ?3, 'skeleton', ?4, ?4)",
        rusqlite::params![operation_id, plan.plan_hash, actor, now],
    )?;
    conn.execute(
        "INSERT INTO dossier_skeleton_builds
           (id, operation_id, skeleton_root, source_root, skeleton_version, state, actor,
            manifest_json, source_file_count, item_count, blob_count, total_bytes, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'planned', ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
        rusqlite::params![
            build_id,
            operation_id,
            plan.skeleton_root,
            plan.source_root,
            plan.skeleton_version,
            actor,
            manifest_json,
            plan.source_file_count as i64,
            plan.items.len() as i64,
            distinct_blobs(plan) as i64,
            plan.total_bytes as i64,
            now,
        ],
    )?;
    Ok(build_id)
}

fn distinct_blobs(plan: &SkeletonPlan) -> usize {
    plan.items
        .iter()
        .map(|item| item.blob_sha256.as_str())
        .collect::<BTreeSet<_>>()
        .len()
}

/// 读一条批次。
pub fn load_skeleton_build(
    conn: &rusqlite::Connection,
    build_id: &str,
) -> anyhow::Result<Option<SkeletonBuild>> {
    let row = conn.query_row(
        "SELECT id, operation_id, skeleton_root, source_root, skeleton_version, state, actor,
                source_file_count, item_count, blob_count, total_bytes, error, created_at, updated_at
         FROM dossier_skeleton_builds WHERE id = ?1",
        rusqlite::params![build_id],
        |row| {
            Ok(SkeletonBuild {
                id: row.get(0)?,
                operation_id: row.get(1)?,
                skeleton_root: row.get(2)?,
                source_root: row.get(3)?,
                skeleton_version: row.get(4)?,
                state: row.get(5)?,
                actor: row.get(6)?,
                source_file_count: row.get::<_, i64>(7)? as usize,
                item_count: row.get::<_, i64>(8)? as usize,
                blob_count: row.get::<_, i64>(9)? as usize,
                total_bytes: row.get::<_, i64>(10)? as u64,
                error: row.get(11)?,
                created_at: row.get(12)?,
                updated_at: row.get(13)?,
            })
        },
    );
    match row {
        Ok(build) => Ok(Some(build)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// 全部批次，新的在前。
pub fn list_skeleton_builds(conn: &rusqlite::Connection) -> anyhow::Result<Vec<SkeletonBuild>> {
    let mut statement = conn.prepare(
        "SELECT id, operation_id, skeleton_root, source_root, skeleton_version, state, actor,
                source_file_count, item_count, blob_count, total_bytes, error, created_at, updated_at
         FROM dossier_skeleton_builds ORDER BY created_at DESC, id DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(SkeletonBuild {
            id: row.get(0)?,
            operation_id: row.get(1)?,
            skeleton_root: row.get(2)?,
            source_root: row.get(3)?,
            skeleton_version: row.get(4)?,
            state: row.get(5)?,
            actor: row.get(6)?,
            source_file_count: row.get::<_, i64>(7)? as usize,
            item_count: row.get::<_, i64>(8)? as usize,
            blob_count: row.get::<_, i64>(9)? as usize,
            total_bytes: row.get::<_, i64>(10)? as u64,
            error: row.get(11)?,
            created_at: row.get(12)?,
            updated_at: row.get(13)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 从库里读回计划（`manifest_json` 就是计划本身）。
pub fn load_skeleton_plan(
    conn: &rusqlite::Connection,
    build_id: &str,
) -> anyhow::Result<SkeletonPlan> {
    let json: String = conn.query_row(
        "SELECT manifest_json FROM dossier_skeleton_builds WHERE id = ?1",
        rusqlite::params![build_id],
        |row| row.get(0),
    )?;
    Ok(serde_json::from_str(&json)?)
}

/// 从磁盘读回 `.dossier-skeleton.json`。阶段二的一切派生都以它为唯一数据源。
pub fn read_skeleton_manifest(skeleton_root: &Path) -> anyhow::Result<SkeletonManifest> {
    let path = skeleton_root.join(SKELETON_MANIFEST_NAME);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| anyhow::anyhow!("读不到 {}：{error}", path.display()))?;
    Ok(serde_json::from_str(&text)?)
}

/// 执行一条批次。**唯一的物理写入口**（铁律 2）。
///
/// 状态机与 M1.4 导出引擎同构，中断后可以重入：
/// - 已 `completed` 直接回读，不重复建事件；
/// - `failed` 拒绝重跑（先回滚或新建批次）；
/// - 中间态从下一个未完成阶段接着走，已写过的文件跳过拷贝、只重算哈希。
pub fn run_skeleton(
    conn: &rusqlite::Connection,
    build_id: &str,
) -> anyhow::Result<SkeletonBuildReport> {
    let build = load_skeleton_build(conn, build_id)?
        .ok_or_else(|| anyhow::anyhow!("找不到骨架构建批次 {build_id}"))?;
    if build.state == "completed" {
        return Ok(build_report(conn, build_id, build.state.clone(), None));
    }
    if build.state == "failed" {
        anyhow::bail!(
            "骨架构建批次 {build_id} 已失败（{}）。请先回滚或新建批次，不要重跑同一批。",
            build.error.unwrap_or_else(|| "原因未记录".to_string())
        );
    }
    let plan = load_skeleton_plan(conn, build_id)?;
    let skeleton_root = PathBuf::from(&plan.skeleton_root);
    let actor = build.actor.clone();

    // ── validating：骨架根硬检查 + 逐项目标冲突 + 源可读性 ──
    if state_rank(&build.state) <= state_rank("planned") {
        set_build_state(conn, build_id, "validating", None)?;
        // 目标位置再查一次：批次可能跨了根的登记/注销。
        export::ensure_target_outside_all_roots(conn, &skeleton_root)?;
        for item in &plan.items {
            if !item.physical {
                continue; // 重复 blob 不写字节，没有目标可冲突
            }
            let destination = skeleton_root.join(&item.destination);
            // 冲突即停。不追加 -1（铁律 4）。
            if destination.symlink_metadata().is_ok() {
                let reason = format!("目标已存在：{}", destination.display());
                set_build_state(conn, build_id, "failed", Some(&reason))?;
                anyhow::bail!(
                    "目标已存在：{}。冲突策略只有 fail——不覆盖、不改名。\
                     请换一个骨架根，或先在预览里把冲突项排除。",
                    destination.display()
                );
            }
            if item.container_path.is_none() || item.inner_path.is_none() {
                let source = Path::new(&item.source_path);
                if !source.is_file() {
                    let reason = format!("源文件读不到：{}", source.display());
                    set_build_state(conn, build_id, "failed", Some(&reason))?;
                    anyhow::bail!(
                        "源文件读不到：{}。请先修复拖入文件夹的连接；\
                         骨架不会跳过读不到的文件——跳过就等于静默丢一份。",
                        source.display()
                    );
                }
            }
        }
        set_build_state(conn, build_id, "fs_prepared", None)?;
    }

    // ── fs_prepared → fs_moved：建目录 + 逐项拷贝 ──
    if state_rank(&build.state) <= state_rank("fs_prepared") {
        std::fs::create_dir_all(&skeleton_root).map_err(|error| {
            anyhow::anyhow!("建不出骨架根 {}：{error}", skeleton_root.display())
        })?;
        for relative in &plan.directories {
            let directory = skeleton_root.join(relative);
            if !directory.exists() {
                std::fs::create_dir_all(&directory)
                    .map_err(|error| anyhow::anyhow!("建不出目录 {}：{error}", directory.display()))?;
            }
        }
        let mut written = 0usize;
        for item in plan.items.iter().filter(|item| item.physical) {
            let destination = skeleton_root.join(&item.destination);
            // 重入时上一轮可能已经写过这一项：跳过拷贝，下面只重算哈希。
            if destination.symlink_metadata().is_ok() {
                written += 1;
                continue;
            }
            let result = match (&item.container_path, &item.inner_path) {
                (Some(container), Some(inner)) => {
                    let bytes = read_nested_zip_entry(container, inner)?;
                    std::fs::write(&destination, bytes)
                }
                _ => std::fs::copy(&item.source_path, &destination).map(|_| ()),
            };
            if let Err(error) = result {
                let reason = format!(
                    "写不出 {}：{error}",
                    destination.display()
                );
                set_build_state(conn, build_id, "failed", Some(&reason))?;
                anyhow::bail!(
                    "{reason}。骨架不跳过写不出的文件——跳过的文件在总览里会显示成\
                     「已整理」，而那是一次谎报。"
                );
            }
            written += 1;
        }
        set_build_state(conn, build_id, "fs_moved", None)?;
        let _ = written;
    }

    // ── fs_moved → db_committed：登记 blob / case_files / 骨架条目 ──
    if state_rank(&build.state) <= state_rank("fs_moved") {
        let now = crate::db::now_local();
        for item in plan.items.iter().filter(|item| item.physical) {
            conn.execute(
                "INSERT OR IGNORE INTO dossier_blobs (sha256, size, first_seen_at, last_verified_at)
                 VALUES (?1, ?2, ?3, ?3)",
                rusqlite::params![item.blob_sha256, item.size, now],
            )?;
            // 同一 blob 只登记一个 case_files：物理字节只有一份，两份登记会让人
            // 以为有两份东西。
            let existing: Option<String> = conn
                .query_row(
                    "SELECT id FROM case_files WHERE blob_sha256 = ?1 LIMIT 1",
                    rusqlite::params![item.blob_sha256],
                    |row| row.get(0),
                )
                .ok();
            let (file_id, needs_row) = match existing {
                Some(existing) => (existing, false),
                None => (item.file_id.clone(), true),
            };
            if needs_row {
                conn.execute(
                    "INSERT INTO case_files
                       (id, case_id, file_name, file_path, file_size, file_type, category,
                        source_type, management_mode, root_id, relative_path, blob_sha256,
                        original_name, original_path, path_state, scan_checked_at,
                        created_at, updated_at)
                     VALUES (?1, NULL, ?2, ?3, ?4, ?5, 'other', 'imported', 'managed', NULL,
                        ?6, ?7, ?8, ?9, 'stable', ?10, ?10, ?10)",
                    rusqlite::params![
                        file_id,
                        item.original_name,
                        skeleton_root.join(&item.destination).to_string_lossy().to_string(),
                        item.size,
                        extension_of(&item.original_name),
                        item.destination,
                        item.blob_sha256,
                        item.original_name,
                        item.original_path,
                        now,
                    ],
                )?;
            }
            conn.execute(
                "INSERT OR REPLACE INTO dossier_skeleton_items
                   (build_id, file_id, blob_sha256, original_name, original_path, category,
                    time_type, time_period, process_stage, attribution_level,
                    attribution_confidence, evidence_json, destination, locations_json,
                    container_path, inner_path, name_encoding, phase, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                         'committed', ?18)",
                rusqlite::params![
                    build_id,
                    file_id,
                    item.blob_sha256,
                    item.original_name,
                    item.original_path,
                    item.category,
                    item.time_type,
                    item.time_period,
                    item.process_stage,
                    item.attribution_level,
                    confidence_for_level(&item.attribution_level),
                    serde_json::to_string(&item.evidence)?,
                    item.destination,
                    serde_json::to_string(&item.locations)?,
                    item.container_path,
                    item.inner_path,
                    item.name_encoding,
                    now,
                ],
            )?;
        }
        // **不给重复 blob 插行。** 它的出现位置已经在主条目的 `locations_json` 里，
        // 而 PK 是 `(build_id, file_id)`：同一个 file_id 插两行会被 OR REPLACE
        // 悄悄合成一行，那一行的 locations 反而只剩一半。
        conn.execute(
            "UPDATE dossier_skeleton_builds SET item_count = ?2,
               updated_at = datetime('now','localtime') WHERE id = ?1",
            rusqlite::params![build_id, plan.items.len() as i64],
        )?;
        set_build_state(conn, build_id, "db_committed", None)?;
    }

    // ── db_committed → verified：逐项复核实测哈希 ──
    if state_rank(&build.state) <= state_rank("db_committed") {
        for item in plan.items.iter().filter(|item| item.physical) {
            let destination = skeleton_root.join(&item.destination);
            let facts = hash_file(&destination)?;
            if facts.sha256 != item.blob_sha256 {
                // 写坏了。**删掉那一份**，不留在骨架里冒充好的——但只删这一份，
                // 不传播到别处（铁律：删除不默认传播）。
                let _ = std::fs::remove_file(&destination);
                let reason = format!(
                    "复核实测哈希不符：{}（计划 {}，实测 {}）",
                    destination.display(),
                    &item.blob_sha256[..8.min(item.blob_sha256.len())],
                    &facts.sha256[..8.min(facts.sha256.len())]
                );
                set_build_state(conn, build_id, "failed", Some(&reason))?;
                anyhow::bail!("{reason}。已删掉这一份坏副本，没有覆盖任何东西。");
            }
            conn.execute(
                "UPDATE dossier_skeleton_items SET phase = 'verified'
                 WHERE build_id = ?1 AND file_id = ?2",
                rusqlite::params![build_id, item.file_id],
            )?;
        }
        set_build_state(conn, build_id, "verified", None)?;
    }

    // ── verified → completed：落四部分里剩下的三样 ──
    if state_rank(&build.state) <= state_rank("verified") {
        let manifest = render_manifest(&plan, build_id, &actor);
        let manifest_path = skeleton_root.join(SKELETON_MANIFEST_NAME);
        write_new(&manifest_path, &serde_json::to_string_pretty(&manifest)?)?;
        write_new(
            &skeleton_root.join(OVERVIEW_MD_NAME),
            &render_overview_md(&manifest, &plan),
        )?;
        write_new(
            &skeleton_root.join(OVERVIEW_JSON_NAME),
            &serde_json::to_string_pretty(&render_overview_json(&manifest, &plan))?,
        )?;
        let index_root = skeleton_root.join(TIME_INDEX_DIR);
        std::fs::create_dir_all(&index_root)
            .map_err(|error| anyhow::anyhow!("建不出 {}：{error}", index_root.display()))?;
        for file in render_time_index(&manifest) {
            let path = index_root.join(&file.relative_path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            write_new(&path, &file.content)?;
        }
        set_build_state(conn, build_id, "completed", None)?;
    }

    Ok(build_report(conn, build_id, "completed".to_string(), None))
}

fn build_report(
    conn: &rusqlite::Connection,
    build_id: &str,
    state: String,
    error: Option<String>,
) -> SkeletonBuildReport {
    let (written, skipped, failed) = count_item_phases(conn, build_id);
    let (total_bytes, _) = conn
        .query_row(
            "SELECT COALESCE(SUM(si.size), 0), COUNT(*) FROM dossier_skeleton_items si
             WHERE si.build_id = ?1 AND si.phase = 'verified'",
            rusqlite::params![build_id],
            |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as usize)),
        )
        .unwrap_or((0, 0));
    let plan = load_skeleton_plan(conn, build_id).ok();
    let part_targets = plan
        .map(|plan| part_targets_of(&plan))
        .unwrap_or_default();
    SkeletonBuildReport {
        build_id: build_id.to_string(),
        state,
        written,
        skipped,
        failed,
        total_bytes,
        part_targets,
        error,
    }
}

fn count_item_phases(conn: &rusqlite::Connection, build_id: &str) -> (usize, usize, usize) {
    let row: Option<(i64, i64, i64)> = conn
        .query_row(
            "SELECT
               COALESCE(SUM(CASE WHEN phase = 'verified' THEN 1 ELSE 0 END), 0),
               COALESCE(SUM(CASE WHEN phase = 'skipped' THEN 1 ELSE 0 END), 0),
               COALESCE(SUM(CASE WHEN phase = 'failed' THEN 1 ELSE 0 END), 0)
             FROM dossier_skeleton_items WHERE build_id = ?1",
            rusqlite::params![build_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok();
    match row {
        Some((written, skipped, failed)) => (
            written as usize,
            skipped as usize,
            failed as usize,
        ),
        None => (0, 0, 0),
    }
}

/// 四部分各自的落点（相对骨架根）。
pub fn part_targets_of(plan: &SkeletonPlan) -> Vec<(String, String)> {
    vec![
        (OVERVIEW_MD_NAME.to_string(), OVERVIEW_MD_NAME.to_string()),
        (
            OVERVIEW_JSON_NAME.to_string(),
            OVERVIEW_JSON_NAME.to_string(),
        ),
        (
            TIME_INDEX_DIR.to_string(),
            format!("{TIME_INDEX_DIR}/README.md"),
        ),
        (
            ENTITY_TREE_DIR.to_string(),
            format!("{ENTITY_TREE_DIR}/（六个子类，{} 份物理副本）", plan.physical_copy_count),
        ),
        (
            SKELETON_MANIFEST_NAME.to_string(),
            SKELETON_MANIFEST_NAME.to_string(),
        ),
    ]
}

/// 写一个**不许已存在**的文件。已存在即报错，绝不覆盖、绝不追加 `-1`。
fn write_new(path: &Path, content: &str) -> anyhow::Result<()> {
    if path.symlink_metadata().is_ok() {
        anyhow::bail!(
            "目标已存在：{}。骨架不覆盖已写出的文件；请换一个骨架根或先清理。",
            path.display()
        );
    }
    std::fs::write(path, content)
        .map_err(|error| anyhow::anyhow!("写不出 {}：{error}", path.display()))?;
    Ok(())
}

fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default()
}

// ── 阶段二：实体派生（经导出引擎，目标在一切根之外） ─────────────────────────

/// 把骨架的一个虚拟投影落成实体目录。
///
/// 追加规格 §5 阶段二：界面内即时切换的投影是**虚拟的**；要实体产物必须经
/// 导出引擎，且目标在**骨架根与所有已登记根之外**。所以这里做两道检查：
/// `ensure_target_outside_all_roots` 管登记根，`path_within` 管骨架根本身
/// （骨架根未必登记在 `dossier_roots` 里，不能只靠前一道）。
pub fn materialize_derivation(
    conn: &rusqlite::Connection,
    build_id: &str,
    projection: &str,
    target_root: &str,
    actor: &str,
) -> anyhow::Result<DerivationResult> {
    let build = load_skeleton_build(conn, build_id)?
        .ok_or_else(|| anyhow::anyhow!("找不到骨架构建批次 {build_id}"))?;
    if build.state != "completed" {
        anyhow::bail!(
            "批次 {build_id} 还没完成（state={}）。骨架四部分没落全，派生会漏东西。",
            build.state
        );
    }
    if !PROJECTIONS.contains(&projection) {
        anyhow::bail!(
            "不存在的投影 {projection}。可选：{}",
            PROJECTIONS.join(" / ")
        );
    }
    let target = PathBuf::from(target_root);
    export::ensure_target_outside_all_roots(conn, &target)?;
    let comparable_target = comparable(&target);
    let comparable_skeleton = comparable(Path::new(&build.skeleton_root));
    if path_within(&comparable_target, &comparable_skeleton) {
        anyhow::bail!(
            "派生目标 {} 落在骨架根 {} 之内。派生物是第二套物理树，\
             必须落在骨架根与所有已登记根之外。",
            target.display(),
            build.skeleton_root
        );
    }
    let manifest = read_skeleton_manifest(Path::new(&build.skeleton_root))?;
    let projected = project_skeleton(&manifest, projection);
    if projected.groups.is_empty() {
        anyhow::bail!("投影 {projection} 下没有可派生的内容。");
    }
    if target.symlink_metadata().is_ok() {
        anyhow::bail!(
            "目标已存在：{}。不覆盖、不改名，请换一个位置。",
            target.display()
        );
    }
    std::fs::create_dir_all(&target)
        .map_err(|error| anyhow::anyhow!("建不出目标 {}：{error}", target.display()))?;

    let derivation_id = crate::db::new_id();
    let event_id = crate::db::new_id();
    let now = crate::db::now_local();
    let mut written = 0usize;
    let mut total_bytes = 0u64;
    let mut mapping = serde_json::Map::new();
    for group in &projected.groups {
        let group_dir = target.join(sanitize_component(&group.key));
        std::fs::create_dir_all(&group_dir)
            .map_err(|error| anyhow::anyhow!("建不出 {}：{error}", group_dir.display()))?;
        let mut entries = Vec::new();
        for file_id in &group.file_ids {
            let entry = manifest
                .entries
                .iter()
                .find(|candidate| &candidate.file_id == file_id)
                .ok_or_else(|| anyhow::anyhow!("骨架里找不到 {file_id}"))?;
            let source = Path::new(&build.skeleton_root).join(&entry.destination);
            let destination = group_dir.join(sanitize_component(&entry.original_name));
            if destination.symlink_metadata().is_ok() {
                anyhow::bail!(
                    "目标已存在：{}。不覆盖、不改名。",
                    destination.display()
                );
            }
            let facts = hash_file(&source)?;
            std::fs::copy(&source, &destination).map_err(|error| {
                anyhow::anyhow!("拷不过去 {}：{error}", destination.display())
            })?;
            total_bytes += facts.size.max(0) as u64;
            written += 1;
            entries.push(serde_json::json!({
                "file_id": entry.file_id,
                "original_name": entry.original_name,
                "original_path": entry.original_path,
                "blob_sha256": entry.blob_sha256,
                "from": entry.destination,
                "to": destination.to_string_lossy(),
            }));
        }
        mapping.insert(group.key.clone(), serde_json::json!(entries));
    }

    conn.execute(
        "INSERT INTO dossier_derivations
           (id, source_representation_id, derived_representation_id, kind, mapping_json,
            status, evidence_json, created_at)
         VALUES (?1, ?2, ?3, 'compress', ?4, 'confirmed', ?5, ?6)",
        rusqlite::params![
            derivation_id,
            build_id,
            target.to_string_lossy().to_string(),
            serde_json::to_string(&serde_json::json!({
                "projection": projection,
                "groups": mapping,
            }))?,
            serde_json::to_string(&serde_json::json!({
                "skeleton_root": build.skeleton_root,
                "actor": actor,
                "note": "阶段二实体派生：以标准案卷核心骨架为唯一数据源",
            }))?,
            now,
        ],
    )?;
    conn.execute(
        "INSERT INTO dossier_process_events
           (id, type, export_id, occurred_at, actor, subject, payload_json, created_at)
         VALUES (?1, 'note', NULL, ?2, ?3, ?4, ?5, ?2)",
        rusqlite::params![
            event_id,
            now,
            actor,
            format!("案卷骨架派生：{projection}"),
            serde_json::to_string(&serde_json::json!({
                "build_id": build_id,
                "projection": projection,
                "derivation_id": derivation_id,
                "target": target.to_string_lossy(),
                "written": written,
                "total_bytes": total_bytes,
            }))?,
        ],
    )?;

    Ok(DerivationResult {
        derivation_id,
        process_event_id: event_id,
        projection: projection.to_string(),
        target_path: target.to_string_lossy().to_string(),
        written,
        total_bytes,
    })
}

/// 给界面用的计划预览。
pub fn skeleton_preview(
    conn: &rusqlite::Connection,
    build_id: &str,
) -> anyhow::Result<SkeletonPlanPreview> {
    let plan = load_skeleton_plan(conn, build_id)?;
    Ok(preview_of(&plan))
}

/// 从计划生成预览。计划期还没建批次，界面也要能看，所以单独一个函数。
pub fn preview_of(plan: &SkeletonPlan) -> SkeletonPlanPreview {
    // 分组走 folder_triage 那套规则，但**不带真文件**：分组只需要路径与归属，
    // 而这两样计划里都有。
    let mut groups: Vec<SkeletonPreviewGroup> = Vec::new();
    let mut by_key: BTreeMap<(String, String, String), Vec<usize>> = BTreeMap::new();
    for (index, item) in plan.items.iter().enumerate() {
        let rule = if item.container_path.is_some() {
            "in_container".to_string()
        } else {
            "same_directory".to_string()
        };
        by_key
            .entry((
                rule,
                parent_of(&item.destination).to_string(),
                item.attribution_level.clone(),
            ))
            .or_default()
            .push(index);
    }
    for ((rule, parent, level), indices) in by_key {
        if indices.len() < 2 {
            continue;
        }
        let first = &plan.items[indices[0]];
        groups.push(SkeletonPreviewGroup {
            ordinal: 0,
            rule,
            label: format!(
                "{}（{} 份）",
                folder_triage::display_parent(&parent),
                indices.len()
            ),
            count: indices.len(),
            sample_paths: indices
                .iter()
                .take(5)
                .map(|index| plan.items[*index].original_path.clone())
                .collect(),
            category: Some(first.category.clone()),
            attribution_level: level,
            attribution_confidence: first.attribution_confidence.clone(),
            evidence: first.evidence.clone(),
            file_ids: indices
                .iter()
                .map(|index| plan.items[*index].file_id.clone())
                .collect(),
        });
    }
    for (ordinal, group) in groups.iter_mut().enumerate() {
        group.ordinal = ordinal + 1;
    }
    SkeletonPlanPreview {
        skeleton_root: plan.skeleton_root.clone(),
        source_root: plan.source_root.clone(),
        skeleton_version: plan.skeleton_version,
        plan_hash: plan.plan_hash.clone(),
        source_file_count: plan.source_file_count,
        physical_copy_count: plan.physical_copy_count,
        total_bytes: plan.total_bytes,
        directories: plan.directories.clone(),
        part_targets: part_targets_of(plan),
        warnings: plan.warnings.clone(),
        groups,
        excluded: plan
            .items
            .iter()
            .filter_map(|item| {
                item.excluded_because
                    .as_ref()
                    .map(|reason| SkeletonExcludedItem {
                        path: item.original_path.clone(),
                        reason: reason.clone(),
                    })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dossier::folder_triage::{group_entries, DroppedEntry};
    use rusqlite::params;

    fn entry(path: &str) -> DroppedEntry {
        DroppedEntry {
            path: path.to_string(),
            container_path: None,
            inner_path: None,
            display_name: path
                .rsplit('/')
                .next()
                .unwrap_or(path)
                .to_string(),
            name_encoding: "utf-8".to_string(),
            raw_name_hex: None,
            size: Some(10),
            is_dir: false,
            encrypted: false,
            restricted: None,
            note: None,
            container_depth: 0,
        }
    }

    fn plan_of(entries: Vec<DroppedEntry>) -> SkeletonPlan {
        let attributions = folder_triage::attribute_entries(&entries);
        let scan = TriageScan {
            entries: entries.clone(),
            groups: group_entries(&entries, &attributions),
            attributions,
            unreadable_count: 0,
            restricted_container_count: 0,
            note: String::new(),
        };
        let input = SkeletonPlanInput {
            source_root: "/tmp/dropped".to_string(),
            skeleton_root: "/tmp/skeleton".to_string(),
            actor: "测试".to_string(),
            excluded_dirs: Vec::new(),
        };
        let root = Path::new(&input.source_root);
        build_plan(&scan, &scan.attributions, &input, root, &|entry, _root| {
            // 测试不需要真文件：按路径给一个稳定的假内容指纹。
            // 同名不同路径视为不同内容——去重逻辑要能区分。
            let mut hasher = Sha256::new();
            hasher.update(entry.path.as_bytes());
            Ok(Some(BlobFacts {
                sha256: hex::encode(hasher.finalize()),
                size: entry.size.unwrap_or(0).max(0),
            }))
        })
        .unwrap()
    }

    // ── 护栏 ─────────────────────────────────────────────────────────────

    #[test]
    fn light_tier_allows_confirmed_groups_without_change_note() {
        let decision = guardrail_for_adoption(&["confirmed".to_string(), "confirmed".to_string()], 1, false);
        assert_eq!(decision.tier, GuardrailTier::Light);
        assert!(decision.heavy_case.is_none());
        assert!(!decision.change_note_required, "轻档暂存不强制 change_note");
    }

    #[test]
    fn a_non_confirmed_entry_in_the_batch_forces_the_heavy_tier() {
        let decision = guardrail_for_adoption(
            &["confirmed".to_string(), "inferred_likely".to_string()],
            1,
            false,
        );
        assert_eq!(decision.tier, GuardrailTier::Heavy);
        assert_eq!(decision.heavy_case.as_deref(), Some("conflicting_overwrite"));
        assert!(decision.change_note_required);
        assert!(require_tier(&decision).is_err());
    }

    #[test]
    fn two_categories_in_one_batch_is_a_cross_case_merge() {
        let decision = guardrail_for_adoption(&["confirmed".to_string()], 2, false);
        assert_eq!(decision.heavy_case.as_deref(), Some("cross_case_merge"));
    }

    #[test]
    fn an_information_preservation_warning_forces_the_heavy_tier() {
        let decision = guardrail_for_adoption(&["confirmed".to_string()], 1, true);
        assert_eq!(
            decision.heavy_case.as_deref(),
            Some("information_preservation_warning")
        );
    }

    #[test]
    fn the_six_heavy_cases_are_all_listed_and_all_require_a_note() {
        let matrix = guardrail_matrix();
        let cases: Vec<&str> = matrix
            .iter()
            .map(|decision| decision.heavy_case.as_deref().unwrap_or(""))
            .collect();
        for expected in HEAVY_GUARD_CASES {
            assert!(cases.contains(&expected), "重档六情形少了 {expected}");
        }
        for decision in &matrix {
            assert_eq!(decision.tier, GuardrailTier::Heavy);
            assert!(decision.change_note_required);
            assert!(!decision.reason.is_empty(), "没有原因的护栏等于没有护栏");
        }
    }

    // ── 落点 ────────────────────────────────────────────────────────────

    #[test]
    fn destinations_keep_the_original_parent_directory() {
        let plan = plan_of(vec![
            entry("甲案/2024/001_受理通知书.pdf"),
            entry("甲案/2024/002_补正通知书.pdf"),
        ]);
        let destinations: Vec<&str> = plan
            .items
            .iter()
            .map(|item| item.destination.as_str())
            .collect();
        assert!(destinations
            .iter()
            .all(|path| path.starts_with("02-案件相关实体卷宗/01-程序与官方文书/甲案/2024/")));
    }

    #[test]
    fn a_container_lands_in_the_preserve_zone_not_in_a_category() {
        let plan = plan_of(vec![entry("交付/材料包.zip")]);
        assert_eq!(
            plan.items[0].category,
            "05-原始压缩包与交付集合保留区"
        );
        assert!(plan.items[0]
            .destination
            .starts_with("02-案件相关实体卷宗/05-原始压缩包与交付集合保留区/"));
    }

    #[test]
    fn an_entry_without_evidence_lands_in_the_doubtful_bucket() {
        let plan = plan_of(vec![entry("杂项/scan_001.pdf")]);
        assert_eq!(plan.items[0].category, "99-存疑待核查");
        assert_eq!(plan.items[0].attribution_level, "doubtful");
        assert!(plan
            .warnings
            .iter()
            .any(|warning| warning.kind == "doubtful"));
    }

    // ── 序号断档 ────────────────────────────────────────────────────────

    #[test]
    fn a_gap_in_a_sequence_is_reported_as_missing_not_silently_accepted() {
        let plan = plan_of(vec![
            entry("甲案/001_起诉状.pdf"),
            entry("甲案/003_答辩状.pdf"),
            entry("甲案/004_意见陈述书.pdf"),
        ]);
        let missing: Vec<&SkeletonWarning> = plan
            .warnings
            .iter()
            .filter(|warning| warning.kind == "missing")
            .collect();
        assert_eq!(missing.len(), 1, "同目录同词干的序号要合成一条警告");
        assert!(missing[0].detail.contains('2'), "{}", missing[0].detail);
    }

    #[test]
    fn a_short_sequence_is_not_reported_as_missing() {
        let plan = plan_of(vec![entry("甲案/001_起诉状.pdf"), entry("甲案/003_答辩状.pdf")]);
        assert!(!plan
            .warnings
            .iter()
            .any(|warning| warning.kind == "missing"));
    }

    // ── 总览与索引 ──────────────────────────────────────────────────────

    #[test]
    fn the_overview_lists_missing_and_doubtful_not_just_a_count() {
        let plan = plan_of(vec![
            entry("甲案/001_受理通知书.pdf"),
            entry("甲案/002_补正通知书.pdf"),
            entry("甲案/003_不受理通知书.pdf"),
            entry("杂项/scan_001.pdf"),
        ]);
        let manifest = render_manifest(&plan, "b-1", "测试");
        let md = render_overview_md(&manifest, &plan);
        assert!(md.contains("## 六、缺失项"), "必须有缺失小节");
        assert!(md.contains("## 七、存疑与待核查项"), "必须有存疑小节");
        assert!(md.contains("scan_001.pdf"), "存疑项要点名到文件");
        assert!(md.contains("## 五、原路径映射"), "原路径映射是硬要求");
        let json = render_overview_json(&manifest, &plan);
        assert!(json.get("missing").is_some());
        assert!(json.get("doubtful").is_some());
    }

    #[test]
    fn the_time_index_is_an_index_not_a_physical_tree() {
        let plan = plan_of(vec![
            entry("甲案/委托书_2026-01-05.pdf"),
            entry("甲案/受理通知书.pdf"),
        ]);
        let manifest = render_manifest(&plan, "b-2", "测试");
        let files = render_time_index(&manifest);
        let paths: Vec<&str> = files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();
        assert!(paths.contains(&"README.md"));
        assert!(
            paths.iter().any(|path| path.ends_with("2026-01.md")),
            "文件名里的年月要成分组键：{paths:?}"
        );
        assert!(
            paths.iter().any(|path| path.ends_with("未知日期.md")),
            "没有证据的进未知日期，不用 mtime 顶：{paths:?}"
        );
        let readme = files.iter().find(|f| f.relative_path == "README.md").unwrap();
        assert!(readme.content.contains("不是物理目录树"));
    }

    // ── 阶段二投影 ──────────────────────────────────────────────────────

    #[test]
    fn projections_are_virtual_and_cover_all_four_forms() {
        let plan = plan_of(vec![
            entry("甲案/程序/001_受理通知书.pdf"),
            entry("甲案/程序/002_补正通知书.pdf"),
        ]);
        let manifest = render_manifest(&plan, "b-3", "测试");
        for projection in PROJECTIONS {
            let result = project_skeleton(&manifest, projection);
            assert_eq!(result.projection, projection);
            let counted: usize = result.groups.iter().map(|group| group.count).sum();
            assert_eq!(
                counted + result.ungrouped,
                manifest.entries.len(),
                "投影 {projection} 丢了条目"
            );
        }
    }

    #[test]
    fn an_unknown_projection_puts_everything_in_ungrouped() {
        let plan = plan_of(vec![entry("甲案/001_受理通知书.pdf")]);
        let manifest = render_manifest(&plan, "b-4", "测试");
        let result = project_skeleton(&manifest, "by_teleport");
        assert!(result.groups.is_empty());
        assert_eq!(result.ungrouped, manifest.entries.len());
    }

    // ── 杂项 ────────────────────────────────────────────────────────────

    #[test]
    fn sanitize_component_refuses_traversal_and_separators() {
        assert_eq!(sanitize_component("../../etc/passwd"), "....etcpasswd");
        assert_eq!(sanitize_component("  "), "未命名");
        assert_eq!(sanitize_component("a\\b/c"), "abc");
    }

    #[test]
    fn confidence_mapping_matches_the_addendum() {
        assert_eq!(confidence_for_level("confirmed"), "certain");
        assert_eq!(confidence_for_level("inferred_likely"), "likely");
        assert_eq!(confidence_for_level("doubtful"), "no_evidence");
        assert_eq!(confidence_for_level("随便写的"), "no_evidence");
    }

    #[test]
    fn plan_hash_is_stable_for_the_same_content() {
        let plan = plan_of(vec![entry("甲案/001_受理通知书.pdf")]);
        let again = plan_of(vec![entry("甲案/001_受理通知书.pdf")]);
        assert_eq!(plan.plan_hash, again.plan_hash);
    }

    #[test]
    fn the_preview_names_what_it_will_exclude_and_why() {
        // 追加需求 §7 要求计划预览显示「将排除哪些」。这一项不能省：
        // 去重跳过是静默发生的，不说出来，界面上的「缺失」和「已去重」
        // 长得一模一样，人没法分辨该不该补。
        let base = sandbox("excluded");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        dropped_tree(&dropped);

        let preview = preview_of(&plan_for(&dropped, &skeleton));

        assert_eq!(preview.excluded.len(), 1, "第二次出现必须出现在「将排除」里");
        assert_eq!(
            preview.physical_copy_count + preview.excluded.len(),
            preview.source_file_count,
            "源文件要么复制、要么被排除，不能有第三种下场"
        );
        let excluded = &preview.excluded[0];
        assert_eq!(
            excluded.path, "甲案/程序/001_受理通知书.pdf",
            "排除项要说清是哪一条"
        );
        assert!(
            excluded.reason.contains("内容重复"),
            "排除项要说清为什么：{}",
            excluded.reason
        );
        // 理由必须指向物理字节真正的落点，否则「去哪找」还是答不了。
        assert!(
            excluded.reason.contains(ENTITY_TREE_DIR) && excluded.reason.contains("备份"),
            "理由要说出物理字节落在哪：{}",
            excluded.reason
        );
    }

    // ── 端到端：一棵真的拖入树 → 四部分底座 ────────────────────────────

    use std::fs;

    #[cfg(unix)]
    fn inode_of(metadata: &fs::Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        metadata.ino()
    }

    #[cfg(unix)]
    fn nlink_of(metadata: &fs::Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        metadata.nlink()
    }

    fn conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    fn sandbox(name: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!("casy-skeleton-{}-{}", name, crate::db::new_id()));
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn write(base: &Path, relative: &str, bytes: &[u8]) {
        let path = base.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, bytes).unwrap();
    }

    /// 一棵覆盖自检 2 全部要素的合成拖入树。
    fn dropped_tree(base: &Path) {
        // 第一类：文件名明确命中。
        write(base, "甲案/程序/001_受理通知书.pdf", b"official-1");
        write(base, "甲案/程序/002_补正通知书.pdf", b"official-2");
        write(base, "甲案/程序/003_不受理通知书.pdf", b"official-3");
        // 第二类：只靠目录名 + 兄弟文件才能推断。
        write(base, "甲案/对方证据/材料一.pdf", b"a");
        write(base, "甲案/对方证据/材料二.pdf", b"b");
        // 第三类：无意义命名。
        write(base, "甲案/杂项/scan_001.pdf", b"scan");
        write(base, "甲案/杂项/新建文档.docx", b"blank");
        // 一个带 GBK 名条目、一个加密条目的压缩包。
        let gbk: &[u8] = &[0xCE, 0xAF, 0xCD, 0xD0, 0xCA, 0xE9, 0x2E, 0x70, 0x64, 0x66];
        let zip_path = base.join("甲案/交付/材料包.zip");
        write(zip_path.parent().unwrap(), "材料包.zip", b"placeholder");
        build_raw_zip(
            &zip_path,
            &[
                // GBK 名、无 UTF-8 标志位：中文 Windows 压出来的包的真实形态。
                RawZipEntry { name: gbk, data: b"poa", encrypted: false },
                RawZipEntry { name: "普通.pdf".as_bytes(), data: b"plain", encrypted: false },
            ],
        );
        // 同一份内容的第二次出现：去重要生效。
        write(base, "甲案/备份/001_受理通知书.pdf", b"official-1");
        // 不支持的容器格式。
        write(base, "甲案/交付/原始交付.rar", b"not-a-real-rar");
    }

    /// 手写一个最小 stored ZIP。
    ///
    /// 为什么不用 `zip::ZipWriter`：它只接受 `&str` 条目名，而我们要造的正是
    /// **没有 UTF-8 标志位的 GBK 原始字节名**——那才是中文 Windows 压出来的包的
    /// 真实形态。手写还能直接把「加密标志位」置起来，不必回头去 patch 字节。
    /// （patch 也试过：本地头与中央目录的名字长度字段后面还有一个 extra 长度字段，
    /// 偏移差两位，而这种错极难从报错信息里看出来。）
    struct RawZipEntry<'a> {
        name: &'a [u8],
        data: &'a [u8],
        encrypted: bool,
    }

    fn build_raw_zip(path: &Path, entries: &[RawZipEntry<'_>]) {
        let mut local: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        let mut offset: u32 = 0;
        for entry in entries {
            let crc = crc32_ieee(entry.data);
            let name = entry.name;
            let flags: u16 = if entry.encrypted { 0x0001 } else { 0x0000 };
            let size = entry.data.len() as u32;
            let this_offset = offset;
            // 本地文件头：30 字节定长 + 名字 + 数据。
            local.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
            local.extend_from_slice(&20u16.to_le_bytes());
            local.extend_from_slice(&flags.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes()); // stored
            local.extend_from_slice(&[0, 0, 0, 0]); // time + date
            local.extend_from_slice(&crc.to_le_bytes());
            local.extend_from_slice(&size.to_le_bytes());
            local.extend_from_slice(&size.to_le_bytes());
            local.extend_from_slice(&(name.len() as u16).to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes()); // extra len
            local.extend_from_slice(name);
            local.extend_from_slice(entry.data);
            offset = local.len() as u32;
            // 中央目录记录：46 字节定长 + 名字。
            central.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]);
            central.extend_from_slice(&20u16.to_le_bytes()); // version made by
            central.extend_from_slice(&20u16.to_le_bytes()); // version needed
            central.extend_from_slice(&flags.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes()); // extra
            central.extend_from_slice(&0u16.to_le_bytes()); // comment
            central.extend_from_slice(&0u16.to_le_bytes()); // disk start
            central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            central.extend_from_slice(&this_offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let mut out = local;
        let central_offset = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&central_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        fs::write(path, out).unwrap();
    }

    /// CRC-32（IEEE，zip 用的那一版）。测试自己实现，不为此引依赖。
    fn crc32_ieee(data: &[u8]) -> u32 {
        let mut table = [0u32; 256];
        for (index, slot) in table.iter_mut().enumerate() {
            let mut value = index as u32;
            for _ in 0..8 {
                value = if value & 1 != 0 {
                    0xEDB8_8320 ^ (value >> 1)
                } else {
                    value >> 1
                };
            }
            *slot = value;
        }
        let mut crc = 0xFFFF_FFFFu32;
        for byte in data {
            crc = table[((crc ^ *byte as u32) & 0xFF) as usize] ^ (crc >> 8);
        }
        !crc
    }

    fn count_files(root: &Path) -> usize {
        fn walk(current: &Path, count: &mut usize) {
            let Ok(read) = fs::read_dir(current) else { return };
            for item in read {
                let item = item.unwrap();
                let path = item.path();
                let metadata = path.symlink_metadata().unwrap();
                if metadata.file_type().is_dir() {
                    walk(&path, count);
                } else {
                    *count += 1;
                }
            }
        }
        let mut count = 0;
        walk(root, &mut count);
        count
    }

    /// 一棵拖入树快照，用来断言全程只读。
    #[derive(Debug, PartialEq)]
    struct TreeSnapshot {
        entries: BTreeMap<String, (u64, u64, u64)>,
    }

    fn snapshot_tree(root: &Path) -> TreeSnapshot {
        let mut entries = BTreeMap::new();
        fn walk(root: &Path, current: &Path, entries: &mut BTreeMap<String, (u64, u64, u64)>) {
            let Ok(read) = fs::read_dir(current) else { return };
            for item in read {
                let Ok(item) = item else { continue };
                let path = item.path();
                let Ok(metadata) = path.symlink_metadata() else { continue };
                let key = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .to_string();
                let mtime = metadata
                    .modified()
                    .ok()
                    .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|value| value.as_nanos() as u64)
                    .unwrap_or(0);
                entries.insert(key, (metadata.len(), mtime, inode_of(&metadata)));
                if metadata.is_dir() {
                    walk(root, &path, entries);
                }
            }
        }
        walk(root, root, &mut entries);
        TreeSnapshot { entries }
    }

    fn plan_for(dropped: &Path, skeleton: &Path) -> SkeletonPlan {
        plan_skeleton(
            &conn(),
            &SkeletonPlanInput {
                source_root: dropped.to_string_lossy().to_string(),
                skeleton_root: skeleton.to_string_lossy().to_string(),
                actor: "张三".to_string(),
                excluded_dirs: Vec::new(),
            },
        )
        .unwrap()
    }

    #[test]
    fn a_full_build_produces_all_four_parts_with_one_physical_copy_per_blob() {
        let conn = conn();
        let base = sandbox("full");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        dropped_tree(&dropped);
        let before = snapshot_tree(&dropped);

        let plan = plan_for(&dropped, &skeleton);
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        let report = run_skeleton(&conn, &build_id).unwrap();
        assert_eq!(report.state, "completed");

        // 四部分齐全。
        assert!(skeleton.join(OVERVIEW_MD_NAME).is_file());
        assert!(skeleton.join(OVERVIEW_JSON_NAME).is_file());
        assert!(skeleton.join(TIME_INDEX_DIR).is_dir());
        assert!(skeleton.join(SKELETON_MANIFEST_NAME).is_file());
        for category in CASE_CATEGORIES {
            assert!(
                skeleton.join(ENTITY_TREE_DIR).join(category).is_dir(),
                "六个子类必须都在：{category}"
            );
        }

        // 同一 blob 只有一份物理字节。
        let manifest = read_skeleton_manifest(&skeleton).unwrap();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in &manifest.entries {
            *counts.entry(entry.blob_sha256.as_str()).or_insert(0) += 1;
        }
        assert!(
            counts.values().all(|count| *count == 1),
            "同一 blob 只登记一条：{counts:?}"
        );
        // 重复的那一份只记 locations。
        let duplicated = manifest
            .entries
            .iter()
            .find(|entry| entry.locations.len() > 1)
            .expect("同一内容的第二次出现必须记 locations");
        assert!(duplicated
            .locations
            .iter()
            .any(|path| path.contains("备份")));

        // 没有任何 symlink / hardlink。
        fn walk_no_links(current: &Path) {
            let Ok(read) = fs::read_dir(current) else { return };
            for item in read {
                let item = item.unwrap();
                let path = item.path();
                let metadata = path.symlink_metadata().unwrap();
                assert!(
                    metadata.file_type().is_file() || metadata.file_type().is_dir(),
                    "只允许普通文件与目录：{}",
                    path.display()
                );
                if metadata.file_type().is_file() {
                    assert_eq!(nlink_of(&metadata), 1, "不许硬链接：{}", path.display());
                }
                if metadata.file_type().is_dir() {
                    walk_no_links(&path);
                }
            }
        }
        walk_no_links(&skeleton);

        // 绑定字段齐全。
        for entry in &manifest.entries {
            assert!(!entry.file_id.is_empty());
            assert_eq!(entry.blob_sha256.len(), 64);
            assert!(!entry.original_name.is_empty());
            assert!(!entry.original_path.is_empty());
            assert!(TIME_TYPES.contains(&entry.time_type.as_str()));
            assert!(CASE_CATEGORIES.contains(&entry.case_category.as_str()));
            assert!(is_attribution_level(&entry.attribution_level));
        }

        // 总览列出缺失与存疑。
        let overview = fs::read_to_string(skeleton.join(OVERVIEW_MD_NAME)).unwrap();
        assert!(overview.contains("## 六、缺失项"));
        assert!(overview.contains("## 七、存疑与待核查项"));
        assert!(overview.contains("scan_001.pdf"), "存疑项要点名到文件");

        // 全程只读拖入树。
        assert_eq!(before, snapshot_tree(&dropped), "拖入树一个字节都不能动");

        // 重跑同一批：不重复建条目，直接回读。
        let again = run_skeleton(&conn, &build_id).unwrap();
        assert_eq!(again.state, "completed");
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_skeleton_items WHERE build_id = ?1",
                rusqlite::params![build_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count as usize, manifest.entries.len());
    }

    #[test]
    fn a_conflicting_target_stops_that_item_without_a_dash_one_suffix() {
        let conn = conn();
        let base = sandbox("conflict");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        write(&dropped, "甲案/001_受理通知书.pdf", b"official");

        let plan = plan_for(&dropped, &skeleton);
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        run_skeleton(&conn, &build_id).unwrap();

        // 同一个骨架根再来一次：目标已存在，必须报错，不许 -1。
        let plan = plan_for(&dropped, &skeleton);
        let second = create_skeleton_build(&conn, &plan, "张三").unwrap();
        let before_files = count_files(&skeleton);
        let error = run_skeleton(&conn, &second).unwrap_err().to_string();
        assert!(error.contains("目标已存在"), "{error}");
        assert!(error.contains("001_受理通知书.pdf"), "{error}");
        // 断言「没有多出第二个文件」，**不要**断言「错误信息里没有 -1」——
        // `sandbox()` 的临时目录名里带随机 id（`new_id()` 是 hex，含数字），
        // 偶发就会出现 -1，那条断言会假失败。数文件才是真的在查这件事。
        assert_eq!(
            count_files(&skeleton),
            before_files,
            "冲突只能让那一项失败，不能改名另存一份：{error}"
        );
    }

    #[test]
    fn the_source_tree_is_never_written_to() {
        let conn = conn();
        let base = sandbox("readonly");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        dropped_tree(&dropped);
        let before = snapshot_tree(&dropped);

        let plan = plan_for(&dropped, &skeleton);
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        run_skeleton(&conn, &build_id).unwrap();
        assert_eq!(before, snapshot_tree(&dropped));
    }

    #[test]
    fn a_derivation_lands_outside_the_skeleton_root_and_every_registered_root() {
        let conn = conn();
        let base = sandbox("derive");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        write(&dropped, "甲案/程序/001_受理通知书.pdf", b"official");
        write(&dropped, "甲案/程序/002_补正通知书.pdf", b"official-2");
        write(&dropped, "甲案/对方证据/材料一.pdf", b"a");

        let plan = plan_for(&dropped, &skeleton);
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        run_skeleton(&conn, &build_id).unwrap();

        let outside = base.join("派生");
        let result = materialize_derivation(
            &conn,
            &build_id,
            "by_evidence",
            &outside.to_string_lossy(),
            "张三",
        )
        .unwrap();
        assert_eq!(result.projection, "by_evidence");
        assert_eq!(result.written, 3);
        assert!(outside.is_dir());
        assert!(count_files(&outside) > 0);
        // 留痕可追溯。
        let derivations: i64 = conn
            .query_row("SELECT COUNT(*) FROM dossier_derivations", [], |row| row.get(0))
            .unwrap();
        assert_eq!(derivations, 1);
        let events: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_process_events",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(events, 1);

        // 派生目标落在骨架根之内：拒绝。
        assert!(materialize_derivation(
            &conn,
            &build_id,
            "by_evidence",
            &skeleton.join("派生").to_string_lossy(),
            "张三"
        )
        .is_err());

        // 派生目标重复：不覆盖。
        assert!(materialize_derivation(
            &conn,
            &build_id,
            "by_evidence",
            &outside.to_string_lossy(),
            "张三"
        )
        .is_err());
    }

    #[test]
    fn a_projection_is_virtual_until_you_materialize_it() {
        let conn = conn();
        let base = sandbox("virtual");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        write(&dropped, "甲案/程序/001_受理通知书.pdf", b"official");
        write(&dropped, "甲案/程序/002_补正通知书.pdf", b"official-2");

        let plan = plan_for(&dropped, &skeleton);
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        run_skeleton(&conn, &build_id).unwrap();
        let after_build = count_files(&skeleton);

        let manifest = read_skeleton_manifest(&skeleton).unwrap();
        for projection in PROJECTIONS {
            let result = project_skeleton(&manifest, projection);
            let counted: usize = result.groups.iter().map(|group| group.count).sum();
            assert_eq!(counted + result.ungrouped, manifest.entries.len());
        }
        // 投影不写任何东西。
        assert_eq!(count_files(&skeleton), after_build);
    }

    #[test]
    fn an_unsupported_container_is_kept_but_its_contents_are_declared_unknown() {
        let conn = conn();
        let base = sandbox("rar");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        write(&dropped, "交付/原始交付.rar", b"not-a-real-rar");

        let plan = plan_for(&dropped, &skeleton);
        assert!(plan
            .warnings
            .iter()
            .any(|warning| warning.kind == "unreadable"
                && warning.detail.contains("不支持透视")));
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        run_skeleton(&conn, &build_id).unwrap();
        // 包本身原样进保留区。
        assert!(skeleton
            .join(ENTITY_TREE_DIR)
            .join(RAW_CONTAINER_DIR)
            .join("交付")
            .join("原始交付.rar")
            .is_file());
        let manifest = read_skeleton_manifest(&skeleton).unwrap();
        assert_eq!(manifest.entries.len(), 1);
        assert_eq!(manifest.entries[0].case_category, RAW_CONTAINER_DIR);
    }

    #[test]
    fn an_encrypted_entry_is_kept_in_the_index_but_never_cracked() {
        let conn = conn();
        let base = sandbox("enc");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        let zip_path = dropped.join("加密包.zip");
        build_raw_zip(
            &zip_path,
            &[
                RawZipEntry { name: "普通.pdf".as_bytes(), data: b"plain", encrypted: false },
                RawZipEntry { name: "密件.pdf".as_bytes(), data: b"secret", encrypted: true },
            ],
        );

        let plan = plan_for(&dropped, &skeleton);
        assert!(plan
            .warnings
            .iter()
            .any(|warning| warning.kind == "unreadable"
                && warning.detail.contains("不尝试破解")));
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        run_skeleton(&conn, &build_id).unwrap();
        // 明文那条进了骨架，密文那条只留在总览的存疑节里。
        let manifest = read_skeleton_manifest(&skeleton).unwrap();
        assert!(manifest
            .entries
            .iter()
            .any(|entry| entry.original_name == "普通.pdf"));
        assert!(!manifest
            .entries
            .iter()
            .any(|entry| entry.original_name == "密件.pdf"));
        let overview = fs::read_to_string(skeleton.join(OVERVIEW_MD_NAME)).unwrap();
        assert!(overview.contains("密件.pdf"), "密文条目必须出现在存疑清单里");
    }

    #[test]
    fn a_gbk_named_entry_is_attributed_by_its_decoded_name() {
        let conn = conn();
        let base = sandbox("gbk");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        let gbk: &[u8] = &[0xCE, 0xAF, 0xCD, 0xD0, 0xCA, 0xE9, 0x2E, 0x70, 0x64, 0x66];
        build_raw_zip(
            &dropped.join("材料包.zip"),
            &[RawZipEntry { name: gbk, data: b"poa", encrypted: false }],
        );

        let plan = plan_for(&dropped, &skeleton);
        let item = plan
            .items
            .iter()
            .find(|item| item.inner_path.is_some())
            .expect("包内条目必须进计划");
        // 名字按 GBK 解出来了，而且据此判成了第一类。
        assert_eq!(item.original_name, "委托书.pdf");
        assert_eq!(item.name_encoding, "gbk");
        assert_eq!(item.attribution_level, "confirmed");
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        run_skeleton(&conn, &build_id).unwrap();
        let manifest = read_skeleton_manifest(&skeleton).unwrap();
        let entry = manifest
            .entries
            .iter()
            .find(|entry| entry.original_name == "委托书.pdf")
            .expect("解出名字的包内条目必须落进骨架");
        assert_eq!(entry.case_category, "02-我方提交与陈述");
    }

    #[test]
    fn the_plan_refuses_a_skeleton_root_inside_the_dropped_tree() {
        let base = sandbox("nested");
        let dropped = base.join("dropped");
        let nested = dropped.join("骨架");
        fs::create_dir_all(&nested).unwrap();
        let error = plan_skeleton(
            &conn(),
            &SkeletonPlanInput {
                source_root: dropped.to_string_lossy().to_string(),
                skeleton_root: nested.to_string_lossy().to_string(),
                actor: "张三".to_string(),
                excluded_dirs: Vec::new(),
            },
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("互相嵌套"), "{error}");
    }

    // ── 第三类 AI 初筛（追加规格 §4.3 路径 2） ──────────────────────────

    #[test]
    fn a_screen_never_lands_on_the_skeleton_and_always_needs_a_human() {
        // 硬约束一：初筛结果**不得跳过人工确认直接落盘**。
        // 这里钉住两件事——`needs_human_confirmation` 恒真，且写进库的
        // 只有 field_observations，`dossier_skeleton_items` 一行不动。
        let conn = conn();
        let base = sandbox("screen");
        let dropped = base.join("dropped");
        let skeleton = base.join("skeleton");
        fs::create_dir_all(&dropped).unwrap();
        write(&dropped, "甲案/scan_001.pdf", b"%PDF-1.4 not really a pdf");

        let plan = plan_for(&dropped, &skeleton);
        let build_id = create_skeleton_build(&conn, &plan, "张三").unwrap();
        run_skeleton(&conn, &build_id).unwrap();

        let file_id: String = conn
            .query_row(
                "SELECT file_id FROM dossier_skeleton_items WHERE build_id = ?1 LIMIT 1",
                params![build_id],
                |row| row.get(0),
            )
            .unwrap();
        let category_before: String = conn
            .query_row(
                "SELECT category FROM dossier_skeleton_items WHERE build_id = ?1 AND file_id = ?2",
                params![build_id, file_id],
                |row| row.get(0),
            )
            .unwrap();
        let destination_before: String = conn
            .query_row(
                "SELECT destination FROM dossier_skeleton_items WHERE build_id = ?1 AND file_id = ?2",
                params![build_id, file_id],
                |row| row.get(0),
            )
            .unwrap();

        let request = DoubtfulScreenRequest {
            build_id: build_id.clone(),
            file_id: file_id.clone(),
            actor: "李四".to_string(),
        };
        let result = DoubtfulScreenResult {
            build_id: build_id.clone(),
            file_id: file_id.clone(),
            original_name: "scan_001.pdf".to_string(),
            suggestion: "03-对方材料与证据".to_string(),
            doc_type: "证据".to_string(),
            rationale: "片段里写着「证据清单」".to_string(),
            excerpt: "证据清单 ……".to_string(),
            excerpt_chars: 12,
            observation_id: None,
            needs_human_confirmation: true,
            degraded: None,
        };
        let observation_id = record_doubtful_screen(&conn, &request, &result).unwrap();

        // 骨架条目一动不动：AI 说了归属，但那不是落盘的理由。
        let (category_after, destination_after): (String, String) = conn
            .query_row(
                "SELECT category, destination FROM dossier_skeleton_items
                  WHERE build_id = ?1 AND file_id = ?2",
                params![build_id, file_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(category_before, category_after, "初筛不许改骨架条目的分类");
        assert_eq!(
            destination_before, destination_after,
            "初筛不许改骨架条目的落点"
        );

        // 观察记录写进去了，source_type 是 ai，且带上了实际送出的片段。
        let (field, source_type, raw_value, extractor): (String, String, String, String) = conn
            .query_row(
                "SELECT field, source_type, raw_value, extractor
                   FROM dossier_field_observations WHERE id = ?1",
                params![observation_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(source_type, "ai");
        assert_eq!(field, "case_category");
        assert!(
            raw_value.contains("证据清单"),
            "依据要留痕：{raw_value}"
        );
        assert!(
            raw_value.contains("实际送出的片段"),
            "看不到输入就没法判断输出：{raw_value}"
        );
        // 发起者要留痕，不用当前用户顶。
        assert!(extractor.contains("李四"), "{extractor}");
    }

    #[test]
    fn an_excerpt_is_bounded_and_an_empty_text_layer_is_not_a_guess() {
        // 片段有上限：一份 500 页的案卷不该整篇送出去。
        let long: String = "甲".repeat(SCREEN_EXCERPT_CHARS * 3);
        match classify_excerpt(long, "pdf") {
            Excerpt::Text { text, .. } => {
                assert_eq!(text.chars().count(), SCREEN_EXCERPT_CHARS);
            }
            Excerpt::NoTextLayer { .. } => panic!("有文本层却报取不到"),
        }

        // 空文本层是合法结果，而且**不许**顺文件名猜一个归属。
        match classify_excerpt("   \n  ".to_string(), "pdf") {
            Excerpt::NoTextLayer { reason } => {
                assert!(reason.contains("空"), "{reason}");
            }
            Excerpt::Text { .. } => panic!("空文本层不该被当成有内容"),
        }

        // 不支持的扩展名明说抽不了，不擅自加解析依赖。
        let base = sandbox("excerpt-ext");
        fs::create_dir_all(&base).unwrap();
        let odd = base.join("演示.xyz");
        fs::write(&odd, b"whatever").unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let outcome = runtime.block_on(excerpt_for_item(&odd, None, None));
        match outcome {
            Excerpt::NoTextLayer { reason } => {
                assert!(reason.contains("xyz"), "{reason}");
                assert!(reason.contains("不擅自加解析依赖"), "{reason}");
            }
            Excerpt::Text { .. } => panic!(".xyz 没有抽取器"),
        }
    }
}
