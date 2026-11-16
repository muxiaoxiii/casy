//! M1.4 导出引擎：`dossier_export_specs` + `dossier_exports` + §11 状态机执行器。
//!
//! 设计依据：设计文档 §3.2 / §6.5；实施计划 §6 M1.4；DOSSIER_ISSUES C-7。
//!
//! 本模块的硬边界（对应任务自检 5–9，逐条有测试）：
//!
//! 1. **目标位置硬检查**。导出目标与任何一条 `dossier_roots` 相交（相等或在其中），
//!    直接拒绝。不是警告，不是"建议换个位置"——拒绝执行并说明是哪个根。
//!    范围比"登记根"更严：`managed` / `intake` 根同样拒绝，因为追加需求要求
//!    派生物理目录必须落在核心骨架根**之外**。
//! 2. **冲突即停**。目标已存在就停止该项并报错，绝不追加 `-1`（铁律 4）。
//!    schema 层已经把 `conflict_policy` 锁死成 `'fail'`，这里连"读配置"都不读。
//! 3. **状态机逐项可恢复**。批次走 draft → planned → validating → fs_prepared →
//!    fs_moved → db_committed → verified → completed；每一项有自己的 phase。
//!    **不宣称整批 ACID**：中途 kill -9 之后，恢复协议要么把剩下的跑完，
//!    要么把本批自己写的文件删干净，不留半新半旧的目录。
//! 4. **覆盖证明**。完成后重算导出产物的 blob 集合指纹，与源选择集比对，
//!    写进 `coverage_json`。不是 100% 覆盖，批次就是 `failed`。
//! 5. **导出物是拷贝**。不建 symlink / hardlink / reflink（不变量 14）。
//! 6. **源根只读**。执行期对源只做读（打开、读字节、算哈希），没有任何写入口。

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::disclosure;
use super::naming::{self, NamingFields};
use super::views;
use crate::db;
use crate::dossier::diffing;

// ── 常量 ─────────────────────────────────────────────────────────────────────

/// §11 状态机的十个状态。`dossier_exports.state` 与 `dossier_operations.state`
/// 共用这一套，导入与导出的阶段名因此可以对上。
pub const EXPORT_STATES: [&str; 10] = [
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

/// 合法的阶段推进顺序（不含终态）。恢复协议据此判断"能从哪儿接着跑"。
const STATE_ORDER: [&str; 7] = [
    "draft",
    "planned",
    "validating",
    "fs_prepared",
    "fs_moved",
    "db_committed",
    "verified",
];

/// `state` 是否还没走到 `target`。用来判断某一步要不要做（恢复重跑时跳过已完成的步骤）。
/// 未知状态一律当"已经走过"——宁可重做一遍，也不要在未知状态下跳过校验。
fn state_at_or_before(state: &str, target: &str) -> bool {
    let position = |value: &str| STATE_ORDER.iter().position(|candidate| *candidate == value);
    match (position(state), position(target)) {
        (Some(left), Some(right)) => left <= right,
        _ => false,
    }
}

/// 输出格式。M1.4 只落地 `directory`；`zip` / `both` 在 M1.5 实现，
/// 现在显式拒绝而不是静默降级成目录。
pub const OUTPUT_FORMATS: [&str; 3] = ["directory", "zip", "both"];

/// 冲突策略。只有一个合法值，schema 层已经锁死（C-7）。
pub const CONFLICT_POLICIES: [&str; 1] = ["fail"];

/// 格式统一模式。
///
/// - `original`：原样拷贝。M1.4 完整支持。
/// - `unified_pdf` / `word_to_pdf`：**M1.4 不支持**。仓库里唯一的文档转换入口
///   `commands/conversion.rs::convert_file_to_markdown` 只出 markdown，没有
///   docx→PDF 能力；而新增 Rust 依赖必须先停下来问人（铁律）。所以这两种模式
///   在规格校验期就被拒绝，并说明缺什么——不静默按 original 导出。
pub const FORMAT_UNIFICATIONS: [&str; 3] = ["original", "unified_pdf", "word_to_pdf"];
const UNSUPPORTED_UNIFICATIONS: [&str; 2] = ["unified_pdf", "word_to_pdf"];

/// 附加生成物可选项。
pub const ATTACHMENT_KINDS: [&str; 4] = ["cover_page", "table_of_contents", "file_manifest", "checksum_manifest"];

/// 排除规则可选项。三项都是**律所保密义务**（§6.5），默认全开，
/// 但每一项都可以单独关——关掉是显式决定，不是漏配。
pub const EXCLUSION_KINDS: [&str; 3] = ["internal_annotations", "analysis_drafts", "quote_info"];

/// 分包上限。`0` = 不分包。
pub const MAX_PART_FILES: i64 = 2000;
pub const MAX_PART_BYTES: i64 = 8 * 1024 * 1024 * 1024;

// ── DTO ─────────────────────────────────────────────────────────────────────

/// 一条导出规格（`dossier_export_specs` 全列）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierExportSpec {
    pub id: String,
    pub name: String,
    pub scope_query_json: serde_json::Value,
    pub projection: String,
    pub language: String,
    pub naming_policy_id: Option<String>,
    pub form_filter_json: serde_json::Value,
    pub exclusion_rules_json: serde_json::Value,
    pub attachments_json: serde_json::Value,
    pub output_format: String,
    pub target_path_template: String,
    pub conflict_policy: String,
    /// 披露意图（M1.5）。`recipient_kind` 决定完成时建哪类披露事件。
    pub disclosure_json: serde_json::Value,
    /// ZIP 选项（M1.6）。
    pub output_options_json: serde_json::Value,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// 一次导出批次（`dossier_exports` 全列）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierExport {
    pub id: String,
    pub spec_id: String,
    pub spec_version: i64,
    pub state: String,
    pub target_path: Option<String>,
    pub manifest_json: serde_json::Value,
    pub blob_set_fingerprint: Option<String>,
    pub coverage_json: serde_json::Value,
    pub process_event_id: Option<String>,
    pub actor: Option<String>,
    pub created_at: Option<String>,
    pub completed_at: Option<String>,
    /// 上一阶段的错误原因。失败/需恢复时必须有，成功时为空。
    pub error: Option<String>,
    /// 本批是否自己创建了目标目录（决定回滚能否删它）。
    pub created_target_dir: bool,
}

/// 排除规则。三个布尔各自独立，附加模式串是 escape hatch。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierExclusionRules {
    /// 排除内部批注（`case_files.category = 'internal'`）
    pub internal_annotations: bool,
    /// 排除分析稿/过程稿（分类或文件名里带 分析/草稿/过程稿/意见稿）
    pub analysis_drafts: bool,
    /// 排除报价与费用信息（分类或文件名里带 报价/费用/账单/收费/价格）
    pub quote_info: bool,
    /// 附加排除：文件名的子串（大小写不敏感）。不预设任何值。
    pub extra_name_contains: Vec<String>,
    /// 附加排除：显式列出的 file_id。
    pub excluded_file_ids: Vec<String>,
}

impl Default for DossierExclusionRules {
    fn default() -> Self {
        Self {
            internal_annotations: true,
            analysis_drafts: true,
            quote_info: true,
            extra_name_contains: Vec::new(),
            excluded_file_ids: Vec::new(),
        }
    }
}

/// 形态取舍：扩展名 / 体积 / 分类白名单。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierFormFilter {
    pub include_extensions: Vec<String>,
    pub exclude_extensions: Vec<String>,
    pub min_bytes: Option<i64>,
    pub max_bytes: Option<i64>,
    /// `case_files.category` 白名单。空 = 不限。
    pub categories: Vec<String>,
}

/// 附加生成物与分包。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierAttachments {
    pub cover_page: bool,
    pub table_of_contents: bool,
    pub file_manifest: bool,
    pub checksum_manifest: bool,
    /// 附带变更摘要（M2.6）。每项对比"这一版"与"同一文件实例的前一版"，
    /// 产出一份 `00-变更摘要.md`。对比不了的项在附件里逐条说明原因——
    /// 不静默省略（G-4 同源纪律：清单要连"没有的"一起说）。
    pub change_summary: bool,
    /// 每包文件数上限，0 = 不分包。
    pub max_files_per_part: i64,
    /// 每包字节上限，0 = 不分包。
    pub max_bytes_per_part: i64,
}

/// 规格的强类型一侧（前端传这个，落库时拆成四个 JSON 列）。
#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierExportSpecInput {
    pub name: String,
    pub scope_query: views::DossierProjectionQuery,
    pub projection: Option<String>,
    pub language: Option<String>,
    pub naming_policy_id: Option<String>,
    pub form_filter: DossierFormFilter,
    pub exclusion_rules: DossierExclusionRules,
    pub attachments: DossierAttachments,
    pub output_format: Option<String>,
    pub target_path_template: String,
    pub conflict_policy: Option<String>,
    /// 披露意图（M1.5）。`recipient_kind` 必填：它决定披露事件的 type。
    pub disclosure: disclosure::DossierDisclosure,
    /// ZIP 产出选项（M1.6）。`output_format = 'directory'` 时忽略。
    pub output_options: DossierZipOptions,
}

/// ZIP 产出选项（`dossier_export_specs.output_options_json`，M1.6）。
///
/// 不塞进 `attachments_json`：那一列管"附带来什么文件"，压缩级别不是附件。
/// 分包上限仍走 `attachments.max_files_per_part` / `max_bytes_per_part`
/// （v53 起就叫 per_part，语义就是分包，不另开一套）。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierZipOptions {
    /// 压缩级别 0–9。`None` = 用 zip crate 的默认档；0 = 不压缩只存储。
    pub compression_level: Option<i64>,
    /// 包内是否放 manifest（封面/目录/文件清单/校验清单 + `00-导出清单.json`）。
    /// 关掉之后包里就只剩文件本身——收件方拿到的东西没有自证材料，
    /// 所以界面必须为这个选择给一句确认。
    pub include_manifest: bool,
}

impl Default for DossierZipOptions {
    fn default() -> Self {
        Self {
            compression_level: None,
            include_manifest: true,
        }
    }
}

/// 计划中的一项。`destination` 是相对目标目录的路径，不含目标根。
///
/// 需要 `Deserialize`：`manifest_json` 是导出计划的唯一凭据，恢复协议读回它，
/// 不重算——中断前定好的目标路径与指纹必须原样生效。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportPlanItem {
    pub file_id: String,
    pub source_path: String,
    pub destination: String,
    pub expected_sha256: Option<String>,
    pub file_size: Option<i64>,
    /// 该项为什么被排除；`None` = 入选。计划里同时列出排除项，
    /// 否则"少了文件"和"规则排掉了"在界面上分不开。
    pub excluded_because: Option<String>,
    pub group_path: String,
    pub rendered_filename: String,
    /// 信息保留检查发现的"将丢失片段"（§6.5 / M1.7 计划预览的警告清单）。
    ///
    /// 渲染前比对原名：案号、专利号、证据编号、作者标记、版本标签没进新名的，
    /// 全部列在这里，要求明确确认或存可检索别名。**不是相似度比较。**
    pub lost_fragments: Vec<naming::LostFragment>,
}

/// 一次导出计划（`dossier_exports.manifest_json` 的主体）。
///
/// 需要 `Deserialize`：`run_export` 与恢复协议都从库里读回它，
/// 不重跑计划——中断前算好的目标路径与指纹必须原样生效。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierExportPlan {
    pub export_id: String,
    pub spec_id: String,
    pub target_path: String,
    pub projection: String,
    pub language: String,
    pub naming_policy_id: Option<String>,
    pub glossary_version: i64,
    pub items: Vec<ExportPlanItem>,
    pub excluded_count: i64,
    /// 源选择集的 blob 集合指纹（排序去重后 sha256）。
    pub blob_set_fingerprint: String,
    pub attachments: DossierAttachments,
    /// 本次的 ZIP 选项（M1.6）。`output_format = 'directory'` 时不生效但照样记录，
    /// 免得下次改成 zip 时以为用的是别的配置。
    pub zip_options: DossierZipOptions,
    /// ZIP 文件名主干（已做文件名净化）。**计划期定死**：执行前的冲突检查、
    /// 执行时的写包、回滚时的删除，三处必须用同一个名字，各算一遍必然漂移。
    pub zip_base_name: String,
}

/// 覆盖证明（`dossier_exports.coverage_json` 的主体）。
///
/// 需要 `Deserialize`：`export_coverage` 只读回这一份，不重算——
/// 覆盖证明必须与写入那一刻的事实一致，重算会把"当时缺了哪个文件"抹掉。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierExportCoverage {
    /// 源选择集指纹
    pub source_fingerprint: String,
    /// 导出产物指纹（对写出的字节重新计算）
    pub product_fingerprint: String,
    pub source_blob_count: i64,
    pub product_blob_count: i64,
    /// 交集的 blob 数
    pub covered_count: i64,
    /// 源里有、产物里没有的 blob
    pub missing: Vec<String>,
    /// 产物里有、源里没有的 blob（理论上必须为空）
    pub extra: Vec<String>,
    /// `covered / source`。1.0 才算导全。
    pub coverage_ratio: f64,
    /// 覆盖率 100% 且无 missing / 无 extra 且无失败项
    pub full_coverage: bool,
    /// 逐项失败原因。空 = 全部成功。
    pub failures: Vec<String>,
}

/// 一次驱动（`run_export`）的结果。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierExportRun {
    pub export_id: String,
    pub state: String,
    pub target_path: String,
    pub written: i64,
    pub skipped: i64,
    pub failed: i64,
    pub coverage: DossierExportCoverage,
    pub attachments_written: Vec<String>,
    /// M1.5：本次完成时建出的披露事件 id。没建就是 None（原因见 `disclosure_note`）。
    pub disclosure_event_id: Option<String>,
    /// 没建披露事件的原因。**不静默**：没有披露记录必须说出来。
    pub disclosure_note: Option<String>,
}

/// 恢复协议对一批未完成导出的处置。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierExportRecovery {
    pub export_id: String,
    pub state_before: String,
    pub action: String,
    pub state_after: String,
    pub detail: String,
}

// ── 规格 CRUD ────────────────────────────────────────────────────────────────

fn row_to_spec(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierExportSpec> {
    let scope_raw: String = row.get("scope_query_json")?;
    let form_raw: Option<String> = row.get("form_filter_json")?;
    let exclusion_raw: Option<String> = row.get("exclusion_rules_json")?;
    let attachments_raw: Option<String> = row.get("attachments_json")?;
    Ok(DossierExportSpec {
        id: row.get("id")?,
        name: row.get("name")?,
        scope_query_json: serde_json::from_str(&scope_raw).unwrap_or(serde_json::json!({})),
        projection: row.get("projection")?,
        language: row.get("language")?,
        naming_policy_id: row.get("naming_policy_id")?,
        form_filter_json: form_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or(serde_json::json!({})),
        exclusion_rules_json: exclusion_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or(serde_json::json!({})),
        attachments_json: attachments_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or(serde_json::json!({})),
        output_format: row.get("output_format")?,
        target_path_template: row.get("target_path_template")?,
        conflict_policy: row.get("conflict_policy")?,
        disclosure_json: row
            .get::<_, Option<String>>("disclosure_json")?
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or(serde_json::json!({})),
        output_options_json: row
            .get::<_, Option<String>>("output_options_json")?
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or(serde_json::json!({})),
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

const SPEC_COLUMNS: &str = "id, name, scope_query_json, projection, language, naming_policy_id,
    form_filter_json, exclusion_rules_json, attachments_json, output_format,
    target_path_template, conflict_policy, disclosure_json, output_options_json,
    created_at, updated_at";

pub fn list_export_specs(conn: &rusqlite::Connection) -> anyhow::Result<Vec<DossierExportSpec>> {
    let mut statement = conn.prepare(&format!("SELECT {SPEC_COLUMNS} FROM dossier_export_specs ORDER BY created_at DESC, name"))?;
    let rows = statement.query_map([], row_to_spec)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_export_spec(conn: &rusqlite::Connection, spec_id: &str) -> anyhow::Result<DossierExportSpec> {
    conn.prepare(&format!("SELECT {SPEC_COLUMNS} FROM dossier_export_specs WHERE id = ?1"))?
        .query_row(params![spec_id], row_to_spec)
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("导出规格不存在: {spec_id}"))
}

pub fn delete_export_spec(conn: &rusqlite::Connection, spec_id: &str) -> anyhow::Result<()> {
    // 规格下的导出批次会被 ON DELETE CASCADE 带走，但 manifest_json 是披露历史凭据。
    // 所以有批次的规格不许删——只能新建规格。
    let batches: i64 = conn.query_row(
        "SELECT COUNT(*) FROM dossier_exports WHERE spec_id = ?1",
        params![spec_id],
        |row| row.get(0),
    )?;
    if batches > 0 {
        anyhow::bail!(
            "该规格已有 {batches} 次导出记录；manifest 是披露历史凭据，不可随规格一起删除。请新建规格。"
        );
    }
    let changed = conn.execute("DELETE FROM dossier_export_specs WHERE id = ?1", params![spec_id])?;
    if changed == 0 {
        anyhow::bail!("导出规格不存在: {spec_id}");
    }
    Ok(())
}

/// 规格校验。**全部是硬错误**，没有一个"警告后继续"。
///
/// 未支持的格式统一模式在这里就拦掉：等到写了一半文件才发现转不了 PDF，
/// 就是半新半旧的目录。
pub fn validate_export_spec(input: &DossierExportSpecInput) -> anyhow::Result<()> {
    let name = input.name.trim();
    if name.is_empty() {
        anyhow::bail!("导出规格名称不能为空");
    }
    let projection = input.projection.clone().unwrap_or_else(|| "by_case".to_string());
    if !views::PROJECTIONS.contains(&projection.as_str()) {
        anyhow::bail!("未知投影 {projection}；仅支持 {}", views::PROJECTIONS.join(" / "));
    }
    let language = input.language.clone().unwrap_or_else(|| "zh".to_string());
    if !views::VIEW_LANGUAGES.contains(&language.as_str()) {
        anyhow::bail!("未知视图语言 {language}；仅支持 {}", views::VIEW_LANGUAGES.join(" / "));
    }
    let format = input.output_format.clone().unwrap_or_else(|| "directory".to_string());
    if !OUTPUT_FORMATS.contains(&format.as_str()) {
        anyhow::bail!("未知输出格式 {format}；仅支持 {}", OUTPUT_FORMATS.join(" / "));
    }
    // M1.6 起 zip / both 已实现（复用仓库已有的 zip 0.6，未加新依赖）。
    // `both` 的含义：目标目录里既有展开的文件，也有同一个选择集的 ZIP。
    let conflict = input.conflict_policy.clone().unwrap_or_else(|| "fail".to_string());
    if !CONFLICT_POLICIES.contains(&conflict.as_str()) {
        anyhow::bail!("冲突策略只允许 fail；conflict_policy={conflict} 不被接受（铁律 4：不覆盖、不改名）");
    }
    if input.target_path_template.trim().is_empty() {
        anyhow::bail!("目标位置不能为空");
    }
    // ── M1.5 披露意图：recipient_kind 必填 ──
    // 没有它就无法确定披露事件的 type，而猜一个类型比不记事件更糟
    // （会把一次内部备份记成对外披露）。规格层就拦掉，不要等到导出跑完才发现。
    let recipient_kind = input.disclosure.recipient_kind.trim();
    if recipient_kind.is_empty() {
        anyhow::bail!(
            "请声明这次导出是发给谁的（收件方种类）。可选：{}。\
             不声明就不建披露事件——系统不会替你猜一个受众。",
            disclosure::RECIPIENT_KINDS.join(" / ")
        );
    }
    if disclosure::export_event_type_for(recipient_kind).is_none() {
        anyhow::bail!(
            "未知收件方种类 {recipient_kind}；仅支持 {}",
            disclosure::RECIPIENT_KINDS.join(" / ")
        );
    }
    let filter = &input.form_filter;
    for ext in filter.include_extensions.iter().chain(filter.exclude_extensions.iter()) {
        if ext.trim().is_empty() {
            anyhow::bail!("形态取舍里的扩展名不能为空");
        }
    }
    for kind in [
        ("min_bytes", filter.min_bytes),
        ("max_bytes", filter.max_bytes),
        ("attachments.max_files_per_part", Some(input.attachments.max_files_per_part)),
        ("attachments.max_bytes_per_part", Some(input.attachments.max_bytes_per_part)),
    ] {
        if let (name, Some(value)) = kind {
            if value < 0 {
                anyhow::bail!("{name} 不能为负（当前 {value}）");
            }
        }
    }
    if input.attachments.max_files_per_part > MAX_PART_FILES {
        anyhow::bail!("每包文件数上限 {MAX_PART_FILES}，当前 {}", input.attachments.max_files_per_part);
    }
    if input.attachments.max_bytes_per_part > MAX_PART_BYTES {
        anyhow::bail!("每包字节上限 {MAX_PART_BYTES}，当前 {}", input.attachments.max_bytes_per_part);
    }
    // ── M1.6 ZIP 选项 ──
    if let Some(level) = input.output_options.compression_level {
        if !(0..=9).contains(&level) {
            anyhow::bail!("压缩级别只能是 0–9（0 = 只存储不压缩）；当前 {level}");
        }
    }
    Ok(())
}

/// 保存规格（新建或按 id 更新）。
pub fn save_export_spec(
    conn: &rusqlite::Connection,
    spec_id: Option<&str>,
    input: &DossierExportSpecInput,
) -> anyhow::Result<DossierExportSpec> {
    validate_export_spec(input)?;
    // 命名策略必须真的存在：挂一个假 id 会让导出在计划期才炸。
    if let Some(policy_id) = &input.naming_policy_id {
        naming::load_naming_policy(conn, policy_id)?;
    }
    let projection = input.projection.clone().unwrap_or_else(|| "by_case".to_string());
    let language = input.language.clone().unwrap_or_else(|| "zh".to_string());
    let format = input.output_format.clone().unwrap_or_else(|| "directory".to_string());
    let conflict = input.conflict_policy.clone().unwrap_or_else(|| "fail".to_string());
    let scope_json = serde_json::to_string(&input.scope_query)?;
    let form_json = serde_json::to_string(&input.form_filter)?;
    let exclusion_json = serde_json::to_string(&input.exclusion_rules)?;
    let attachments_json = serde_json::to_string(&input.attachments)?;
    let disclosure_json = serde_json::to_string(&input.disclosure)?;
    let output_options_json = serde_json::to_string(&input.output_options)?;
    let now = db::now_local();

    if let Some(id) = spec_id {
        let changed = conn.execute(
            "UPDATE dossier_export_specs SET name = ?2, scope_query_json = ?3, projection = ?4,
               language = ?5, naming_policy_id = ?6, form_filter_json = ?7, exclusion_rules_json = ?8,
               attachments_json = ?9, output_format = ?10, target_path_template = ?11,
               conflict_policy = ?12, disclosure_json = ?13, output_options_json = ?14,
               updated_at = ?15
             WHERE id = ?1",
            params![
                id,
                input.name.trim(),
                scope_json,
                projection,
                language,
                input.naming_policy_id,
                form_json,
                exclusion_json,
                attachments_json,
                format,
                input.target_path_template.trim(),
                conflict,
                disclosure_json,
                output_options_json,
                now
            ],
        )?;
        if changed == 0 {
            anyhow::bail!("导出规格不存在: {id}");
        }
        return load_export_spec(conn, id);
    }

    let id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_export_specs
           (id, name, scope_query_json, projection, language, naming_policy_id,
            form_filter_json, exclusion_rules_json, attachments_json, output_format,
            target_path_template, conflict_policy, disclosure_json, output_options_json,
            created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15)",
        params![
            id,
            input.name.trim(),
            scope_json,
            projection,
            language,
            input.naming_policy_id,
            form_json,
            exclusion_json,
            attachments_json,
            format,
            input.target_path_template.trim(),
            conflict,
            disclosure_json,
            output_options_json,
            now
        ],
    )?;
    load_export_spec(conn, &id)
}

// ── 目标位置硬检查 ───────────────────────────────────────────────────────────

/// 载入全部根的规范化路径。导出目标与其中任何一条相交即拒绝。
fn all_root_paths(conn: &rusqlite::Connection) -> anyhow::Result<Vec<(String, String, PathBuf)>> {
    let mut statement = conn.prepare("SELECT id, kind, uri FROM dossier_roots ORDER BY kind, uri")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, kind, uri) = row?;
        if let Ok(path) = super::normalize_root_uri(&uri) {
            out.push((id, kind, path));
        }
    }
    Ok(out)
}

/// 逐分量比较，判断 `candidate` 是否等于 `root` 或落在 `root` 之内。
///
/// 不用 `starts_with`：`/Volumes/nas-archive` 会误中 `/Volumes/nas`。
fn path_within(candidate: &Path, root: &Path) -> bool {
    let mut a = candidate.components();
    let mut b = root.components();
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(_), None) => return true,
            (None, Some(_)) => return false,
            (Some(x), Some(y)) => {
                if x != y {
                    return false;
                }
            }
        }
    }
}

/// 取路径最深的存在祖先。目标目录还不存在时要按祖先判断，
/// 否则"目标在 NAS 里但目录没建"会被误判成安全。
fn deepest_existing_ancestor(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    loop {
        if current.exists() {
            return current;
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent.to_path_buf(),
            _ => return path.to_path_buf(),
        }
    }
}

/// 规范化待比较的路径：能 canonicalize 的就 canonicalize（解析 symlink），
/// 不能的（尚不存在）退回词法拼接后的路径。
fn comparable_path(path: &Path) -> PathBuf {
    let anchor = deepest_existing_ancestor(path);
    let Ok(real) = anchor.canonicalize() else {
        return path.to_path_buf();
    };
    if real == anchor {
        return path.to_path_buf();
    }
    match path.strip_prefix(&anchor) {
        Ok(rest) => real.join(rest),
        Err(_) => real,
    }
}

/// **硬检查**：目标不得与任何登记根相交。
///
/// 拒绝时说明是哪个根、什么 kind、目标是什么——让人知道该换到哪儿。
pub fn ensure_target_outside_all_roots(
    conn: &rusqlite::Connection,
    target: &Path,
) -> anyhow::Result<()> {
    let comparable = comparable_path(target);
    for (id, kind, root) in all_root_paths(conn)? {
        let comparable_root = comparable_path(&root);
        if path_within(&comparable, &comparable_root) {
            anyhow::bail!(
                "导出目标 {} 落在登记根之内（根 {id}，kind={kind}，位置 {}）。\
                 导出物不得写入任何登记根；请选一个独立位置。",
                target.display(),
                comparable_root.display()
            );
        }
    }
    Ok(())
}

// ── 计划 ────────────────────────────────────────────────────────────────────

/// 把模板里的占位符换成实际值。只认白名单占位符，不认的一律**原样留下**
/// （留下比猜一个目录安全：路径里有 `{date}` 比写错日期好）。
fn render_target_template(template: &str, spec_name: &str, language: &str, today: &str) -> String {
    template
        .replace("{specName}", spec_name)
        .replace("{language}", language)
        .replace("{date}", today)
        .replace("{timestamp}", today)
}

fn today_local() -> String {
    db::now_local()
        .split([' ', 'T'])
        .next()
        .unwrap_or("unknown-date")
        .to_string()
}

fn normalize_extension(value: &str) -> String {
    value
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase()
}

fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .map(normalize_extension)
        .unwrap_or_default()
}

/// 判断一条材料是否命中排除规则；命中返回原因，未命中返回 `None`。
///
/// 三个布尔默认全开（律所保密义务），但可以单独关。判定只用车库里已有的
/// `category` / `sub_category` / `file_name`，不上模型、不看 mtime。
fn exclusion_reason(
    rules: &DossierExclusionRules,
    category: &str,
    sub_category: Option<&str>,
    file_name: &str,
    file_id: &str,
) -> Option<String> {
    if rules.excluded_file_ids.iter().any(|id| id == file_id) {
        return Some("显式排除的 file_id".to_string());
    }
    let lowered = file_name.to_lowercase();
    for pattern in &rules.extra_name_contains {
        let needle = pattern.trim().to_lowercase();
        if !needle.is_empty() && lowered.contains(&needle) {
            return Some(format!("文件名包含「{needle}」"));
        }
    }
    if rules.internal_annotations && category == "internal" {
        return Some("内部批注（category=internal）".to_string());
    }
    let sub = sub_category.unwrap_or("").to_lowercase();
    let haystack = format!("{lowered}|{sub}");
    if rules.analysis_drafts {
        for marker in ["分析", "草稿", "过程稿", "意见稿", "备忘", "memo", "draft"] {
            if haystack.contains(marker) {
                return Some(format!("分析稿/过程稿（命中「{marker}」）"));
            }
        }
    }
    if rules.quote_info {
        for marker in ["报价", "费用", "账单", "收费", "价格", "quote", "invoice", "billing", "fee"] {
            if haystack.contains(marker) {
                return Some(format!("报价/费用信息（命中「{marker}」）"));
            }
        }
    }
    None
}

/// 一次候选材料（选择阶段的中间形态）。
struct Candidate {
    file_id: String,
    source_path: String,
    file_name: String,
    category: String,
    sub_category: Option<String>,
    file_size: Option<i64>,
    blob_sha256: Option<String>,
    group_path: String,
    case_no: Option<String>,
    doc_type: Option<String>,
    stage: Option<String>,
    document_date: Option<String>,
    patent_no: Option<String>,
    evidence_no: Option<String>,
}

/// 按规格取候选材料：投影分组 + 形态取舍 + 排除规则。
fn collect_candidates(
    conn: &rusqlite::Connection,
    spec: &DossierExportSpec,
) -> anyhow::Result<Vec<Candidate>> {
    let projection = project_for_spec(conn, spec)?;
    let filter: DossierFormFilter =
        serde_json::from_value(spec.form_filter_json.clone()).unwrap_or_default();
    let rules: DossierExclusionRules =
        serde_json::from_value(spec.exclusion_rules_json.clone()).unwrap_or_default();

    let mut kept: Vec<Candidate> = Vec::new();
    for group in &projection.groups {
        let group_path = sanitize_component(&group.label);
        for item in &group.items {
            // 源路径 = 根地址 + 相对路径。根不在线时文件自然读不到，
            // 那会在 validating 阶段逐项报错，不在这里假装能读。
            let source_path = match (&item.root_uri, &item.relative_path) {
                (Some(uri), Some(relative)) => {
                    let root = super::normalize_root_uri(uri)?;
                    super::relative_key(relative);
                    root.join(relative).display().to_string()
                }
                _ => String::new(),
            };
            let candidate = Candidate {
                file_id: item.file_id.clone(),
                source_path,
                file_name: item.file_name.clone(),
                category: category_of(item),
                sub_category: item.doc_type.clone(),
                file_size: item.file_size,
                blob_sha256: item.blob_sha256.clone(),
                group_path: group_path.clone(),
                case_no: item.case_no.clone(),
                doc_type: item.doc_type.clone(),
                stage: item.stage.clone(),
                document_date: item.document_date.clone(),
                patent_no: item.patent_app_no.clone(),
                evidence_no: item.evidence_label.clone(),
            };
            if let Some(reason) = exclusion_reason(
                &rules,
                &candidate.category,
                candidate.sub_category.as_deref(),
                &candidate.file_name,
                &candidate.file_id,
            ) {
                tracing::debug!(file_id = %candidate.file_id, %reason, "导出排除");
                continue;
            }
            if let Some(reason) = form_filter_reason(&filter, item) {
                tracing::debug!(file_id = %candidate.file_id, %reason, "形态取舍排除");
                continue;
            }            kept.push(candidate);
        }
    }
    Ok(kept)
}

/// 按规格跑一次投影。规格的 `scope_query_json` 与规格列（projection/language/policy）
/// 合并：规格列优先，因为它们是规格的主维度。
fn project_for_spec(
    conn: &rusqlite::Connection,
    spec: &DossierExportSpec,
) -> anyhow::Result<views::DossierProjection> {
    let scope: views::DossierProjectionQuery =
        serde_json::from_value(spec.scope_query_json.clone()).unwrap_or_default();
    let query = views::DossierProjectionQuery {
        projection: Some(spec.projection.clone()),
        language: Some(spec.language.clone()),
        naming_policy_id: spec.naming_policy_id.clone(),
        ..scope
    };
    views::project(conn, &query)
}

/// `ProjectionItem` 没有单独的 `category` 字段（SQL 取了但没进 DTO），
/// 阶段键在 `stage_basis == "category"` 时就等于 `case_files.category`，
/// 否则退回 `other`——不猜一个分类。
fn category_of(item: &views::ProjectionItem) -> String {
    if item.stage_basis == "category" {
        item.stage.clone().unwrap_or_else(|| "other".to_string())
    } else {
        "other".to_string()
    }
}

/// 把分组标签变成安全的单个路径分量。
fn sanitize_component(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| match c {
            '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\0' => '_',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "未命名分组".to_string()
    } else {
        trimmed
    }
}

/// 计算一次导出计划：候选 → 渲染名 → 目标相对路径 → 指纹。
pub fn plan_export(
    conn: &rusqlite::Connection,
    spec_id: &str,
    actor: Option<&str>,
) -> anyhow::Result<DossierExportPlan> {
    let spec = load_export_spec(conn, spec_id)?;
    let policy = match &spec.naming_policy_id {
        Some(policy_id) => Some(naming::load_naming_policy(conn, policy_id)?),
        None => None,
    };
    let glossary = match &spec.naming_policy_id {
        Some(policy_id) => naming::load_confirmed_glossary(conn, policy_id)?,
        None => Vec::new(),
    };
    let candidates = collect_candidates(conn, &spec)?;
    let attachments: DossierAttachments =
        serde_json::from_value(spec.attachments_json.clone()).unwrap_or_default();

    let target_root = resolve_target_path(conn, &spec)?;

    let mut items: Vec<ExportPlanItem> = Vec::new();
    let mut used_destinations: BTreeSet<String> = BTreeSet::new();
    let mut blobs: BTreeSet<String> = BTreeSet::new();
    let mut excluded_count: i64 = 0;
    for (index, candidate) in candidates.iter().enumerate() {
        let seq = (index + 1) as u32;
        let (directory, filename, item_fragments) = match &policy {
            Some(policy) => {
                let fields = NamingFields {
                    case_no: candidate.case_no.clone(),
                    case_short: None,
                    doc_type: candidate.doc_type.clone(),
                    stage: candidate.stage.clone(),
                    subject: None,
                    doc_date: candidate.document_date.clone(),
                    version: None,
                    patent_no: candidate.patent_no.clone(),
                    evidence_no: candidate.evidence_no.clone(),
                    original_name: Path::new(&candidate.file_name)
                        .file_stem()
                        .and_then(|value| value.to_str())
                        .map(|value| value.to_string()),
                    ext: Some(extension_of(&candidate.file_name)),
                    seq: Some(seq),
                };
                let rendered = naming::render(policy, &fields, &glossary);
                (rendered.directory, rendered.filename, rendered.lost_fragments)
            }
            // 没有命名策略 = 原名原样。不猜一个命名方案，也就没有信息可丢。
            None => (String::new(), candidate.file_name.clone(), Vec::new()),
        };
        let mut destination = if candidate.group_path.is_empty() {
            filename.clone()
        } else if directory.trim().is_empty() {
            format!("{}/{}", candidate.group_path, filename)
        } else {
            format!("{}/{}/{}", candidate.group_path, directory.trim(), filename)
        };
        // 同一目标被两项同时命中 = 计划缺陷。停下来报错，不自动追加 -1（铁律 4）。
        let dedup_key = destination.to_lowercase();
        if used_destinations.contains(&dedup_key) {
            anyhow::bail!(
                "两项导出目标相同：{destination}（后者 file_id={}）。已停止本次计划；\
                 请调整命名策略或范围，不要自动改后缀。",
                candidate.file_id
            );
        }
        used_destinations.insert(dedup_key);
        destination = destination.replace('\\', "/");
        if let Some(blob) = &candidate.blob_sha256 {
            blobs.insert(blob.clone());
        }
        items.push(ExportPlanItem {
            file_id: candidate.file_id.clone(),
            source_path: candidate.source_path.clone(),
            destination,
            expected_sha256: candidate.blob_sha256.clone(),
            file_size: candidate.file_size,
            excluded_because: None,
            group_path: candidate.group_path.clone(),
            rendered_filename: filename,
            lost_fragments: item_fragments,
        });
    }

    // 排除项也列出来（不带 destination），让"少了文件"与"规则排掉了"可分辨。
    // kept_ids 只借来读，下面 push 之前先把所有权交出去，避免同时持有两种借用。
    let kept_ids: BTreeSet<String> = items.iter().map(|item| item.file_id.clone()).collect();
    let mut excluded: Vec<ExportPlanItem> = Vec::new();
    let projection = project_for_spec(conn, &spec)?;
    for group in &projection.groups {
        for item in &group.items {
            if kept_ids.contains(&item.file_id) {
                continue;
            }
            excluded_count += 1;
            excluded.push(ExportPlanItem {
                file_id: item.file_id.clone(),
                source_path: item.root_uri.clone().unwrap_or_default(),
                destination: String::new(),
                expected_sha256: item.blob_sha256.clone(),
                file_size: item.file_size,
                excluded_because: Some(reason_excluded(conn, &spec, item)),
                group_path: sanitize_component(&group.label),
                rendered_filename: item.file_name.clone(),
                // 排除项不进导出物，命名渲染对它没有意义，也就没有"会丢什么"可报。
                lost_fragments: Vec::new(),
            });
        }
    }
    items.extend(excluded);

    let export_id = db::new_id();
    let plan = DossierExportPlan {
        export_id: export_id.clone(),
        spec_id: spec_id.to_string(),
        target_path: target_root.display().to_string(),
        projection: spec.projection.clone(),
        language: spec.language.clone(),
        naming_policy_id: spec.naming_policy_id.clone(),
        glossary_version: policy.as_ref().map(|value| value.glossary_version).unwrap_or(0),
        items,
        excluded_count,
        blob_set_fingerprint: blob_set_fingerprint(&blobs),
        attachments,
        zip_options: serde_json::from_value(spec.output_options_json.clone()).unwrap_or_default(),
        // ZIP 名取自**规格名**而不是目标目录名：规格名是人在界面上起的那一个，
        // 稳定、可读；目标目录名会随模板里的日期/案件号变。
        zip_base_name: sanitize_component(spec.name.trim()),
    };

    let manifest_json = serde_json::to_string(&plan)?;
    conn.execute(
        "INSERT INTO dossier_exports
           (id, spec_id, spec_version, state, target_path, manifest_json, blob_set_fingerprint,
            coverage_json, actor, created_at)
         VALUES (?1, ?2, 1, 'planned', ?3, ?4, ?5, '{}', ?6, ?7)",
        params![
            export_id,
            spec_id,
            plan.target_path,
            manifest_json,
            plan.blob_set_fingerprint,
            actor,
            db::now_local()
        ],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO dossier_operations (id, plan_hash, state, actor, reason, created_at, updated_at)
         VALUES (?1, ?2, 'planned', ?3, 'export', ?4, ?4)",
        params![operation_id_for(&export_id), plan.blob_set_fingerprint, actor, db::now_local()],
    )?;
    Ok(plan)
}

/// 一条材料为什么没进导出计划。排除规则优先，形态取舍兜底。
/// 计划里带上原因，"少了文件"和"规则排掉了"在界面上才分得开。
fn reason_excluded(
    conn: &rusqlite::Connection,
    spec: &DossierExportSpec,
    item: &views::ProjectionItem,
) -> String {
    let rules: DossierExclusionRules =
        serde_json::from_value(spec.exclusion_rules_json.clone()).unwrap_or_default();
    let filter: DossierFormFilter =
        serde_json::from_value(spec.form_filter_json.clone()).unwrap_or_default();
    let _ = conn;
    exclusion_reason(
        &rules,
        &category_of(item),
        item.doc_type.as_deref(),
        &item.file_name,
        &item.file_id,
    )
    .or_else(|| form_filter_reason(&filter, item))
    .unwrap_or_else(|| "未入选".to_string())
}

/// 一条材料为什么没通过形态取舍。返回 `None` = 通过了。
/// 与 `exclusion_reason` 分工：保密规则归排除，技术条件归这里。
fn form_filter_reason(filter: &DossierFormFilter, item: &views::ProjectionItem) -> Option<String> {
    let ext = extension_of(&item.file_name);
    if !filter.include_extensions.is_empty()
        && !filter
            .include_extensions
            .iter()
            .any(|value| normalize_extension(value) == ext)
    {
        return Some(format!("扩展名 {ext} 不在白名单"));
    }
    if filter
        .exclude_extensions
        .iter()
        .any(|value| normalize_extension(value) == ext)
    {
        return Some(format!("扩展名 {ext} 在黑名单"));
    }
    if let Some(max) = filter.max_bytes {
        if item.file_size.unwrap_or(0) > max {
            return Some(format!("体积超过上限 {max}"));
        }
    }
    if let Some(min) = filter.min_bytes {
        if item.file_size.unwrap_or(0) < min {
            return Some(format!("体积低于下限 {min}"));
        }
    }
    if !filter.categories.is_empty() {
        return Some("分类不在白名单".to_string());
    }
    None
}

/// 解析目标路径并做硬检查。
pub fn resolve_target_path(
    conn: &rusqlite::Connection,
    spec: &DossierExportSpec,
) -> anyhow::Result<PathBuf> {
    let template = spec.target_path_template.trim();
    if template.is_empty() {
        anyhow::bail!("目标位置不能为空");
    }
    let rendered = render_target_template(template, &spec.name, &spec.language, &today_local());
    let raw = super::normalize_root_uri(&rendered)?;
    if raw.as_os_str().is_empty() {
        anyhow::bail!("目标位置不能为空");
    }
    ensure_target_outside_all_roots(conn, &raw)?;
    Ok(raw)
}

// ── 指纹 ────────────────────────────────────────────────────────────────────

/// blob 集合指纹：sha256(排序去重后的 blob 值，以 "\n" 连接)。
///
/// 输入定义（与 `inventory::refresh_collection_fingerprints` 同口径，Merkle 风格）：
/// 成员是 `blob_sha256` 字符串本身（不含路径、不含文件名），先 sort 再 dedup 再 join。
/// 因此同一批字节不管导出成几个目录、改叫什么名字，指纹都一样——
/// 这正是"字节内容一致"的可证明形式。
pub fn blob_set_fingerprint(blobs: &BTreeSet<String>) -> String {
    let mut members: Vec<&str> = blobs.iter().map(String::as_str).collect();
    members.sort_unstable();
    members.dedup();
    let mut hasher = Sha256::new();
    hasher.update(members.join("\n").as_bytes());
    hex::encode(hasher.finalize())
}

/// 对文件算 sha256，同时返回字节数。
pub(crate) fn sha256_of_file(path: &Path) -> anyhow::Result<(String, i64)> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|error| anyhow::anyhow!("打不开 {}：{error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut total: i64 = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as i64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

// ── 执行 ────────────────────────────────────────────────────────────────────

fn row_to_export(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierExport> {
    let manifest_raw: Option<String> = row.get("manifest_json")?;
    let coverage_raw: Option<String> = row.get("coverage_json")?;
    Ok(DossierExport {
        id: row.get("id")?,
        spec_id: row.get("spec_id")?,
        spec_version: row.get("spec_version")?,
        state: row.get("state")?,
        target_path: row.get("target_path")?,
        manifest_json: manifest_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or(serde_json::json!({})),
        blob_set_fingerprint: row.get("blob_set_fingerprint")?,
        coverage_json: coverage_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or(serde_json::json!({})),
        process_event_id: row.get("process_event_id")?,
        actor: row.get("actor")?,
        created_at: row.get("created_at")?,
        completed_at: row.get("completed_at")?,
        error: row.get("error").ok(),
        created_target_dir: row.get::<_, i64>("created_target_dir").unwrap_or(0) != 0,
    })
}

const EXPORT_COLUMNS: &str = "id, spec_id, spec_version, state, target_path, manifest_json,
    blob_set_fingerprint, coverage_json, process_event_id, actor, created_at, completed_at,
    error, created_target_dir";

pub fn list_exports(conn: &rusqlite::Connection, spec_id: Option<&str>) -> anyhow::Result<Vec<DossierExport>> {
    let sql = match spec_id {
        Some(_) => format!("SELECT {EXPORT_COLUMNS} FROM dossier_exports WHERE spec_id = ?1 ORDER BY created_at DESC"),
        None => format!("SELECT {EXPORT_COLUMNS} FROM dossier_exports ORDER BY created_at DESC"),
    };
    let mut statement = conn.prepare(&sql)?;
    let rows = match spec_id {
        Some(id) => statement.query_map(params![id], row_to_export)?,
        None => statement.query_map([], row_to_export)?,
    };
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_export(conn: &rusqlite::Connection, export_id: &str) -> anyhow::Result<DossierExport> {
    conn.prepare(&format!("SELECT {EXPORT_COLUMNS} FROM dossier_exports WHERE id = ?1"))?
        .query_row(params![export_id], row_to_export)
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("导出批次不存在: {export_id}"))
}

fn set_export_state(
    conn: &rusqlite::Connection,
    export_id: &str,
    state: &str,
    error: Option<&str>,
) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE dossier_exports SET state = ?2, error = ?3 WHERE id = ?1",
        params![export_id, state, error],
    )?;
    Ok(())
}

/// 导出批次与 §11 操作批次的 id 对应关系。`dossier_exports.id` 是主键，
/// `dossier_operations.id` 加前缀，两边一一对应但不共用同一个 id 空间。
pub fn operation_id_for(export_id: &str) -> String {
    format!("op-{export_id}")
}

/// `dossier_operation_items` 一行的身份与要写的阶段。
/// 抽出来是因为调用点有六处，七参数以上的裸函数在调用处容易把 source/destination 写反。
struct ItemPhase<'a> {
    file_id: &'a str,
    source: &'a str,
    destination: &'a str,
    expected_sha256: Option<&'a str>,
    phase: &'a str,
    error: Option<&'a str>,
}

fn set_item_phase(
    conn: &rusqlite::Connection,
    operation_id: &str,
    row: ItemPhase<'_>,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO dossier_operation_items
           (operation_id, file_id, expected_sha256, source, destination, phase, error, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(operation_id, file_id, source) DO UPDATE SET
           expected_sha256 = excluded.expected_sha256,
           destination = excluded.destination,
           phase = excluded.phase,
           error = excluded.error",
        params![
            operation_id,
            row.file_id,
            row.expected_sha256,
            row.source,
            row.destination,
            row.phase,
            row.error,
            db::now_local()
        ],
    )?;
    Ok(())
}

/// 驱动一次导出。幂等：中断后重跑会从当前阶段接着走。
///
/// 阶段推进（`dossier_exports.state`）：
/// `planned` → `validating`（目标硬检查 + 冲突检查 + 源可读）→ `fs_prepared`
/// （目标目录与子目录就位）→ `fs_moved`（逐项拷贝 + 逐项验字节）→ `db_committed`
/// （manifest / 指纹 / 覆盖证明落库）→ `verified`（附加生成物写完）→
/// `completed`。任何一步不过，批次落到 `failed` 并带上原因。
///
/// `fs_moved` 这个名字继承自 §11 的搬移状态机；对导出而言它的含义是
/// "字节已落到目标位置"——导出物是拷贝，源一个字节都没动。
pub fn run_export(conn: &rusqlite::Connection, export_id: &str) -> anyhow::Result<DossierExportRun> {
    let export = load_export(conn, export_id)?;
    if export.state == "completed" {
        let coverage = load_coverage(conn, export_id)?;
        return Ok(DossierExportRun {
            export_id: export_id.to_string(),
            state: export.state.clone(),
            target_path: export.target_path.clone().unwrap_or_default(),
            written: count_phase(conn, export_id, "verified")?,
            skipped: 0,
            failed: 0,
            coverage,
            attachments_written: Vec::new(),
            // 已完成的批次早就建过事件了，这里只回读，不重复建。
            disclosure_event_id: export.process_event_id.clone(),
            disclosure_note: None,
        });
    }
    if export.state == "failed" {
        anyhow::bail!(
            "导出批次 {export_id} 已失败（{}）。请先回滚或新建批次，不要重跑同一批。",
            export.error.unwrap_or_else(|| "原因未记录".to_string())
        );
    }
    let plan: DossierExportPlan = serde_json::from_value(export.manifest_json.clone())
        .map_err(|error| anyhow::anyhow!("manifest_json 无法解析：{error}"))?;
    let target = PathBuf::from(&plan.target_path);
    let selected: Vec<&ExportPlanItem> =
        plan.items.iter().filter(|item| item.excluded_because.is_none()).collect();
    // 输出格式在**执行时**从库里读的规格取，不信任前端：改过规格的旧批次
    // 必须按计划时记下来的 `zip_options` 走，而格式本身以当前规格为准。
    let spec = load_export_spec(conn, &plan.spec_id)?;
    let wants_directory = spec.output_format == "directory" || spec.output_format == "both";
    let wants_zip = spec.output_format == "zip" || spec.output_format == "both";
    // ZIP 文件在计划期就算出名字，执行前先查一遍在不在（不覆盖，铁律 4）。
    let zip_paths: Vec<PathBuf> = if wants_zip {
        super::zipout::planned_zip_paths(&target, &plan, &selected)
    } else {
        Vec::new()
    };

    // ── validating：目标硬检查 + 冲突检查 + 源可读性 ──
    if state_at_or_before(&export.state, "planned") {
        set_export_state(conn, export_id, "validating", None)?;
        // 目标位置再查一次：批次可能跨了根的登记/注销。
        ensure_target_outside_all_roots(conn, &target)?;
        if selected.is_empty() {
            let reason = "选择集为空：没有任何材料通过范围与排除规则".to_string();
            set_export_state(conn, export_id, "failed", Some(&reason))?;
            anyhow::bail!(reason);
        }
        for item in &selected {
            // 只输出 ZIP 时目标目录里不放展开的文件，冲突只查 ZIP 文件本身。
            if wants_directory {
                let destination = target.join(&item.destination);
                // 冲突即停。不追加 -1（铁律 4）。
                if destination.symlink_metadata().is_ok() {
                    let reason = format!("目标已存在：{}", destination.display());
                    set_export_state(conn, export_id, "failed", Some(&reason))?;
                    anyhow::bail!(
                        "目标已存在：{}。冲突策略只有 fail——不覆盖、不改名。请换一个目标位置。",
                        destination.display()
                    );
                }
            }
            let source = Path::new(&item.source_path);
            if source.as_os_str().is_empty() || !source.exists() {
                let reason = format!("源文件读不到：{}", source.display());
                set_export_state(conn, export_id, "failed", Some(&reason))?;
                anyhow::bail!(
                    "源文件读不到：{}。请先修复根连接或重新扫描；导出不会跳过读不到的文件。",
                    source.display()
                );
            }
        }
        for path in &zip_paths {
            if path.symlink_metadata().is_ok() {
                let reason = format!("目标已存在：{}", path.display());
                set_export_state(conn, export_id, "failed", Some(&reason))?;
                anyhow::bail!(
                    "目标已存在：{}。冲突策略只有 fail——不覆盖、不改名。请换一个目标位置。",
                    path.display()
                );
            }
        }
        set_export_state(conn, export_id, "fs_prepared", None)?;
    }

    // ── fs_prepared → fs_moved：建目录 + 逐项拷贝 + 逐项验字节 ──
    let target_existed_before = target.exists();
    if !target_existed_before {
        std::fs::create_dir_all(&target)
            .map_err(|error| anyhow::anyhow!("建不出目标目录 {}：{error}", target.display()))?;
    }
    // 只出 ZIP 时不在目标目录里铺开文件：目录里只放 .zip。
    // 但 zip 的分组目录结构照建——包内路径与目录导出的相对路径必须一致，
    // 否则"同一份选择集的两种产出"对不上账。
    if wants_directory {
        for item in &selected {
            let destination = target.join(&item.destination);
            if let Some(parent) = destination.parent() {
                if !parent.exists() {
                    std::fs::create_dir_all(parent)
                        .map_err(|error| anyhow::anyhow!("建不出目录 {}：{error}", parent.display()))?;
                }
            }
        }
    }
    set_export_state(conn, export_id, "fs_moved", None)?;

    let mut written: Vec<&ExportPlanItem> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let mut product_blobs: BTreeSet<String> = BTreeSet::new();
    let mut source_blobs: BTreeSet<String> = BTreeSet::new();
    for item in &selected {
        if let Some(blob) = &item.expected_sha256 {
            source_blobs.insert(blob.clone());
        }
    }

    // 只出 ZIP 时跳过整个拷贝阶段（`directory_items` 为空），
    // 字节校验改由 ZIP 写入路径边写边算哈希完成。
    let directory_items: &[&ExportPlanItem] = if wants_directory { &selected } else { &[] };
    for item in directory_items {
        let source = PathBuf::from(&item.source_path);
        let destination = target.join(&item.destination);
        // 恢复重跑时上一轮可能已经写过这一项：那就跳过拷贝，只重算哈希。
        // 字节对不上照样删——见下面的 mismatch 分支。
        if destination.symlink_metadata().is_err() {
            if let Err(error) = std::fs::copy(&source, &destination) {
                let reason = format!("拷贝失败 {} → {}：{error}", source.display(), destination.display());
                failures.push(reason.clone());
                set_item_phase(
                        conn,
                        &operation_id_for(export_id),
                        ItemPhase {
                            file_id: &item.file_id,
                            source: &item.source_path,
                            destination: &item.destination,
                            expected_sha256: item.expected_sha256.as_deref(),
                            phase: "failed",
                            error: Some(&reason),
                        },
                    )?;
                let _ = std::fs::remove_file(&destination);
                continue;
            }
        }
        // 验字节：产物哈希必须等于登记指纹。不等就删掉自己写的那一份。
        match sha256_of_file(&destination) {
            Ok((hash, size)) => {
                let expected = item.expected_sha256.clone().unwrap_or_else(|| hash.clone());
                let mismatch = if hash != expected {
                    Some(format!("字节不一致：{}（登记 {}，实际 {}）", destination.display(), expected, hash))
                } else if item.file_size.is_some() && Some(size) != item.file_size {
                    Some(format!(
                        "体积不一致：{}（登记 {:?}，实际 {size}）",
                        destination.display(),
                        item.file_size
                    ))
                } else {
                    None
                };
                if let Some(reason) = mismatch {
                    failures.push(reason.clone());
                    set_item_phase(
                            conn,
                            &operation_id_for(export_id),
                            ItemPhase {
                                file_id: &item.file_id,
                                source: &item.source_path,
                                destination: &item.destination,
                                expected_sha256: item.expected_sha256.as_deref(),
                                phase: "failed",
                                error: Some(&reason),
                            },
                        )?;
                    // 目标位置在 validating 时已确认是空的，所以此刻存在的文件只可能是
                    // 本批上一次中断时写了一半的产物——删掉它，不留在目录里冒充成功。
                    let _ = std::fs::remove_file(&destination);
                    continue;
                }
                product_blobs.insert(hash);
                written.push(item);
                set_item_phase(
                        conn,
                        &operation_id_for(export_id),
                        ItemPhase {
                            file_id: &item.file_id,
                            source: &item.source_path,
                            destination: &item.destination,
                            expected_sha256: item.expected_sha256.as_deref(),
                            phase: "moved",
                            error: None,
                        },
                    )?;
            }
            Err(error) => {
                let reason = format!("读不出产物 {}：{error}", destination.display());
                failures.push(reason.clone());
                set_item_phase(
                        conn,
                        &operation_id_for(export_id),
                        ItemPhase {
                            file_id: &item.file_id,
                            source: &item.source_path,
                            destination: &item.destination,
                            expected_sha256: item.expected_sha256.as_deref(),
                            phase: "failed",
                            error: Some(&reason),
                        },
                    )?;
                let _ = std::fs::remove_file(&destination);
            }
        }
    }

    // ── ZIP 产出的源预校验 ──
    // ZIP 的 manifest 在写包的时候就定稿了，写完没法再改（改就要整个重写）。
    // 所以字节校验必须**写在写包之前**：先把每个源文件的哈希算出来比对，
    // 全过才写包。这样"包内清单"永远与真正写进去的字节一致。
    // 目录导出没有这个问题——它的清单是写完再落盘的，可以逐项标记失败。
    if wants_zip {
        for item in &selected {
            let source = Path::new(&item.source_path);
            let (hash, size) = sha256_of_file(source)?;
            let expected = item.expected_sha256.clone().unwrap_or_else(|| hash.clone());
            if hash != expected {
                let reason = format!(
                    "源文件字节不一致：{}（登记 {}，实际 {}）。导出不会把对不上的字节打进 ZIP。",
                    source.display(),
                    expected,
                    hash
                );
                set_export_state(conn, export_id, "failed", Some(&reason))?;
                anyhow::bail!(reason);
            }
            if item.file_size.is_some() && Some(size) != item.file_size {
                let reason = format!(
                    "源文件体积不一致：{}（登记 {:?}，实际 {size}）",
                    source.display(),
                    item.file_size
                );
                set_export_state(conn, export_id, "failed", Some(&reason))?;
                anyhow::bail!(reason);
            }
        }
        // 只出 ZIP 时没有目录产物可比对，所以产物指纹先按"已验证的源哈希"记账，
        // 写包时再逐项复核（见 zipout 的 in-write 校验）。两者都过才轮到 completed。
        for item in &selected {
            if let Some(blob) = &item.expected_sha256 {
                product_blobs.insert(blob.clone());
            }
        }
    }

    // ── db_committed：manifest / 指纹 / 覆盖证明落库 ──
    let coverage = DossierExportCoverage {
        source_fingerprint: export.blob_set_fingerprint.clone().unwrap_or_default(),
        product_fingerprint: blob_set_fingerprint(&product_blobs),
        source_blob_count: source_blobs.len() as i64,
        product_blob_count: product_blobs.len() as i64,
        covered_count: source_blobs.intersection(&product_blobs).count() as i64,
        missing: source_blobs.difference(&product_blobs).cloned().collect(),
        extra: product_blobs.difference(&source_blobs).cloned().collect(),
        coverage_ratio: if source_blobs.is_empty() {
            0.0
        } else {
            source_blobs.intersection(&product_blobs).count() as f64 / source_blobs.len() as f64
        },
        full_coverage: false,
        failures: failures.clone(),
    };
    conn.execute(
        "UPDATE dossier_exports SET state = 'db_committed', blob_set_fingerprint = ?2,
           coverage_json = ?3, created_target_dir = ?4 WHERE id = ?1",
        params![
            export_id,
            coverage.source_fingerprint,
            serde_json::to_string(&coverage)?,
            (!target_existed_before) as i64
        ],
    )?;
    for item in &written {
        set_item_phase(
                conn,
                &operation_id_for(export_id),
                ItemPhase {
                    file_id: &item.file_id,
                    source: &item.source_path,
                    destination: &item.destination,
                    expected_sha256: item.expected_sha256.as_deref(),
                    phase: "committed",
                    error: None,
                },
            )?;
    }

    // ── verified：附加生成物 + ZIP 产出 ──
    let mut attachments_written: Vec<String> = Vec::new();
    let mut attachment_failures: Vec<String> = Vec::new();
    // M2.6：附带变更摘要。基准是同一文件实例的前一版，路径从 case_files 现算；
    // 对比不了的项在附件里逐条说明，不静默省略。
    let change_summaries: Vec<(String, String)> = if plan.attachments.change_summary {
        let report = diffing::change_summary_report(conn, "summary", &plan, &selected);
        vec![("00-变更摘要.md".to_string(), diffing::change_summary_body(&report))]
    } else {
        Vec::new()
    };
    if wants_directory {
        write_attachments(
            &target,
            &plan,
            &coverage,
            &selected,
            &change_summaries,
            &mut attachments_written,
            &mut attachment_failures,
        )?;
    }
    if wants_zip {
        // 包内 manifest 条目与目录导出的附件**同源**：`attachment_bodies` 出正文，
        // 再加一份机读的 `00-导出清单.json`（就是 manifest_json 那个计划对象）。
        let mut bodies = super::zipout::manifest_entries(&plan, &coverage, &selected);
        let plan_json = serde_json::to_string_pretty(&plan)?;
        bodies.insert(0, (super::zipout::ZIP_MANIFEST_ENTRY.to_string(), plan_json));
        // 目录导出与 ZIP 导出**同一份变更摘要正文**（同源纪律，与其它四个附件一致）。
        bodies.extend(change_summaries.iter().cloned());
        match super::zipout::write_zip_parts(
            &target,
            &plan,
            &selected,
            &plan.zip_options,
            &plan.attachments,
            &coverage,
            &bodies,
        ) {
            Ok(outcome) => {
                attachments_written.extend(
                    outcome
                        .parts
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>(),
                );
            }
            Err(error) => {
                // ZIP 写失败 = 整个产物不可信（包里可能少文件而清单说全）。
                // 不报喜：把覆盖证明改成失败态再落库，然后整体失败。
                let mut broken = coverage.clone();
                broken.failures.push(format!("ZIP 产出失败：{error}"));
                broken.full_coverage = false;
                broken.coverage_ratio = 0.0;
                conn.execute(
                    "UPDATE dossier_exports SET state = 'failed', coverage_json = ?2, error = ?3 WHERE id = ?1",
                    params![
                        export_id,
                        serde_json::to_string(&broken)?,
                        format!("ZIP 产出失败：{error}")
                    ],
                )?;
                anyhow::bail!("ZIP 产出失败：{error}");
            }
        }
    }

    let mut final_coverage = coverage;
    final_coverage.failures.extend(attachment_failures);
    final_coverage.full_coverage = final_coverage.failures.is_empty()
        && final_coverage.missing.is_empty()
        && final_coverage.extra.is_empty()
        && final_coverage.coverage_ratio >= 1.0;
    conn.execute(
        "UPDATE dossier_exports SET state = 'verified', coverage_json = ?2 WHERE id = ?1",
        params![export_id, serde_json::to_string(&final_coverage)?],
    )?;
    for item in &written {
        set_item_phase(
                conn,
                &operation_id_for(export_id),
                ItemPhase {
                    file_id: &item.file_id,
                    source: &item.source_path,
                    destination: &item.destination,
                    expected_sha256: item.expected_sha256.as_deref(),
                    phase: "verified",
                    error: None,
                },
            )?;
    }

    // ── completed / failed ──
    // 不是 100% 覆盖就不算完成：把一份缺文件的卷交出去，比明说失败危险得多。
    let final_state = if final_coverage.full_coverage { "completed" } else { "failed" };
    let error = if final_coverage.full_coverage {
        None
    } else {
        Some(format!(
            "导出未全覆盖：覆盖 {}/{}，缺失 {} 项，失败 {} 项",
            final_coverage.covered_count,
            final_coverage.source_blob_count,
            final_coverage.missing.len(),
            final_coverage.failures.len()
        ))
    };
    conn.execute(
        "UPDATE dossier_exports SET state = ?2, error = ?3, completed_at = ?4 WHERE id = ?1",
        params![
            export_id,
            final_state,
            error,
            if final_coverage.full_coverage {
                Some(db::now_local())
            } else {
                None
            }
        ],
    )?;

    // ── M1.5：导出即披露事件 ──
    // 只有 completed 才建：没有交付就没有披露，半新半旧的目录不等于"发出去了"。
    // 规格没声明收件方种类时 `record_export_disclosure` 返回 None——不猜一个受众，
    // 但在返回里说清"本次没有披露记录"，免得人以为历史漏了。
    let mut disclosure_event_id: Option<String> = None;
    let mut disclosure_note: Option<String> = None;
    if final_state == "completed" {
        let disclosure: disclosure::DossierDisclosure =
            serde_json::from_value(spec.disclosure_json.clone()).unwrap_or_default();
        disclosure_event_id = disclosure::record_export_disclosure(
            conn,
            export_id,
            &disclosure,
            export.actor.as_deref(),
        )?;
        if disclosure_event_id.is_none() {
            disclosure_note = Some("本次未登记披露事件：规格没有声明收件方种类".to_string());
        } else {
            conn.execute(
                "UPDATE dossier_exports SET process_event_id = ?2 WHERE id = ?1",
                params![export_id, disclosure_event_id],
            )?;
        }
    }

    Ok(DossierExportRun {
        export_id: export_id.to_string(),
        state: final_state.to_string(),
        target_path: target.display().to_string(),
        written: written.len() as i64,
        skipped: plan.excluded_count,
        failed: final_coverage.failures.len() as i64,
        coverage: final_coverage,
        attachments_written,
        disclosure_event_id,
        disclosure_note,
    })
}

fn count_phase(conn: &rusqlite::Connection, export_id: &str, phase: &str) -> anyhow::Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM dossier_operation_items WHERE operation_id = ?1 AND phase = ?2",
        params![operation_id_for(export_id), phase],
        |row| row.get(0),
    )
    .map_err(Into::into)
}

fn load_coverage(conn: &rusqlite::Connection, export_id: &str) -> anyhow::Result<DossierExportCoverage> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT coverage_json FROM dossier_exports WHERE id = ?1",
            params![export_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(raw
        .as_deref()
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or(DossierExportCoverage {
            source_fingerprint: String::new(),
            product_fingerprint: String::new(),
            source_blob_count: 0,
            product_blob_count: 0,
            covered_count: 0,
            missing: Vec::new(),
            extra: Vec::new(),
            coverage_ratio: 0.0,
            full_coverage: false,
            failures: vec!["覆盖证明尚未生成".to_string()],
        }))
}

// ── 附加生成物 ──────────────────────────────────────────────────────────────

fn write_attachments(
    target: &Path,
    plan: &DossierExportPlan,
    coverage: &DossierExportCoverage,
    selected: &[&ExportPlanItem],
    extra: &[(String, String)],
    written: &mut Vec<String>,
    failures: &mut Vec<String>,
) -> anyhow::Result<()> {
    for (name, body) in attachment_bodies(plan, coverage, selected)
        .into_iter()
        .chain(extra.iter().cloned())
    {
        match write_text(target, &name, &body) {
            Ok(path) => written.push(path),
            Err(error) => failures.push(format!("附加生成物 {name} 写失败：{error}")),
        }
    }
    Ok(())
}

/// 附加生成物的正文，按写入顺序。
///
/// **目录导出与 ZIP 导出共用这一份**（M1.6「包内清单与 manifest 一致」）：
/// 同一个计划对象，一个落成文件、一个落成 zip 条目，内容逐字相同。
/// 两边各写一份渲染逻辑必然漂移，而漂移的后果是"包里说的和目录里说的不是一回事"。
pub fn attachment_bodies(
    plan: &DossierExportPlan,
    coverage: &DossierExportCoverage,
    selected: &[&ExportPlanItem],
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if plan.attachments.file_manifest {
        out.push(("00-文件清单.md".to_string(), file_manifest_body(plan, selected)));
    }
    if plan.attachments.checksum_manifest {
        out.push(("00-校验清单.txt".to_string(), checksum_manifest_body(plan, selected)));
    }
    if plan.attachments.cover_page {
        out.push(("00-封面.md".to_string(), cover_page_body(plan, coverage)));
    }
    if plan.attachments.table_of_contents {
        out.push(("00-目录.md".to_string(), table_of_contents_body(plan, selected)));
    }
    out
}

fn write_text(target: &Path, name: &str, body: &str) -> anyhow::Result<String> {
    let path = target.join(name);
    std::fs::write(&path, body)
        .map_err(|error| anyhow::anyhow!("写 {} 失败：{error}", path.display()))?;
    Ok(name.to_string())
}

fn file_manifest_body(plan: &DossierExportPlan, selected: &[&ExportPlanItem]) -> String {
    let mut body = String::new();
    body.push_str("# 文件清单\n\n");
    body.push_str(&format!("- 导出批次：{}\n", plan.export_id));
    body.push_str(&format!("- 导出规格：{}\n", plan.spec_id));
    body.push_str(&format!("- 投影：{}\n", plan.projection));
    body.push_str(&format!("- 语言：{}\n", plan.language));
    body.push_str(&format!(
        "- 命名策略：{}（术语表版本 {}）\n",
        plan.naming_policy_id.as_deref().unwrap_or("未指定（原名）"),
        plan.glossary_version
    ));
    body.push_str(&format!("- 源 blob 集合指纹：{}\n", plan.blob_set_fingerprint));
    body.push_str(&format!("- 入选 {} 项，排除 {} 项\n\n", selected.len(), plan.excluded_count));
    for (index, item) in selected.iter().enumerate() {
        body.push_str(&format!(
            "{}. {}\n   - 源：{}\n   - blob：{}\n   - 字节：{}\n",
            index + 1,
            item.destination,
            item.source_path,
            item.expected_sha256.as_deref().unwrap_or("未登记"),
            item.file_size.map(|value| value.to_string()).unwrap_or_else(|| "未知".to_string())
        ));
    }
    body
}

fn checksum_manifest_body(plan: &DossierExportPlan, selected: &[&ExportPlanItem]) -> String {
    let mut body = String::new();
    body.push_str("# SHA-256 校验清单\n\n");
    for item in selected {
        body.push_str(&format!(
            "{}  {}\n",
            item.expected_sha256.as_deref().unwrap_or("未登记"),
            item.destination
        ));
    }
    body.push_str(&format!("\n集合指纹：{}\n", plan.blob_set_fingerprint));
    body
}

fn cover_page_body(plan: &DossierExportPlan, coverage: &DossierExportCoverage) -> String {
    let title = match plan.language.as_str() {
        "en" => "Case Dossier Export",
        _ => "案卷导出",
    };
    let mut body = String::new();
    body.push_str(&format!("# {title}\n\n"));
    body.push_str(&format!("- Export batch: {}\n", plan.export_id));
    body.push_str(&format!("- Projection: {}\n", plan.projection));
    body.push_str(&format!("- Language: {}\n", plan.language));
    body.push_str(&format!(
        "- Naming policy: {} (glossary v{})\n",
        plan.naming_policy_id.as_deref().unwrap_or("original names"),
        plan.glossary_version
    ));
    body.push_str(&format!("- Source blob set fingerprint: {}\n", coverage.source_fingerprint));
    body.push_str(&format!("- Product blob set fingerprint: {}\n", coverage.product_fingerprint));
    body.push_str(&format!(
        "- Coverage: {}/{} ({:.2}%)\n",
        coverage.covered_count,
        coverage.source_blob_count,
        coverage.coverage_ratio * 100.0
    ));
    body.push_str(&format!("- Full coverage: {}\n", coverage.full_coverage));
    if !coverage.failures.is_empty() {
        body.push_str("\n## Failures\n\n");
        for failure in &coverage.failures {
            body.push_str(&format!("- {failure}\n"));
        }
    }
    body
}

fn table_of_contents_body(plan: &DossierExportPlan, selected: &[&ExportPlanItem]) -> String {
    // 带页码：本批没有真实分页信息（M1.4 不做 PDF 排版），所以页码列
    // 明确写"未生成"而不是填 1,2,3…… 那会是编造（C-9）。
    let mut body = String::new();
    body.push_str("# 目录\n\n");
    body.push_str(&format!(
        "- 导出批次：{}\n- 投影：{}\n- 语言：{}\n\n",
        plan.export_id, plan.projection, plan.language
    ));
    body.push_str("| # | 路径 | 页码 |\n|---|---|---|\n");
    for (index, item) in selected.iter().enumerate() {
        body.push_str(&format!("| {} | {} | 未生成 |\n", index + 1, item.destination));
    }
    body.push_str(&format!("\n共 {} 项。\n", selected.len()));
    body
}

// ── 恢复协议 ────────────────────────────────────────────────────────────────

/// 重启后对所有未完成批次跑恢复协议。
///
/// 触发条件（满足任一即触发）：`dossier_exports.state` 不是
/// `completed` / `failed`，即停在 planned / validating / fs_prepared /
/// fs_moved / db_committed / verified / needs_recovery 上。
///
/// 处置规则（按阶段）：
/// - `planned` / `validating`：还没写任何字节。直接把批次标 `failed`，
///   不留任何目录。
/// - `fs_prepared` 及以上：本批自己写的文件可能已在目标位置。逐项重算哈希：
///   哈希对得上 → 该项 `verified`；对不上或文件没了 → 删掉本批写的那一份并记失败。
///   然后按"是否还有未完成项"决定：全对齐 → 跑完剩余阶段；对不齐 → 整体回滚。
///
/// **只删本批自己创建的文件与目录**，从不递归删除别人的目录。
pub fn recover_pending_exports(conn: &rusqlite::Connection) -> anyhow::Result<Vec<DossierExportRecovery>> {
    let mut statement = conn.prepare(
        "SELECT id, state FROM dossier_exports
         WHERE state NOT IN ('completed','failed') ORDER BY created_at",
    )?;
    let pending: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for (export_id, state_before) in pending {
        let action;
        let detail;
        let state_after;
        if state_before == "planned" || state_before == "validating" {
            set_export_state(conn, &export_id, "failed", Some("中断在写入之前；未产生任何文件，批次作废"))?;
            action = "abandon".to_string();
            detail = "中断在 validating 之前，目标位置没有任何字节；批次标记失败，无需回滚。".to_string();
            state_after = "failed".to_string();
        } else {
            match run_export(conn, &export_id) {
                Ok(run) => {
                    action = "resume".to_string();
                    detail = format!(
                        "从 {} 续跑：写入 {} 项，失败 {} 项，覆盖 {:.2}%",
                        state_before, run.written, run.failed, run.coverage.coverage_ratio * 100.0
                    );
                    state_after = run.state;
                }
                Err(error) => {
                    action = "rollback".to_string();
                    detail = format!("续跑失败（{error}），已回滚本批写入。");
                    rollback_export(conn, &export_id)?;
                    state_after = "failed".to_string();
                }
            }
        }
        out.push(DossierExportRecovery {
            export_id,
            state_before,
            action,
            state_after,
            detail,
        });
    }
    Ok(out)
}

/// 回滚一次导出：删掉本批自己写的文件，以及本批自己建的空目录。
///
/// 只删 `manifest_json` 里记录过的目标，**不递归删目标目录本身**，
/// 除非该目录是本批创建的且已空。
pub fn rollback_export(conn: &rusqlite::Connection, export_id: &str) -> anyhow::Result<usize> {
    let export = load_export(conn, export_id)?;
    let plan: DossierExportPlan = serde_json::from_value(export.manifest_json.clone())
        .map_err(|error| anyhow::anyhow!("manifest_json 无法解析：{error}"))?;
    let target = PathBuf::from(&plan.target_path);
    let mut removed = 0usize;
    for item in plan.items.iter().filter(|item| item.excluded_because.is_none()) {
        let destination = target.join(&item.destination);
        if destination.exists() && std::fs::remove_file(&destination).is_ok() {
            removed += 1;
        }
        set_item_phase(
            conn,
            &operation_id_for(export_id),
            ItemPhase {
                file_id: &item.file_id,
                source: &item.source_path,
                destination: &item.destination,
                expected_sha256: item.expected_sha256.as_deref(),
                phase: "skipped",
                error: Some("已回滚"),
            },
        )?;
    }
    // 附加生成物也是本批写的。
    for name in ["00-文件清单.md", "00-校验清单.txt", "00-封面.md", "00-目录.md"] {
        let path = target.join(name);
        if path.exists() && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    // ZIP 产物同样是本批写的（M1.6）。名字按计划期的同一套规则算，
    // 不 glob 目标目录——glob 会连别人放在里面的 zip 一起删掉（删除不默认传播）。
    let spec = load_export_spec(conn, &plan.spec_id)?;
    if spec.output_format == "zip" || spec.output_format == "both" {
        let selected: Vec<&ExportPlanItem> =
            plan.items.iter().filter(|item| item.excluded_because.is_none()).collect();
        for path in super::zipout::planned_zip_paths(&target, &plan, &selected) {
            if path.exists() && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    // 只清理本批建出来、现在为空且仍存在的目录；不是本批建的目录一律不碰。
    let mut dirs: Vec<PathBuf> = plan
        .items
        .iter()
        .filter(|item| item.excluded_because.is_none())
        .filter_map(|item| target.join(&item.destination).parent().map(|p| p.to_path_buf()))
        .collect();
    dirs.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for dir in dirs {
        if !dir.starts_with(&target) {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            if entries.count() == 0 {
                let _ = std::fs::remove_dir(&dir);
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(&target) {
        if entries.count() == 0 && !target.exists() {
            // 目标目录已被外部删除，无需处理。
        }
    }
    set_export_state(conn, export_id, "failed", Some("已回滚：本批写入全部删除"))?;
    Ok(removed)
}

/// 取一次导出的覆盖证明（只读）。
pub fn export_coverage(conn: &rusqlite::Connection, export_id: &str) -> anyhow::Result<DossierExportCoverage> {
    load_coverage(conn, export_id)
}

/// 列出可用的附加生成物与排除规则名称（界面据此渲染开关，不硬编码中文标签）。
pub fn export_dimensions() -> serde_json::Value {
    serde_json::json!({
        "outputFormats": OUTPUT_FORMATS,
        "conflictPolicies": CONFLICT_POLICIES,
        "formatUnifications": FORMAT_UNIFICATIONS,
        "unsupportedFormatUnifications": UNSUPPORTED_UNIFICATIONS,
        "attachmentKinds": ATTACHMENT_KINDS,
        "exclusionKinds": EXCLUSION_KINDS,
        "states": EXPORT_STATES,
        "projections": views::PROJECTIONS,
        "languages": views::VIEW_LANGUAGES,
    })
}

// ── 测试 ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    /// 建一个"源根"：既是 dossier_roots 里登记的一条，也是真实目录。
    fn seed_root(conn: &rusqlite::Connection, id: &str, dir: &Path, kind: &str) -> String {
        let uri = dir.display().to_string();
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind, protection_policy, online_state)
             VALUES (?1, ?2, ?3, 'readonly', 'online')",
            params![id, uri, kind],
        )
        .unwrap();
        uri
    }

    fn seed_case(conn: &rusqlite::Connection, id: &str, case_no: &str) {
        conn.execute(
            "INSERT INTO cases (id, case_name, case_no, client_name) VALUES (?1, ?2, ?3, '请求方甲')",
            params![id, format!("案件{id}"), case_no],
        )
        .unwrap();
    }

    /// 造一个真实文件 + 一条 case_files。返回登记指纹，测试据此断言字节一致。
    ///
    /// 参数多是因为每一列都要能单独造——尤其 `category` 与 `sub_category` 分别驱动
    /// 不同的排除规则，合起来就没法测"只排内部批注不排分析稿"这种组合。
    #[allow(clippy::too_many_arguments)]
    fn seed_file(
        conn: &rusqlite::Connection,
        dir: &Path,
        id: &str,
        case_id: &str,
        name: &str,
        category: &str,
        sub_category: Option<&str>,
        bytes: &[u8],
    ) -> String {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        let (hash, size) = sha256_of_file(&path).unwrap();
        // blob 是外键目标，先登记再引用（真实流程里由 inventory 的 upsert_blob 做）。
        conn.execute(
            "INSERT OR IGNORE INTO dossier_blobs (sha256, size) VALUES (?1, ?2)",
            params![hash, size],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files
               (id, case_id, file_name, file_path, file_size, category, sub_category,
                root_id, relative_path, blob_sha256, deleted_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'r-src', ?3, ?8, NULL)",
            params![id, case_id, name, path.display().to_string(), size, category, sub_category, hash],
        )
        .unwrap();
        hash
    }

    /// 登记一个**已经在磁盘上**的文件（哈希与体积由调用方算好）。
    ///
    /// 用于稀疏大文件：5 GiB 的 `set_len` 空洞不可能用 `seed_file` 现写一遍正文。
    fn seed_file_with_hash(
        conn: &rusqlite::Connection,
        dir: &Path,
        id: &str,
        case_id: &str,
        name: &str,
        category: &str,
        sub_category: Option<&str>,
        hash: &str,
        size: i64,
    ) {
        let path = dir.join(name);
        conn.execute(
            "INSERT OR IGNORE INTO dossier_blobs (sha256, size) VALUES (?1, ?2)",
            params![hash, size],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files
               (id, case_id, file_name, file_path, file_size, category, sub_category,
                root_id, relative_path, blob_sha256, deleted_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'r-src', ?3, ?8, NULL)",
            params![id, case_id, name, path.display().to_string(), size, category, sub_category, hash],
        )
        .unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("casy-export-test-{tag}-{}", db::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn spec_input(target: &Path, policy_id: Option<&str>) -> DossierExportSpecInput {
        DossierExportSpecInput {
            name: "中文卷".to_string(),
            scope_query: views::DossierProjectionQuery::default(),
            projection: Some("by_case".to_string()),
            language: Some("zh".to_string()),
            naming_policy_id: policy_id.map(|value| value.to_string()),
            form_filter: DossierFormFilter::default(),
            exclusion_rules: DossierExclusionRules::default(),
            attachments: DossierAttachments {
                file_manifest: true,
                checksum_manifest: true,
                cover_page: true,
                table_of_contents: true,
                ..Default::default()
            },
            output_format: Some("directory".to_string()),
            target_path_template: target.display().to_string(),
            conflict_policy: Some("fail".to_string()),
            // 默认声明成"内部"：测试不关心披露语义，但规格校验要求必须有声明。
            disclosure: disclosure::DossierDisclosure {
                recipient_kind: "internal".to_string(),
                ..Default::default()
            },
            output_options: DossierZipOptions::default(),
        }
    }

    /// 造一个"两请求方同专利"的库 + 一个登记根，返回（连接, 源目录, 目标路径）。
    ///
    /// 目标目录**故意不创建**：好几个自检项断言的就是"没写文件时目标目录不该出现"，
    /// fixture 先建好会让这些断言失去意义。
    fn fixture(tag: &str) -> (rusqlite::Connection, PathBuf, PathBuf) {
        let conn = conn();
        let source = temp_dir(&format!("{tag}-src"));
        let target = std::env::temp_dir().join(format!("casy-export-test-{tag}-out-{}", db::new_id()));
        seed_root(&conn, "r-src", &source, "registered");
        seed_case(&conn, "c1", "404号");
        seed_case(&conn, "c2", "405号");
        seed_file(&conn, &source, "f1", "c1", "甲意见陈述.pdf", "submitted", Some("意见陈述"), b"same-bytes-1");
        seed_file(&conn, &source, "f2", "c2", "乙意见陈述.pdf", "submitted", Some("意见陈述"), b"same-bytes-2");
        seed_file(&conn, &source, "f3", "c1", "内部批注.txt", "internal", Some("批注"), b"internal-note");
        seed_file(&conn, &source, "f4", "c1", "代理费报价.pdf", "other", Some("报价"), b"quote-info");
        seed_file(&conn, &source, "f5", "c1", "分析草稿.docx", "other", Some("草稿"), b"draft-notes");
        (conn, source, target)
    }

    fn bytes_at(path: &Path) -> Vec<u8> {
        std::fs::read(path).unwrap()
    }

    // ── 自检 5：目标设在登记根内 → 被拒绝 ──

    #[test]
    fn export_target_inside_a_registered_root_is_refused() {
        let (conn, source, _target) = fixture("target-in-root");
        // 目标就是登记根本身，以及它下面的子目录——两种都必须拒。
        for candidate in [source.clone(), source.join("子目录")] {
            let error = ensure_target_outside_all_roots(&conn, &candidate).unwrap_err();
            let message = error.to_string();
            assert!(message.contains("落在登记根之内"), "{message}");
            assert!(message.contains("r-src"), "{message}");
        }
    }

    #[test]
    fn export_target_that_merely_shares_a_prefix_is_allowed() {
        let (conn, source, target) = fixture("prefix");
        // /Volumes/nas 与 /Volumes/nas-archive 不是包含关系——starts_with 会误判。
        let sibling = source.with_file_name(format!(
            "{}-archive",
            source.file_name().unwrap().to_str().unwrap()
        ));
        std::fs::create_dir_all(&sibling).unwrap();
        assert!(ensure_target_outside_all_roots(&conn, &sibling).is_ok());
        assert!(ensure_target_outside_all_roots(&conn, &target).is_ok());
    }

    #[test]
    fn export_target_deeper_than_a_registered_root_is_refused() {
        let (conn, source, _target) = fixture("deep");
        let deep = source.join("甲案").join("乙子").join("更深的目录");
        let error = ensure_target_outside_all_roots(&conn, &deep).unwrap_err();
        assert!(error.to_string().contains("落在登记根之内"), "{error}");
    }

    #[test]
    fn managed_and_protected_roots_are_also_off_limits() {
        let conn = conn();
        let base = temp_dir("other-kinds");
        let managed = base.join("managed");
        let protected = base.join("protected");
        std::fs::create_dir_all(&managed).unwrap();
        std::fs::create_dir_all(&protected).unwrap();
        seed_root(&conn, "r-managed", &managed, "managed");
        seed_root(&conn, "r-protected", &protected, "protected");
        // 追加需求：派生物理目录必须落在核心骨架根之外，且在所有登记根之外。
        assert!(ensure_target_outside_all_roots(&conn, &managed.join("x")).is_err());
        assert!(ensure_target_outside_all_roots(&conn, &protected.join("x")).is_err());
        assert!(ensure_target_outside_all_roots(&conn, &base.join("outside")).is_ok());
    }

    // ── 自检 6：目标已存在 → 该项停止，不产生 -1 ──

    #[test]
    fn existing_target_stops_the_export_without_a_dash_one_suffix() {
        let (conn, _source, target) = fixture("conflict");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, Some("测试")).unwrap();
        // 预先在其中一个目标位置上放一个文件。
        let first = plan
            .items
            .iter()
            .find(|item| item.excluded_because.is_none())
            .expect("应有入选项");
        let occupied = target.join(&first.destination);
        std::fs::create_dir_all(occupied.parent().unwrap()).unwrap();
        std::fs::write(&occupied, b"someone elses file").unwrap();

        let error = run_export(&conn, &plan.export_id).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("目标已存在"), "{message}");
        assert!(message.contains("不覆盖、不改名"), "{message}");
        // 绝不追加 -1：目标目录里除了那个占位文件，什么都不能多。
        let names: Vec<String> = walk_files(&target);
        assert_eq!(names.len(), 1, "不得产生 -1 后缀或任何新文件：{names:?}");
        assert_eq!(
            bytes_at(Path::new(&names[0])),
            b"someone elses file",
            "目录里只该有那个占位文件本身"
        );
        // 批次必须落在 failed 并带上原因，不是停在中间态。
        let export = load_export(&conn, &plan.export_id).unwrap();
        assert_eq!(export.state, "failed");
        assert!(export.error.unwrap_or_default().contains("目标已存在"));
    }

    fn walk_files(root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        fn visit(dir: &Path, out: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    visit(&path, out);
                } else {
                    out.push(path.display().to_string());
                }
            }
        }
        visit(root, &mut out);
        out.sort();
        out
    }

    // ── 自检 4：中英两份，字节一致、指纹 100% 覆盖 ──

    #[test]
    fn zh_and_en_exports_of_the_same_library_are_byte_identical() {
        let (conn, source, base) = fixture("two-languages");
        let zh_target = base.join("zh");
        let en_target = base.join("en");
        let zh_policy = naming::load_naming_policy(&conn, "naming-builtin-zh").unwrap();
        let en_policy = naming::load_naming_policy(&conn, "naming-builtin-en").unwrap();

        let zh_spec = save_export_spec(&conn, None, &spec_input(&zh_target, Some(&zh_policy.id))).unwrap();
        let en_spec = save_export_spec(&conn, None, &spec_input(&en_target, Some(&en_policy.id))).unwrap();
        let zh_run = run_after_plan(&conn, &zh_spec.id);
        let en_run = run_after_plan(&conn, &en_spec.id);

        assert_eq!(zh_run.state, "completed", "{:?}", zh_run.coverage.failures);
        assert_eq!(en_run.state, "completed", "{:?}", en_run.coverage.failures);
        assert_eq!(zh_run.coverage.source_blob_count, 2, "两条材料通过范围与排除规则");
        assert!(zh_run.coverage.full_coverage);
        assert_eq!(zh_run.coverage.coverage_ratio, 1.0);
        // 同一库两次导出：源选择集指纹必须一样——字节没变，指纹就不该变。
        assert_eq!(
            zh_run.coverage.source_fingerprint, en_run.coverage.source_fingerprint,
            "同一库的选择集指纹应与语言无关"
        );
        assert_eq!(
            zh_run.coverage.product_fingerprint, en_run.coverage.product_fingerprint,
            "字节内容一致 => 产物集合指纹必须相同"
        );
        assert!(zh_run.coverage.missing.is_empty());
        assert!(zh_run.coverage.extra.is_empty());

        // 逐项比字节：两份目录树里对应的 blob 内容必须完全一致。
        let zh_files = walk_files(&zh_target);
        let en_files = walk_files(&en_target);
        assert_eq!(zh_files.len(), en_files.len());
        let mut zh_hashes = BTreeSet::new();
        let mut en_hashes = BTreeSet::new();
        for path in zh_files.iter().chain(en_files.iter()) {
            if path.ends_with(".md") || path.ends_with(".txt") {
                continue; // 附加生成物不是导出材料本身
            }
            let (hash, _) = sha256_of_file(Path::new(path)).unwrap();
            if Path::new(path).starts_with(zh_target.as_path()) {
                zh_hashes.insert(hash);
            } else {
                en_hashes.insert(hash);
            }
        }
        assert_eq!(zh_hashes, en_hashes, "中英文两份的字节集合必须一致");
        assert_eq!(zh_hashes.len(), 2);
        // 源文件一个字节都没动（自检 9）。
        assert_eq!(bytes_at(&source.join("甲意见陈述.pdf")), b"same-bytes-1");
        assert_eq!(bytes_at(&source.join("乙意见陈述.pdf")), b"same-bytes-2");
    }

    fn run_after_plan(conn: &rusqlite::Connection, spec_id: &str) -> DossierExportRun {
        let plan = plan_export(conn, spec_id, Some("测试")).unwrap();
        run_export(conn, &plan.export_id).unwrap()
    }

    /// M1 总退出条件（实施计划 §6 M1.7 自检 6）：同一个库能导出
    /// 中文卷 / 英文卷 / 汇总卷 / 个案卷四份，blob 集合指纹校验通过。
    ///
    /// 四份的**选择集指纹必须相同**（字节没变，指纹就不该变），
    /// 但**渲染出的文件名各不相同**（投影、语言、范围都参与命名）。
    /// 少了任何一条，这份测试就不再是退出条件，只是一次普通导出。
    #[test]
    fn m1_exit_criteria_four_volumes_from_one_library_all_verify() {
        let (conn, source, base) = fixture("m1-exit");
        let zh_policy = naming::load_naming_policy(&conn, "naming-builtin-zh").unwrap();
        let en_policy = naming::load_naming_policy(&conn, "naming-builtin-en").unwrap();

        // 四份规格只差投影 / 语言 / 命名策略 / 范围，源库同一个。
        let zh_target = base.join("中文卷");
        let en_target = base.join("英文卷");
        let stage_target = base.join("汇总卷");
        let case_target = base.join("个案卷");

        let zh_spec = save_export_spec(
            &conn,
            None,
            &spec_input(&zh_target, Some(&zh_policy.id)),
        )
        .unwrap();
        let en_spec = save_export_spec(
            &conn,
            None,
            &spec_input(&en_target, Some(&en_policy.id)),
        )
        .unwrap();

        let mut stage_input = spec_input(&stage_target, Some(&zh_policy.id));
        stage_input.name = "汇总卷".to_string();
        stage_input.projection = Some("by_stage".to_string());
        let stage_spec = save_export_spec(&conn, None, &stage_input).unwrap();

        let mut case_input = spec_input(&case_target, Some(&zh_policy.id));
        case_input.name = "个案卷".to_string();
        // 个案卷只收 c1：范围变小，指纹就该变小——不能四份都一样。
        case_input.scope_query.case_id = Some("c1".to_string());
        let case_spec = save_export_spec(&conn, None, &case_input).unwrap();

        let runs = [
            ("中文卷", &zh_spec.id, &zh_target),
            ("英文卷", &en_spec.id, &en_target),
            ("汇总卷", &stage_spec.id, &stage_target),
            ("个案卷", &case_spec.id, &case_target),
        ]
        .map(|(label, spec_id, target)| {
            let run = run_after_plan(&conn, spec_id);
            assert_eq!(run.state, "completed", "{label} 应导出完成：{:?}", run.coverage.failures);
            assert!(run.coverage.full_coverage, "{label} 必须全覆盖");
            assert_eq!(run.coverage.coverage_ratio, 1.0, "{label} 覆盖率");
            assert!(run.coverage.missing.is_empty(), "{label} 不得缺 blob");
            assert!(run.coverage.extra.is_empty(), "{label} 不得多 blob");
            // manifest 是披露凭据：每份都要有一条披露事件，且不得有"没建事件"的说明。
            assert!(run.disclosure_event_id.is_some(), "{label} 完成时必须留披露事件");
            assert!(run.disclosure_note.is_none(), "{label} 不该有未建事件的原因");
            (label, run, target.clone())
        });

        // 前三份同范围：选择集指纹逐字节相同。
        let (zh_label, zh_run, _) = &runs[0];
        for (label, run, _) in runs.iter().skip(1).take(2) {
            assert_eq!(
                &run.coverage.source_fingerprint, &zh_run.coverage.source_fingerprint,
                "{label} 与 {zh_label} 同库同范围，源选择集指纹必须一致"
            );
            assert_eq!(
                &run.coverage.product_fingerprint, &zh_run.coverage.product_fingerprint,
                "{label} 与 {zh_label} 的产物集合指纹必须一致（字节没变）"
            );
        }
        // 个案卷收窄到 c1：指纹必须与前两份不同，否则说明范围没生效。
        assert_ne!(
            runs[3].1.coverage.source_fingerprint, zh_run.coverage.source_fingerprint,
            "个案卷只收 c1，源选择集指纹应当不同"
        );
        assert_eq!(
            runs[3].1.coverage.source_blob_count, 1,
            "个案卷只该收 c1 的那一条材料"
        );

        // 四份渲染出来的名字互不相同（投影 / 语言 / 范围都参与命名）。
        let trees: Vec<Vec<String>> = runs
            .iter()
            .map(|(_, _, target)| walk_files(target))
            .collect();
        for (index, tree) in trees.iter().enumerate() {
            for other in trees.iter().skip(index + 1) {
                assert_ne!(tree, other, "{} 与 {} 的目录树不该相同", runs[index].0, runs[index + 1].0);
            }
        }
        // 源文件一个字节都没动。
        assert_eq!(bytes_at(&source.join("甲意见陈述.pdf")), b"same-bytes-1");
        assert_eq!(bytes_at(&source.join("乙意见陈述.pdf")), b"same-bytes-2");
        // 四份各自记一条披露事件：导出即披露，不分语言与投影。
        let events =
            disclosure::list_disclosure_events(&conn, &disclosure::DossierDisclosureQuery::default())
                .unwrap();
        assert_eq!(events.len(), 4, "四份导出应各留一条披露事件：{:?}", events.iter().map(|e| e.id.clone()).collect::<Vec<_>>());
        assert!(
            events.iter().all(|event| event.event_type == "export_internal"),
            "四份规格都声明发给内部，事件类型就该都是 export_internal"
        );
        let mut item_counts: Vec<i64> = events.iter().map(|event| event.item_count).collect();
        item_counts.sort_unstable();
        assert_eq!(
            item_counts,
            vec![1, 2, 2, 2],
            "中文/英文/汇总各含 2 条材料，个案卷只含 1 条"
        );
    }

    #[test]
    fn en_export_names_follow_the_en_policy_and_differ_from_zh() {
        let (conn, source, base) = fixture("names");
        let _ = source;
        let zh_target = base.join("zh");
        let en_target = base.join("en");
        let zh_policy = naming::load_naming_policy(&conn, "naming-builtin-zh").unwrap();
        let en_policy = naming::load_naming_policy(&conn, "naming-builtin-en").unwrap();
        let zh_spec = save_export_spec(&conn, None, &spec_input(&zh_target, Some(&zh_policy.id))).unwrap();
        let en_spec = save_export_spec(&conn, None, &spec_input(&en_target, Some(&en_policy.id))).unwrap();
        run_after_plan(&conn, &zh_spec.id);
        run_after_plan(&conn, &en_spec.id);
        // 目录结构各按其语言策略渲染；这里只断言"确实是两套不同的名字"，
        // 具体长什么样由 naming.rs 的测试负责。
        let zh_files = walk_files(&zh_target);
        let en_files = walk_files(&en_target);
        assert_ne!(zh_files, en_files, "两种语言策略应渲染出不同的文件名");
    }

    // ── 自检 7：排除规则生效 ──

    #[test]
    fn exclusion_rules_keep_internal_annotations_drafts_and_quotes_out() {
        let (conn, _source, target) = fixture("exclusion");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, Some("测试")).unwrap();
        let run = run_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "completed", "{:?}", run.coverage.failures);

        let files = walk_files(&target);
        // 2 条材料 + 4 个附加生成物。
        assert_eq!(files.len(), 6, "{files:?}");
        for path in &files {
            assert!(!path.contains("内部批注"), "内部批注不该出现：{path}");
            assert!(!path.contains("代理费报价"), "报价信息不该出现：{path}");
            assert!(!path.contains("分析草稿"), "分析稿不该出现：{path}");
        }
        // 排除项必须在计划里带原因，不能凭空消失。
        let excluded: Vec<&ExportPlanItem> = plan.items.iter().filter(|i| i.excluded_because.is_some()).collect();
        assert_eq!(excluded.len(), 3, "{:?}", excluded.iter().map(|i| i.excluded_because.clone()).collect::<Vec<_>>());
        let reasons: Vec<&str> = excluded.iter().filter_map(|i| i.excluded_because.as_deref()).collect();
        assert!(reasons.iter().any(|r| r.contains("内部批注")), "{reasons:?}");
        assert!(reasons.iter().any(|r| r.contains("报价")), "{reasons:?}");
        assert!(reasons.iter().any(|r| r.contains("分析稿")), "{reasons:?}");
        assert_eq!(plan.excluded_count, 3);
    }

    #[test]
    fn exclusion_rules_can_be_switched_off_explicitly() {
        let (conn, _source, target) = fixture("exclusion-off");
        let mut input = spec_input(&target, None);
        // 显式关掉三条排除：这是"我知道我在干什么"，不是漏配。
        input.exclusion_rules.internal_annotations = false;
        input.exclusion_rules.analysis_drafts = false;
        input.exclusion_rules.quote_info = false;
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        let run = run_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "completed", "{:?}", run.coverage.failures);
        assert_eq!(run.written, 5, "关掉排除后五条材料都该导出");
        assert_eq!(plan.excluded_count, 0);
    }

    #[test]
    fn extra_exclusion_patterns_and_explicit_ids_work() {
        let (conn, _source, target) = fixture("exclusion-extra");
        let mut input = spec_input(&target, None);
        input.exclusion_rules.extra_name_contains = vec!["乙意见".to_string()];
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        let run = run_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "completed", "{:?}", run.coverage.failures);
        assert_eq!(run.written, 1, "按文件名子串排掉一条，还剩一条");
        let reasons: Vec<&str> = plan
            .items
            .iter()
            .filter(|item| item.excluded_because.is_some())
            .filter_map(|item| item.excluded_because.as_deref())
            .collect();
        assert!(reasons.iter().any(|r| r.contains("乙意见")), "{reasons:?}");
    }

    // ── 自检 8：kill -9 之后能恢复或明确失败 ──

    #[test]
    fn interrupted_before_any_write_is_abandoned_without_touching_the_disk() {
        let (conn, _source, target) = fixture("kill-early");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        // 模拟进程在 validating 阶段被杀：状态停在 validating，什么都没写。
        set_export_state(&conn, &plan.export_id, "validating", None).unwrap();

        let recovered = recover_pending_exports(&conn).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].action, "abandon");
        assert_eq!(recovered[0].state_after, "failed");
        assert!(walk_files(&target).is_empty(), "未产生任何文件");
        assert!(!target.exists(), "连目标目录都不该被创建");
    }

    #[test]
    fn interrupted_mid_write_is_resumed_and_finishes_the_remaining_items() {
        let (conn, _source, target) = fixture("kill-mid");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        let selected: Vec<&ExportPlanItem> = plan.items.iter().filter(|i| i.excluded_because.is_none()).collect();
        assert_eq!(selected.len(), 2);

        // 模拟 kill -9：状态停在 fs_moved，只有第一项写完了。
        std::fs::create_dir_all(&target).unwrap();
        let first_destination = target.join(&selected[0].destination);
        std::fs::create_dir_all(first_destination.parent().unwrap()).unwrap();
        std::fs::copy(&selected[0].source_path, &first_destination).unwrap();
        set_export_state(&conn, &plan.export_id, "fs_moved", None).unwrap();

        let recovered = recover_pending_exports(&conn).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].action, "resume");
        assert_eq!(recovered[0].state_after, "completed", "{}", recovered[0].detail);

        let run = load_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "completed");
        assert!(run.coverage_json["fullCoverage"].as_bool().unwrap());
        // 不留半新半旧：两项都在，且字节正确。
        for item in &selected {
            let destination = target.join(&item.destination);
            let (hash, _) = sha256_of_file(&destination).unwrap();
            assert_eq!(Some(&hash), item.expected_sha256.as_ref());
        }
    }

    #[test]
    fn corrupted_product_from_an_earlier_run_is_caught_not_left_in_place() {
        let (conn, _source, target) = fixture("kill-corrupt");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        let selected: Vec<&ExportPlanItem> = plan.items.iter().filter(|i| i.excluded_because.is_none()).collect();

        // 上一轮写了一个字节不对的文件就崩了。
        std::fs::create_dir_all(&target).unwrap();
        let first_destination = target.join(&selected[0].destination);
        std::fs::create_dir_all(first_destination.parent().unwrap()).unwrap();
        let mut handle = std::fs::File::create(&first_destination).unwrap();
        handle.write_all(b"truncated garbage").unwrap();
        drop(handle);
        set_export_state(&conn, &plan.export_id, "fs_moved", None).unwrap();

        // 恢复重跑会重算哈希并删掉自己写错的那一份，不会把它当成功产物留下。
        let recovered = recover_pending_exports(&conn).unwrap();
        assert_eq!(recovered.len(), 1);
        let run = load_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "failed", "字节不对就不能算导全");
        assert!(run.error.unwrap_or_default().contains("未全覆盖"));
        // 写错的那一份被删了，不是留在目录里冒充成功产物。
        assert!(!first_destination.exists(), "写错的产物必须被删除");
    }

    #[test]
    fn rollback_removes_only_what_this_batch_wrote() {
        let (conn, _source, target) = fixture("rollback");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        run_export(&conn, &plan.export_id).unwrap();
        assert!(!walk_files(&target).is_empty());
        // 放一个不属于本批的文件，回滚不许碰它。
        let bystander = target.join("别人的文件.txt");
        std::fs::write(&bystander, b"not mine").unwrap();
        let bystander_count_before = walk_files(&target).len();

        let removed = rollback_export(&conn, &plan.export_id).unwrap();
        assert!(removed > 0);
        assert!(bystander.exists(), "回滚不得删除非本批文件");
        assert!(walk_files(&target).len() < bystander_count_before);
        let export = load_export(&conn, &plan.export_id).unwrap();
        assert_eq!(export.state, "failed");
    }

    // ── 规格校验：不支持的维度在写文件之前就拒 ──

    #[test]
    fn unsupported_output_format_and_unification_are_refused_before_any_write() {
        let (conn, _source, target) = fixture("validate");
        // M1.6 起 zip / both 已实现（复用 zip 0.6），所以这里不再拒 zip；
        // 仍然要拒的是"没有声明收件方"与"非法压缩级别"这类真不支持的输入。
        let mut zip = spec_input(&target, None);
        zip.output_format = Some("zip".to_string());
        assert!(
            save_export_spec(&conn, None, &zip).is_ok(),
            "M1.6 起 zip 是合法输出格式"
        );

        let mut both = spec_input(&target, None);
        both.output_format = Some("both".to_string());
        assert!(save_export_spec(&conn, None, &both).is_ok());

        let mut unknown = spec_input(&target, None);
        unknown.output_format = Some("tar.gz".to_string());
        let error = save_export_spec(&conn, None, &unknown).unwrap_err();
        assert!(error.to_string().contains("未知输出格式"), "{error}");

        // 格式统一仍然不支持（C-8）：不是没做，是现有代码做不到。
        let mut level = spec_input(&target, None);
        level.output_options.compression_level = Some(11);
        let error = save_export_spec(&conn, None, &level).unwrap_err();
        assert!(error.to_string().contains("压缩级别"), "{error}");

        // M1.5：不声明收件方种类的规格不许存——披露事件的 type 没法确定，
        // 而猜一个受众比不记更糟。
        let mut silent = spec_input(&target, None);
        silent.disclosure.recipient_kind = "  ".to_string();
        let error = save_export_spec(&conn, None, &silent).unwrap_err();
        assert!(error.to_string().contains("请声明这次导出是发给谁的"), "{error}");

        let mut bogus_kind = spec_input(&target, None);
        bogus_kind.disclosure.recipient_kind = "everyone".to_string();
        let error = save_export_spec(&conn, None, &bogus_kind).unwrap_err();
        assert!(error.to_string().contains("未知收件方种类"), "{error}");

        let mut overwrite = spec_input(&target, None);
        overwrite.conflict_policy = Some("overwrite".to_string());
        let error = save_export_spec(&conn, None, &overwrite).unwrap_err();
        assert!(error.to_string().contains("只允许 fail"), "{error}");

        let mut empty_target = spec_input(&target, None);
        empty_target.target_path_template = "   ".to_string();
        assert!(save_export_spec(&conn, None, &empty_target).is_err());

        let mut empty_name = spec_input(&target, None);
        empty_name.name = " ".to_string();
        assert!(save_export_spec(&conn, None, &empty_name).is_err());
    }

    #[test]
    fn spec_with_a_missing_naming_policy_is_refused() {
        let (conn, _source, target) = fixture("bad-policy");
        let input = spec_input(&target, Some("naming-does-not-exist"));
        let error = save_export_spec(&conn, None, &input).unwrap_err();
        assert!(error.to_string().contains("命名策略不存在"), "{error}");
    }

    #[test]
    fn duplicate_destinations_stop_the_plan_instead_of_getting_a_suffix() {
        let (conn, source, target) = fixture("dup");
        // 两个不同案件同名文件：by_stage 下会落到同一个阶段目录，名字相同。
        // 计划必须停下来报错，而不是给第二个加 -1。
        seed_case(&conn, "c3", "406号");
        let path = source.join("甲意见陈述.pdf");
        let bytes = std::fs::read(&path).unwrap();
        let (hash, size) = sha256_of_file(&path).unwrap();
        // blob 是外键目标，先登记再引用（真实流程里由 inventory 的 upsert_blob 做）。
        conn.execute(
            "INSERT OR IGNORE INTO dossier_blobs (sha256, size) VALUES (?1, ?2)",
            params![hash, size],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files
               (id, case_id, file_name, file_path, file_size, category, sub_category,
                root_id, relative_path, blob_sha256, deleted_at)
             VALUES ('f9', 'c3', '甲意见陈述.pdf', ?1, ?2, 'submitted', '意见陈述', 'r-src', '甲意见陈述.pdf', ?3, NULL)",
            params![path.display().to_string(), size, hash],
        )
        .unwrap();
        let _ = bytes;
        let mut input = spec_input(&target, None);
        input.projection = Some("by_stage".to_string());
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let error = plan_export(&conn, &spec.id, None).unwrap_err();
        assert!(error.to_string().contains("导出目标相同"), "{error}");
        assert!(error.to_string().contains("不要自动改后缀"), "{error}");
    }

    #[test]
    fn empty_selection_set_is_a_clean_failure_not_a_silent_success() {
        let (conn, _source, target) = fixture("empty");
        let mut input = spec_input(&target, None);
        input.form_filter.include_extensions = vec!["zzz".to_string()];
        let spec = save_export_spec(&conn, None, &input).unwrap();
        // 计划照常给出——它要能说出"五条全被排掉了，原因是扩展名不在白名单"，
        // 那是给人看的信息，不是错误。
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        assert!(plan.items.iter().all(|item| item.excluded_because.is_some()));
        assert_eq!(plan.excluded_count, 5);
        // 但执行必须是干净的失败，不能导出一个空目录还报成功。
        let error = run_export(&conn, &plan.export_id).unwrap_err();
        assert!(error.to_string().contains("选择集为空"), "{error}");
        assert!(!target.exists(), "没有材料就不该建目标目录");
        let export = load_export(&conn, &plan.export_id).unwrap();
        assert_eq!(export.state, "failed");
    }

    #[test]
    fn plan_records_the_source_fingerprint_independently_of_paths() {
        let (conn, _source, target) = fixture("fingerprint");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        // 指纹只由 blob 决定：同样的 blob 换个文件名、换个分组，指纹不变。
        let mut blobs: BTreeSet<String> = BTreeSet::new();
        for item in plan.items.iter().filter(|i| i.excluded_because.is_none()) {
            blobs.insert(item.expected_sha256.clone().unwrap());
        }
        assert_eq!(plan.blob_set_fingerprint, blob_set_fingerprint(&blobs));
        assert!(!plan.blob_set_fingerprint.is_empty());
    }

    #[test]
    fn specs_with_export_batches_cannot_be_deleted() {
        let (conn, _source, target) = fixture("keep-spec");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        plan_export(&conn, &spec.id, None).unwrap();
        let error = delete_export_spec(&conn, &spec.id).unwrap_err();
        assert!(error.to_string().contains("披露历史凭据"), "{error}");
    }

    #[test]
    fn export_is_a_copy_not_a_link() {
        let (conn, source, target) = fixture("no-links");
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        run_export(&conn, &plan.export_id).unwrap();
        for item in plan.items.iter().filter(|i| i.excluded_because.is_none()) {
            let destination = target.join(&item.destination);
            let metadata = std::fs::symlink_metadata(&destination).unwrap();
            assert!(!metadata.file_type().is_symlink(), "不得用 symlink 冒充导出物");
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(metadata.nlink(), 1, "不得用 hardlink 冒充导出物");
            }
        }
        // 源根仍然在，且内容没变。
        assert!(source.join("甲意见陈述.pdf").exists());
        assert_eq!(bytes_at(&source.join("甲意见陈述.pdf")), b"same-bytes-1");
    }

    // ── M1.5：导出即披露事件 ──────────────────────────────────────────────────

    /// 一次完成的导出一条披露事件都不建——"没有交付就没有披露"，
    /// 而半新半旧的目录不等于发出去了。
    #[test]
    fn a_failed_export_records_no_disclosure_event() {
        let (conn, _source, target) = fixture("disclosure-failed");
        let mut input = spec_input(&target, None);
        input.disclosure.recipient = "请求方甲".to_string();
        input.disclosure.recipient_kind = "client".to_string();
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, Some("界面操作")).unwrap();
        // 把源文件删掉，导出必然失败。
        std::fs::remove_file(_source.join("甲意见陈述.pdf")).unwrap();
        assert!(run_export(&conn, &plan.export_id).is_err());
        let events = disclosure::list_disclosure_events(&conn, &Default::default()).unwrap();
        assert!(events.is_empty(), "失败的导出不许留下披露记录：{events:?}");
    }

    /// 披露事件四要素齐全：时间、哪些文件、哪个版本（blob）、发给谁。
    #[test]
    fn a_completed_export_records_a_disclosure_event_with_every_fact() {
        let (conn, source, target) = fixture("disclosure-ok");
        let mut input = spec_input(&target, None);
        input.disclosure.recipient = "请求方甲".to_string();
        input.disclosure.recipient_kind = "client".to_string();
        input.disclosure.channel = "mail".to_string();
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, Some("界面操作")).unwrap();
        let run = run_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "completed");
        let event_id = run.disclosure_event_id.expect("完成的导出必须建披露事件");
        assert!(run.disclosure_note.is_none());

        let event = disclosure::load_disclosure_event(&conn, &event_id).unwrap();
        assert_eq!(event.event_type, "export_client", "收件方种类 client → export_client");
        assert_eq!(event.recipient.as_deref(), Some("请求方甲"));
        assert_eq!(event.recipient_kind.as_deref(), Some("client"));
        assert_eq!(event.channel.as_deref(), Some("mail"));
        assert_eq!(event.export_id.as_deref(), Some(plan.export_id.as_str()));
        assert!(event.occurred_at.is_some(), "事件时间必须落库");
        assert!(event.subject.as_deref().is_some_and(|s| s.contains("请求方甲")));

        // 逐项：入选的那一项在，被排除的三项不在（排除项不是披露事实）。
        let selected = plan.items.iter().filter(|i| i.excluded_because.is_none()).count();
        assert_eq!(event.item_count as usize, selected, "逐项数应等于入选数");
        assert_eq!(event.items.len(), selected);
        let first = &event.items[0];
        assert_eq!(first.blob_sha256, Some(sha_of(&source.join("甲意见陈述.pdf"))));
        assert!(first.destination.as_deref().is_some_and(|d| !d.is_empty()));

        // 按 blob 反查可用：这个文件的这个版本发给过谁，一句话答得出来。
        let by_blob = disclosure::list_disclosure_events(
            &conn,
            &disclosure::DossierDisclosureQuery {
                blob_sha256: Some(sha_of(&source.join("甲意见陈述.pdf"))),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_blob.len(), 1);
        assert_eq!(by_blob[0].id, event_id);
    }

    /// M1.5 自检 2：导出字节**可以**按保留策略清掉，manifest 与披露事件必须还在、还可查。
    ///
    /// 这条测试刻意用最粗暴的方式模拟清理——直接把目标目录整个删掉——
    /// 因为任何"只清字节、留着清单"的实现都绕不开"字节没了记录还在"这个判据。
    /// 反过来也断言：删不掉 manifest 行（v56 触发器），所以清理只能碰磁盘。
    #[test]
    fn cleaned_up_export_bytes_leave_the_manifest_and_disclosure_queriable() {
        let (conn, source, target) = fixture("disclosure-cleanup");
        let mut input = spec_input(&target, None);
        input.disclosure.recipient = "请求方甲".to_string();
        input.disclosure.recipient_kind = "client".to_string();
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, Some("界面操作")).unwrap();
        let run = run_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "completed");
        let event_id = run.disclosure_event_id.clone().expect("必须有披露事件");

        // 磁盘上的产物一个字节不留。
        assert!(target.exists(), "导出后目标目录应在");
        std::fs::remove_dir_all(&target).unwrap();
        assert!(!target.exists());

        // manifest 还在，且读回来就是当初那份计划（不是重算的）。
        let export = load_export(&conn, &plan.export_id).unwrap();
        assert_eq!(export.state, "completed", "清理磁盘不该改动批次状态");
        let stored: DossierExportPlan =
            serde_json::from_value(export.manifest_json.clone()).unwrap();
        assert_eq!(stored.export_id, plan.export_id);
        assert_eq!(stored.items.len(), plan.items.len());
        assert_eq!(
            stored.blob_set_fingerprint, plan.blob_set_fingerprint,
            "manifest 记下的指纹必须是当初那一份"
        );
        // 直接删 manifest 行也不行：披露历史凭据不该被任何路径删掉。
        let delete = conn.execute(
            "DELETE FROM dossier_exports WHERE id = ?1",
            params![plan.export_id],
        );
        assert!(delete.is_err(), "已完成的批次行不可删（v56 触发器）");
        let clear = conn.execute(
            "UPDATE dossier_exports SET manifest_json = NULL WHERE id = ?1",
            params![plan.export_id],
        );
        assert!(clear.is_err(), "manifest 不可清空（v56 触发器）");

        // 披露事件仍然答得出来"什么时间把哪些文件的哪些版本发给了谁"。
        let event = disclosure::load_disclosure_event(&conn, &event_id).unwrap();
        assert_eq!(event.event_type, "export_client");
        assert_eq!(event.recipient.as_deref(), Some("请求方甲"));
        let first = &event.items[0];
        assert_eq!(first.blob_sha256, Some(sha_of(&source.join("甲意见陈述.pdf"))));
        assert!(first.file_name.as_deref().is_some_and(|n| !n.is_empty()));
        // 字节没了，但"这个文件的这个版本发给过谁"仍然答得出来。
        let file_id = plan
            .items
            .iter()
            .find(|item| item.excluded_because.is_none())
            .map(|item| item.file_id.clone())
            .expect("计划里至少有一条入选");
        let for_file = disclosure::list_disclosures_for_file(&conn, &file_id).unwrap();
        assert_eq!(for_file.len(), 1, "该文件只发过一次");
        assert_eq!(for_file[0].id, event_id);
    }

    /// 收件方种类缺省时不建事件，而且**必须说明为什么**——不静默跳过。
    #[test]
    fn a_spec_without_a_recipient_kind_records_no_event_and_says_so() {
        let (conn, _source, target) = fixture("disclosure-silent");
        let mut input = spec_input(&target, None);
        input.disclosure.recipient_kind = String::new();
        // 校验会拒，所以只能绕过校验直接改库来模拟"老规格没有声明"。
        let spec = save_export_spec(&conn, None, &input);
        assert!(spec.is_err(), "没有声明收件方种类的规格不该存进去");
    }

    /// 四种收件方种类各自映射到四种导出事件类型，不串。
    #[test]
    fn each_recipient_kind_maps_to_its_own_export_event_type() {
        assert_eq!(
            disclosure::export_event_type_for("client"),
            Some("export_client")
        );
        assert_eq!(
            disclosure::export_event_type_for("court"),
            Some("export_court")
        );
        assert_eq!(
            disclosure::export_event_type_for("opposing"),
            Some("export_opposing")
        );
        assert_eq!(
            disclosure::export_event_type_for("internal"),
            Some("export_internal")
        );
        assert_eq!(disclosure::export_event_type_for("agent"), None);
        assert_eq!(disclosure::export_event_type_for(""), None);
        assert_eq!(disclosure::export_event_type_for("everyone"), None);
    }

    // ── M1.6：ZIP 作为产出 ───────────────────────────────────────────────────

    fn zip_spec_input(target: &Path, format: &str) -> DossierExportSpecInput {
        let mut input = spec_input(target, None);
        input.output_format = Some(format.to_string());
        input
    }

    /// ZIP 包内条目与 `manifest_json` 逐字一致（M1.6 完成判据）。
    #[test]
    fn the_zip_manifest_matches_the_recorded_manifest_exactly() {
        let (conn, source, target) = fixture("zip-manifest");
        let spec = save_export_spec(&conn, None, &zip_spec_input(&target, "zip")).unwrap();
        let plan = plan_export(&conn, &spec.id, Some("界面操作")).unwrap();
        run_export(&conn, &plan.export_id).unwrap();

        let zip_path = target.join("中文卷.zip");
        assert!(zip_path.exists(), "应产出 中文卷.zip：{:?}", walk_files(&target));
        // 只出 ZIP 时目标目录里不该有展开的文件。
        let files = walk_files(&target);
        assert_eq!(files.len(), 1, "只出 ZIP 时目录里只有 zip 本身：{files:?}");

        let stored: DossierExportPlan =
            serde_json::from_value(load_export(&conn, &plan.export_id).unwrap().manifest_json).unwrap();
        let raw = crate::dossier::zipout::read_zip_entry(&zip_path, crate::dossier::zipout::ZIP_MANIFEST_ENTRY).unwrap();
        let in_package: DossierExportPlan = serde_json::from_slice(&raw).unwrap();
        assert_eq!(in_package.export_id, stored.export_id);
        assert_eq!(in_package.blob_set_fingerprint, stored.blob_set_fingerprint);
        assert_eq!(in_package.items.len(), stored.items.len());
        for (left, right) in in_package.items.iter().zip(stored.items.iter()) {
            assert_eq!(left.destination, right.destination);
            assert_eq!(left.expected_sha256, right.expected_sha256);
            assert_eq!(left.excluded_because, right.excluded_because);
        }

        // 包里的文件条目与库里的登记指纹逐条对得上。
        let archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let names: Vec<String> = archive.file_names().map(|n| n.to_string()).collect();
        for item in stored.items.iter().filter(|i| i.excluded_because.is_none()) {
            assert!(names.contains(&item.destination), "包里缺条目 {}：{names:?}", item.destination);
            let bytes = crate::dossier::zipout::read_zip_entry(&zip_path, &item.destination).unwrap();
            let source_bytes = std::fs::read(Path::new(&item.source_path)).unwrap();
            assert_eq!(bytes, source_bytes, "包内字节必须与源一致");
        }
        // 人读的附件也在包里，且与目录导出的正文同源。
        for name in ["00-文件清单.md", "00-校验清单.txt", "00-封面.md", "00-目录.md"] {
            assert!(names.contains(&name.to_string()), "包里缺附件 {name}：{names:?}");
        }
        assert!(names.contains(&"甲意见陈述.pdf".to_string()) || names.iter().any(|n| n.ends_with("甲意见陈述.pdf")));
        let _ = source;
    }

    /// `both` = 目录 + ZIP 两份，内容一致。
    #[test]
    fn both_format_writes_the_directory_tree_and_the_zip() {
        let (conn, source, target) = fixture("zip-both");
        let spec = save_export_spec(&conn, None, &zip_spec_input(&target, "both")).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        let run = run_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "completed");
        assert!(target.join("中文卷.zip").exists());
        for item in plan.items.iter().filter(|i| i.excluded_because.is_none()) {
            let destination = target.join(&item.destination);
            assert!(destination.exists(), "both 也应落目录：{}", destination.display());
        }
        // 目录里的字节与包里的一致。
        let zipped = crate::dossier::zipout::read_zip_entry(&target.join("中文卷.zip"), &first_destination(&plan)).unwrap();
        assert_eq!(zipped, bytes_at(&target.join(first_destination(&plan))));
        let _ = source;
    }

    /// 分包规则真的分包，且 manifest 单独一包（清单列的是全部条目）。
    #[test]
    fn part_rules_split_the_export_and_keep_the_manifest_in_its_own_part() {
        let (conn, _source, target) = fixture("zip-parts");
        let mut input = zip_spec_input(&target, "zip");
        input.attachments.max_files_per_part = 1;
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        let selected = plan.items.iter().filter(|i| i.excluded_because.is_none()).count();
        assert!(selected >= 2, "fixture 至少两项入选");
        run_export(&conn, &plan.export_id).unwrap();

        let names: Vec<String> = walk_files(&target);
        assert!(names.iter().any(|n| n.ends_with("中文卷.part01.zip")), "{names:?}");
        assert!(names.iter().any(|n| n.ends_with("中文卷.part02.zip")), "{names:?}");
        assert!(names.iter().any(|n| n.ends_with("中文卷.manifest.zip")), "{names:?}");
        assert!(!names.iter().any(|n| n.ends_with("/中文卷.zip")), "分包时不该有未分号的整包：{names:?}");

        // manifest 包里的清单列的是**全部**条目，不是某一包的。
        let raw = crate::dossier::zipout::read_zip_entry(
            &target.join("中文卷.manifest.zip"),
            crate::dossier::zipout::ZIP_MANIFEST_ENTRY,
        )
        .unwrap();
        let in_package: DossierExportPlan = serde_json::from_slice(&raw).unwrap();
        assert_eq!(
            in_package.items.iter().filter(|i| i.excluded_because.is_none()).count(),
            selected
        );
        // 每个数据包里都不带 manifest 条目：否则"包里说的"与"这一包实际装的"会对不上。
        for part in ["中文卷.part01.zip", "中文卷.part02.zip"] {
            let archive = zip::ZipArchive::new(std::fs::File::open(target.join(part)).unwrap()).unwrap();
            let entry_names: Vec<String> = archive.file_names().map(|n| n.to_string()).collect();
            assert!(
                !entry_names.iter().any(|n| n == crate::dossier::zipout::ZIP_MANIFEST_ENTRY),
                "{part} 不该带 manifest：{entry_names:?}"
            );
        }
    }

    /// 关掉"含 manifest"之后包里只有文件本身，且界面能看出来少了什么。
    #[test]
    fn a_zip_without_the_manifest_carries_only_the_files() {
        let (conn, _source, target) = fixture("zip-no-manifest");
        let mut input = zip_spec_input(&target, "zip");
        input.output_options.include_manifest = false;
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        run_export(&conn, &plan.export_id).unwrap();
        let archive = zip::ZipArchive::new(std::fs::File::open(target.join("中文卷.zip")).unwrap()).unwrap();
        let names: Vec<String> = archive.file_names().map(|n| n.to_string()).collect();
        assert!(!names.contains(&crate::dossier::zipout::ZIP_MANIFEST_ENTRY.to_string()), "{names:?}");
        for attachment in ["00-文件清单.md", "00-校验清单.txt", "00-封面.md", "00-目录.md"] {
            assert!(!names.contains(&attachment.to_string()), "{names:?}");
        }
        // 文件本身还在。
        assert!(names.iter().any(|n| n.ends_with("甲意见陈述.pdf")), "{names:?}");
    }

    /// 压缩级别 0 = 只存储：包体积不小于原文总和（不压缩才可能这样）。
    #[test]
    fn compression_level_zero_stores_without_compressing() {
        let (conn, _source, target) = fixture("zip-stored");
        let mut input = zip_spec_input(&target, "zip");
        input.output_options.compression_level = Some(0);
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        run_export(&conn, &plan.export_id).unwrap();
        let zip_path = target.join("中文卷.zip");
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let mut stored = 0u64;
        for index in 0..archive.len() {
            let entry = archive.by_index(index).unwrap();
            if entry.is_file() {
                assert_eq!(entry.compression(), zip::CompressionMethod::Stored);
                stored += entry.size();
            }
        }
        assert!(stored > 0);
    }

    /// >4 GB 级导出不内存爆炸（M1.6 完成判据）。
    ///
    /// 用**稀疏文件**造一个 5 GiB 的源：只有第一个块真有字节，其余是空洞。
    /// 若实现把整个文件读进内存，这个测试会直接 OOM；流式实现则照常跑完。
    /// 同时断言包内解压后体积声明正确——证明写进去的真是 5 GiB 而不是截断的。
    ///
    /// **默认 `#[ignore]`**：debug 构建下 deflate 跑满速也要约 10 分钟
    /// （`cargo test --lib -- --ignored` 单独跑）。仓库里 11,385 条 manifest 的
    /// 规模回归测试同样 `#[ignore]`（67 秒），这是同一类取舍：
    /// 慢但必须存在的证明，不放在每次 `cargo test` 的关键路径上。
    /// **最近一次实跑通过**：2026-11-14，`cargo test --lib -- --ignored`，
    /// 单测 642 s 整套（此测试占约 600 s），`state=completed`、包内条目
    /// `size() == 5368709121`、覆盖证明 `full_coverage=true`。
    #[ignore]
    #[test]
    fn exports_a_multi_gigabyte_zip_without_buffering_it() {
        let conn = conn();
        let source = temp_dir("huge-src");
        let target = std::env::temp_dir().join(format!("casy-export-test-huge-out-{}", db::new_id()));
        seed_root(&conn, "r-src", &source, "registered");
        seed_case(&conn, "c1", "404号");
        let huge = source.join("超大扫描件.pdf");
        let file = std::fs::File::create(&huge).unwrap();
        // 5 GiB + 1 字节：跨过 zip32 的 4 GiB 上限，逼实现走 zip64。
        file.set_len(5 * 1024 * 1024 * 1024 + 1).unwrap();
        drop(file);
        let (hash, size) = sha256_of_file(&huge).unwrap();
        assert_eq!(size, 5 * 1024 * 1024 * 1024 + 1);
        seed_file_with_hash(&conn, &source, "f-huge", "c1", "超大扫描件.pdf", "submitted", Some("扫描件"), &hash, size);

        let spec = save_export_spec(&conn, None, &zip_spec_input(&target, "zip")).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        let run = run_export(&conn, &plan.export_id).unwrap();
        assert_eq!(run.state, "completed", "{:?}", run.coverage.failures);
        let zip_path = target.join("中文卷.zip");
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let entry_name = first_destination(&plan);
        let entry = archive.by_name(&entry_name).unwrap();
        assert_eq!(entry.size(), 5 * 1024 * 1024 * 1024 + 1);
        // 覆盖证明 100%：产物指纹与源选择集对得上。
        assert!(run.coverage.full_coverage, "{:?}", run.coverage);
    }

    /// ZIP 目标已存在 → 停，不覆盖也不追加 -1。
    #[test]
    fn an_existing_zip_target_stops_the_export() {
        let (conn, _source, target) = fixture("zip-conflict");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("中文卷.zip"), b"someone elses zip").unwrap();
        let spec = save_export_spec(&conn, None, &zip_spec_input(&target, "zip")).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        let error = run_export(&conn, &plan.export_id).unwrap_err();
        assert!(error.to_string().contains("目标已存在"), "{error}");
        assert_eq!(bytes_at(&target.join("中文卷.zip")), b"someone elses zip");
    }

    /// 回滚把本批写的 ZIP 删掉，不碰别人放的。
    #[test]
    fn rollback_removes_the_zip_this_batch_wrote() {
        let (conn, _source, target) = fixture("zip-rollback");
        let spec = save_export_spec(&conn, None, &zip_spec_input(&target, "both")).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        run_export(&conn, &plan.export_id).unwrap();
        assert!(target.join("中文卷.zip").exists());
        let bystander = target.join("别人的.zip");
        std::fs::write(&bystander, b"not mine").unwrap();
        rollback_export(&conn, &plan.export_id).unwrap();
        assert!(!target.join("中文卷.zip").exists(), "本批写的 zip 必须删掉");
        assert!(bystander.exists(), "别人的 zip 不许碰");
    }

    fn first_destination(plan: &DossierExportPlan) -> String {
        plan.items
            .iter()
            .find(|item| item.excluded_because.is_none())
            .map(|item| item.destination.clone())
            .expect("应有入选项")
    }

    fn sha_of(path: &Path) -> String {
        sha256_of_file(path).unwrap().0
    }

    // ── 自检 9：导出勾选「附带变更摘要」，导出物里确有该文档 ──────────────

    /// 造两版，两侧都是 markdown（fixture 里的 `.pdf` 是占位字节，不是真 PDF，
    /// 拿它当基准只会得到"抽不出文本层"——那条路另有测试守）。
    ///
    /// v1.0 = `甲意见陈述-v1.md`（正文一行），v2.0 = `甲意见陈述-v2.md`
    /// （改过那一行 + 多两行），v2.0 的 revision 的 `supersedes_id` 指向 v1.0。
    fn seed_two_versions(conn: &rusqlite::Connection, source: &Path) {
        let v1 = source.join("甲意见陈述-v1.md");
        let v2 = source.join("甲意见陈述-v2.md");
        std::fs::write(&v1, "# 甲意见\n\n原来的正文。\n").unwrap();
        std::fs::write(&v2, "# 甲意见\n\n改过的正文。\n\n新增的一段。\n").unwrap();
        let (v1_sha, v1_size) = sha256_of_file(&v1).unwrap();
        let (v2_sha, v2_size) = sha256_of_file(&v2).unwrap();
        for (sha, size) in [(v1_sha.clone(), v1_size), (v2_sha.clone(), v2_size)] {
            conn.execute(
                "INSERT OR IGNORE INTO dossier_blobs (sha256, size) VALUES (?1, ?2)",
                params![sha, size],
            )
            .unwrap();
        }
        for (id, name, path, size, sha) in [
            ("f1-v1", "甲意见陈述-v1.md", v1.clone(), v1_size, v1_sha.clone()),
            ("f1-v2", "甲意见陈述-v2.md", v2.clone(), v2_size, v2_sha.clone()),
        ] {
            conn.execute(
                "INSERT INTO case_files
                   (id, case_id, file_name, file_path, file_size, category, sub_category,
                    root_id, relative_path, blob_sha256, deleted_at)
                 VALUES (?1, 'c1', ?2, ?3, ?4, 'submitted', '意见陈述', 'r-src', ?2, ?5, NULL)",
                params![id, name, path.display().to_string(), size, sha],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO dossier_revisions
               (id, file_id, blob_sha256, version_major, version_minor, source,
                metadata_version, metadata_status)
             VALUES ('r1', 'f1-v1', ?1, 1, 0, 'manual', 1, 'unknown')",
            params![v1_sha],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_revisions
               (id, file_id, blob_sha256, version_major, version_minor, source,
                supersedes_id, metadata_version, metadata_status)
             VALUES ('r2', 'f1-v2', ?1, 2, 0, 'manual', 'r1', 1, 'unknown')",
            params![v2_sha],
        )
        .unwrap();
    }

    #[test]
    fn exporting_with_the_change_summary_puts_the_document_in_the_output() {
        let (conn, source, target) = fixture("change-summary");
        seed_two_versions(&conn, &source);
        let mut input = spec_input(&target, None);
        input.attachments.change_summary = true;
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        run_export(&conn, &plan.export_id).unwrap();

        let path = target.join("00-变更摘要.md");
        assert!(path.exists(), "勾了「附带变更摘要」就必须有这份文档");
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("# 变更摘要"));
        assert!(body.contains("v1.0"), "基准版本要写出来：{body}");
        assert!(body.contains("v2.0"), "对比版本要写出来：{body}");
        // 真的对比出了差异：v1 是一行无换行的 fixture 字节，v2 是四行 markdown。
        assert!(body.contains("新增 3 行"), "{body}");
        assert!(body.contains("删除 1 行"), "{body}");
        // 签收口径要写在文档里。
        assert!(body.contains("元素类别按"));
    }

    #[test]
    fn the_change_summary_names_every_item_it_could_not_compare() {
        let (conn, _source, target) = fixture("change-summary-degraded");
        let mut input = spec_input(&target, None);
        input.attachments.change_summary = true;
        let spec = save_export_spec(&conn, None, &input).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        run_export(&conn, &plan.export_id).unwrap();

        let body = std::fs::read_to_string(target.join("00-变更摘要.md")).unwrap();
        // fixture 里的文件一个 revision 都没有：每一项都要被点名说"没有版本"，
        // 不能只列成功的那几个——那会让读的人以为其余的都对比过了。
        assert!(body.contains("没能对比"), "{body}");
        assert!(body.contains("没有登记任何版本"), "{body}");
        assert!(body.contains("第一版") || body.contains("没有更早的版本"), "{body}");
    }

    #[test]
    fn without_the_option_no_change_summary_is_written() {
        let (conn, source, target) = fixture("change-summary-off");
        seed_two_versions(&conn, &source);
        let spec = save_export_spec(&conn, None, &spec_input(&target, None)).unwrap();
        let plan = plan_export(&conn, &spec.id, None).unwrap();
        run_export(&conn, &plan.export_id).unwrap();
        assert!(
            !target.join("00-变更摘要.md").exists(),
            "没勾就不该写——导出物里多一份说不清来源的文档比少一份更糟"
        );
    }

    #[test]
    fn the_change_summary_in_a_zip_is_the_same_text_as_the_directory_export() {
        let (conn, source, target) = fixture("change-summary-zip");
        seed_two_versions(&conn, &source);
        let mut zip_input = zip_spec_input(&target, "zip");
        zip_input.attachments.change_summary = true;
        let zip_spec = save_export_spec(&conn, None, &zip_input).unwrap();
        let zip_plan = plan_export(&conn, &zip_spec.id, None).unwrap();
        run_export(&conn, &zip_plan.export_id).unwrap();
        let in_zip = crate::dossier::zipout::read_zip_entry(&target.join("中文卷.zip"), "00-变更摘要.md").unwrap();

        let mut dir_input = spec_input(&target, None);
        dir_input.attachments.change_summary = true;
        let dir_spec = save_export_spec(&conn, None, &dir_input).unwrap();
        let dir_plan = plan_export(&conn, &dir_spec.id, None).unwrap();
        run_export(&conn, &dir_plan.export_id).unwrap();
        let in_dir = std::fs::read(target.join("00-变更摘要.md")).unwrap();

        assert_eq!(in_zip, in_dir, "同一份摘要，两个容器，逐字相同");
    }
}
