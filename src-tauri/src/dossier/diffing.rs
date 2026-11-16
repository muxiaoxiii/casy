//! M2.6 变更摘要文档。
//!
//! 设计依据：实施计划 §7 M2.6。外部参照：FrameMaker 的双文档对比模式、
//! Word 的 legal blackline（`Review → Compare`）。
//!
//! 本模块的硬边界：
//! - **两种模式，用途不同**（FrameMaker 双文档模式）：
//!   - `composite`：新旧合并成一份，插入/删除用修订标记显示。**用来看的**——
//!     一眼看出这一段是加的还是删的；
//!   - `summary`：总体摘要 + 每类元素的变更清单。**用来签的**——它是一份
//!     能交出去说明"改了什么"的文档，不是一份让你自己逐行看的草稿。
//! - **Word 走 legal blackline 语义**：结果落在**第三个新文档**里，两个原文档
//!   一个字节都不动。任何"对比"功能如果把原文件写坏了，比没有这个功能更糟。
//! - **扫描件无文本层时必须明确降级并说明原因，不静默失败**。最坏的情况不是
//!   "对比不了"，而是把两份扫不出一行字的图片判成"完全相同"或者"全删了"——
//!   那两份结论都是假的。
//! - **抽不出文本就拒绝出摘要**，不给一份看起来正常其实是编的清单。
//! - **不加依赖**：行级 diff 自己写（去公共前后缀 + LCS 动态规划，带上限），
//!   docx 文本层用已有的 `zip` + `quick-xml` 读，PDF 用既有的抽取器。

use std::io::Read;
use std::path::{Path, PathBuf};
use rusqlite::params;
use rusqlite::OptionalExtension;

use serde::{Deserialize, Serialize};

// ── 枚举 ─────────────────────────────────────────────────────────────────────

/// 对比模式（FrameMaker 双文档模式）。
pub const DIFF_MODES: [&str; 2] = ["composite", "summary"];

/// 一段文本层是从哪种容器里抽出来的。
///
/// 这个枚举存在的唯一目的是让"降级"有地方说：同一个 `DiffResult`，
/// 扫描件来的和 docx 来的，可信度完全不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum TextSource {
    /// 纯文本 / markdown：直接读，无损。
    Plain,
    /// PDF 文本层：经既有抽取器，可能因扫描页而缺字。
    Pdf,
    /// docx：解包 `word/document.xml` 后取 `w:t`。
    Docx,
    /// 结构化文本（json / xml / csv）：按行读，语义结构另说。
    Structured,
}

impl TextSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            TextSource::Plain => "plain",
            TextSource::Pdf => "pdf",
            TextSource::Docx => "docx",
            TextSource::Structured => "structured",
        }
    }
}

/// 一侧的文本层抽取结果。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TextLayer {
    pub source: TextSource,
    /// 抽出来的正文。空字符串是合法的（空文档），但见 [`TextLayer::degradation`]。
    pub text: String,
    /// 降级原因。`Some` = 这一侧不是完整抽取，结论要打折看。
    pub degradation: Option<String>,
    /// 抽出来的行数。
    pub line_count: i64,
    /// 抽出来的字符数。
    pub char_count: i64,
}

// ── 行级 diff ────────────────────────────────────────────────────────────────

/// 一行的变更类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DiffOpKind {
    /// 两边相同。
    Equal,
    /// 只有新文档有（插入）。
    Insert,
    /// 只有旧文档有（删除）。
    Delete,
}

/// 一处行级变更。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffOp {
    pub kind: DiffOpKind,
    /// 旧文档里的行号（1 起）。插入时为 `None`。
    pub old_line: Option<i64>,
    /// 新文档里的行号（1 起）。删除时为 `None`。
    pub new_line: Option<i64>,
    pub text: String,
}

/// 一类元素的变更统计。FrameMaker 的 summary 要的是"每类元素各改了多少"，
/// 不是一堆行号——行号是给人逐行看的，类别是给签字的人看的。
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ElementClassStats {
    /// 这一类新增的行数。
    pub inserted: i64,
    /// 这一类删除的行数。
    pub deleted: i64,
}

/// 元素分类（按行的文本形状判，不解析文档结构）。
///
/// 说清楚依据：这里没有 DOCX/PDF 的结构信息，只有行的形状。
/// "标题"指以 `#` 开头或以「第 X 条/章/节」开头的行——这是一个**近似**，
/// 界面与文档里都要这么说，别让它看起来像解析过了。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementClass {
    Heading,
    ListItem,
    TableRow,
    Blank,
    Other,
}

impl ElementClass {
    pub fn as_str(&self) -> &'static str {
        match self {
            ElementClass::Heading => "标题",
            ElementClass::ListItem => "列表项",
            ElementClass::TableRow => "表格行",
            ElementClass::Blank => "空行",
            ElementClass::Other => "正文",
        }
    }

    pub fn of_line(line: &str) -> Self {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return ElementClass::Blank;
        }
        if trimmed.starts_with('#') {
            return ElementClass::Heading;
        }
        if trimmed.starts_with('|') {
            return ElementClass::TableRow;
        }
        if trimmed.starts_with('-')
            || trimmed.starts_with('*')
            || trimmed.starts_with('+')
            || trimmed.starts_with('•')
        {
            return ElementClass::ListItem;
        }
        // 「第 X 条/章/节」与「1. / 1.2. 」两种编号开头：按标题算。
        let numbered = (trimmed.starts_with("第")
            && (trimmed.contains('条') || trimmed.contains('章') || trimmed.contains('节')))
            || (trimmed.starts_with(|c: char| c.is_ascii_digit())
                && trimmed.find('.').map(|index| index <= 8).unwrap_or(false));
        if numbered {
            return ElementClass::Heading;
        }
        ElementClass::Other
    }
}

/// 一次对比的总计。
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffTotals {
    pub equal_lines: i64,
    pub inserted_lines: i64,
    pub deleted_lines: i64,
    /// 变更块数：相邻的插入/删除合成一块（Word 的"修订"计数口径）。
    pub change_blocks: i64,
}

/// 一次对比的结果。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffResult {
    pub mode: String,
    /// 旧文档（基准）。
    pub baseline_label: String,
    /// 新文档（对比对象）。
    pub target_label: String,
    pub baseline: TextLayer,
    pub target: TextLayer,
    pub ops: Vec<DiffOp>,
    pub totals: DiffTotals,
    /// 按元素类别的统计。`summary` 模式靠它出清单。
    pub by_class: std::collections::BTreeMap<String, ElementClassStats>,
    /// 降级说明。非空 = 这份结论不能当完整对比用。
    pub degradations: Vec<String>,
    /// 是否两侧都抽到了非空文本。false 时下面的 ops/totals 没有意义。
    pub comparable: bool,
    /// 对比用的算法说明。写出上限与兜底，别让人觉得行号是精确的。
    pub algorithm_note: String,
    /// 渲染好的签收文档。**与 ops/totals 同源**——同一个 `DiffResult` 里出来，
    /// 不可能出现"数据说改了 3 行、文档说改了 5 行"这种事。
    pub rendered: String,
}

/// LCS 动态规划的规模上限。超了就走"整段替换"兜底并在 `algorithm_note` 里说明——
/// 与其给一份 O(n·m) 内存爆掉的进程，不如给一份说明"这一段整体不同"的结论。
const LCS_CELL_CEILING: usize = 1_500_000;

/// 两份文本的行级对比。
///
/// 顺序：先去公共前后缀（真实文档改动绝大多数落在中段，这一步之后剩下的通常
/// 很小），再对中段做 LCS。公共前后缀不算"没变"——它们照样进 `Equal`，
/// 行号必须连续，否则 composite 渲染出来对不上原文。
pub fn diff_texts(
    mode: &str,
    baseline_label: &str,
    target_label: &str,
    baseline: TextLayer,
    target: TextLayer,
) -> DiffResult {
    if !DIFF_MODES.contains(&mode) {
        // 调用方传错模式不该静默按某一个跑：两种模式的产物用途完全不同。
        panic!("对比模式只能是 {}，当前 {mode}", DIFF_MODES.join(" / "));
    }
    let old_lines: Vec<&str> = baseline.text.lines().collect();
    let new_lines: Vec<&str> = target.text.lines().collect();

    let mut degradations = Vec::new();
    if let Some(reason) = &baseline.degradation {
        degradations.push(format!("基准文档：{reason}"));
    }
    if let Some(reason) = &target.degradation {
        degradations.push(format!("对比文档：{reason}"));
    }

    let comparable = !old_lines.is_empty() && !new_lines.is_empty();
    if !comparable {
        if old_lines.is_empty() && new_lines.is_empty() {
            degradations.push("两侧都抽不到任何一行文本，无法对比。".to_string());
        } else if old_lines.is_empty() {
            degradations.push(
                "基准文档抽不到任何一行文本。此时任何差异都是抽取失败造成的，不是文档真的变了。"
                    .to_string(),
            );
        } else {
            degradations.push(
                "对比文档抽不到任何一行文本。此时任何差异都是抽取失败造成的，不是文档真的变了。"
                    .to_string(),
            );
        }
    }

    let mut ops: Vec<DiffOp> = Vec::new();
    let mut algorithm_note = String::new();
    if comparable {
        let (middle_ops, note) = diff_middle(&old_lines, &new_lines);
        ops = middle_ops;
        algorithm_note = note;
    }

    let mut totals = DiffTotals::default();
    let mut by_class: std::collections::BTreeMap<String, ElementClassStats> =
        std::collections::BTreeMap::new();
    let mut in_change_block = false;
    for op in &ops {
        match op.kind {
            DiffOpKind::Equal => {
                totals.equal_lines += 1;
                in_change_block = false;
            }
            DiffOpKind::Insert => {
                totals.inserted_lines += 1;
                let entry = by_class
                    .entry(ElementClass::of_line(&op.text).as_str().to_string())
                    .or_default();
                entry.inserted += 1;
                if !in_change_block {
                    totals.change_blocks += 1;
                    in_change_block = true;
                }
            }
            DiffOpKind::Delete => {
                totals.deleted_lines += 1;
                let entry = by_class
                    .entry(ElementClass::of_line(&op.text).as_str().to_string())
                    .or_default();
                entry.deleted += 1;
                if !in_change_block {
                    totals.change_blocks += 1;
                    in_change_block = true;
                }
            }
        }
    }

    let result = DiffResult {
        mode: mode.to_string(),
        baseline_label: baseline_label.to_string(),
        target_label: target_label.to_string(),
        baseline,
        target,
        ops,
        totals,
        by_class,
        degradations,
        comparable,
        algorithm_note,
        rendered: String::new(),
    };
    let rendered = render(&result);
    DiffResult { rendered, ..result }
}

/// 中段对比。返回 ops 与算法说明。
fn diff_middle(old_lines: &[&str], new_lines: &[&str]) -> (Vec<DiffOp>, String) {
    // 1. 公共前缀。
    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    // 2. 公共后缀（不能与前缀重叠）。
    let mut suffix = 0usize;
    while suffix < old_lines.len() - prefix
        && suffix < new_lines.len() - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_middle = &old_lines[prefix..old_lines.len() - suffix];
    let new_middle = &new_lines[prefix..new_lines.len() - suffix];

    let mut ops: Vec<DiffOp> = Vec::new();
    for (index, line) in old_lines[..prefix].iter().enumerate() {
        ops.push(DiffOp {
            kind: DiffOpKind::Equal,
            old_line: Some(index as i64 + 1),
            new_line: Some(index as i64 + 1),
            text: (*line).to_string(),
        });
    }

    let (middle_ops, note) = diff_middle_ops(old_middle, new_middle, prefix, suffix);
    ops.extend(middle_ops);

    for (index, line) in old_lines[old_lines.len() - suffix..].iter().enumerate() {
        ops.push(DiffOp {
            kind: DiffOpKind::Equal,
            old_line: Some(old_lines.len() as i64 - suffix as i64 + index as i64 + 1),
            new_line: Some(new_lines.len() as i64 - suffix as i64 + index as i64 + 1),
            text: (*line).to_string(),
        });
    }
    (ops, note)
}

/// 中段的三种下场：无差异、LCS、整段替换兜底。
///
/// 拆出来是为了让 `diff_middle` 不用靠"先声明后赋值"来返回算法说明——
/// 那个写法读起来像在填空。
fn diff_middle_ops(
    old_middle: &[&str],
    new_middle: &[&str],
    prefix: usize,
    suffix: usize,
) -> (Vec<DiffOp>, String) {
    if old_middle.is_empty() && new_middle.is_empty() {
        return (Vec::new(), "两份文档仅前/后缀相同，中段无差异".to_string());
    }
    if old_middle.len().saturating_mul(new_middle.len().max(1)) <= LCS_CELL_CEILING {
        let ops = lcs_diff(old_middle, new_middle, prefix as i64);
        let note = format!(
            "去公共前后缀（前 {prefix} 行 / 后 {suffix} 行）后对中段 {} × {} 行做 LCS",
            old_middle.len(),
            new_middle.len()
        );
        return (ops, note);
    }
    // 兜底：整段替换，并说明这不是逐行结论。
    let mut ops = Vec::new();
    for (index, line) in old_middle.iter().enumerate() {
        ops.push(DiffOp {
            kind: DiffOpKind::Delete,
            old_line: Some(prefix as i64 + index as i64 + 1),
            new_line: None,
            text: (*line).to_string(),
        });
    }
    for (index, line) in new_middle.iter().enumerate() {
        ops.push(DiffOp {
            kind: DiffOpKind::Insert,
            old_line: None,
            new_line: Some(prefix as i64 + index as i64 + 1),
            text: (*line).to_string(),
        });
    }
    let note = format!(
        "中段 {} × {} 行超过 LCS 上限 {LCS_CELL_CEILING} 格，整段按替换处理：\
         这一段的行级对应关系不精确，只有\"这一段整体不同\"是可信的",
        old_middle.len(),
        new_middle.len()
    );
    (ops, note)
}

/// 中段的 LCS 对比。`offset` 是这一段在全文里的行偏移（行号要连续）。
fn lcs_diff(old_lines: &[&str], new_lines: &[&str], offset: i64) -> Vec<DiffOp> {
    let n = old_lines.len();
    let m = new_lines.len();
    // lengths[(i, j)] = old[..i] 与 new[..j] 的 LCS 长度。
    let width = m + 1;
    let mut lengths = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lengths[i * width + j] = if old_lines[i] == new_lines[j] {
                lengths[(i + 1) * width + j + 1] + 1
            } else {
                lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
            };
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if old_lines[i] == new_lines[j] {
            ops.push(DiffOp {
                kind: DiffOpKind::Equal,
                old_line: Some(offset + i as i64 + 1),
                new_line: Some(offset + j as i64 + 1),
                text: old_lines[i].to_string(),
            });
            i += 1;
            j += 1;
        } else if lengths[(i + 1) * width + j] >= lengths[i * width + j + 1] {
            ops.push(DiffOp {
                kind: DiffOpKind::Delete,
                old_line: Some(offset + i as i64 + 1),
                new_line: None,
                text: old_lines[i].to_string(),
            });
            i += 1;
        } else {
            ops.push(DiffOp {
                kind: DiffOpKind::Insert,
                old_line: None,
                new_line: Some(offset + j as i64 + 1),
                text: new_lines[j].to_string(),
            });
            j += 1;
        }
    }
    while i < n {
        ops.push(DiffOp {
            kind: DiffOpKind::Delete,
            old_line: Some(offset + i as i64 + 1),
            new_line: None,
            text: old_lines[i].to_string(),
        });
        i += 1;
    }
    while j < m {
        ops.push(DiffOp {
            kind: DiffOpKind::Insert,
            old_line: None,
            new_line: Some(offset + j as i64 + 1),
            text: new_lines[j].to_string(),
        });
        j += 1;
    }
    ops
}

// ── 渲染 ────────────────────────────────────────────────────────────────────

/// 把对比结果渲染成一份可签收的文档。
///
/// `composite` 用修订标记（`{+ +}` 插入、`[- -]` 删除）；`summary` 给总计 +
/// 每类元素清单 + 降级说明。**降级说明在两种模式里都出现**——composite 是拿来看的，
/// 看的人同样需要知道这份东西建立在什么上面。
pub fn render(result: &DiffResult) -> String {
    let title = if result.mode == "composite" { "变更对照" } else { "变更摘要" };
    let mut body = String::new();
    body.push_str(&format!("# {title}\n\n"));
    body.push_str(&format!("- 基准：{}\n", result.baseline_label));
    body.push_str(&format!("- 对比：{}\n", result.target_label));
    body.push_str(&format!(
        "- 基准文本层：{}（{} 行）\n",
        result.baseline.source.as_str(),
        result.baseline.line_count
    ));
    body.push_str(&format!(
        "- 对比文本层：{}（{} 行）\n",
        result.target.source.as_str(),
        result.target.line_count
    ));
    if !result.comparable {
        body.push_str("\n## 无法对比\n\n");
        for reason in &result.degradations {
            body.push_str(&format!("- {reason}\n"));
        }
        body.push_str(
            "\n**这份文件不包含差异结论。** 上面的话就是全部结论——不要从空的差异列表里\
             读出\"两份相同\"。\n",
        );
        return body;
    }
    body.push_str(&format!(
        "- 变更：新增 {} 行、删除 {} 行、未变 {} 行，共 {} 处变更块\n",
        result.totals.inserted_lines,
        result.totals.deleted_lines,
        result.totals.equal_lines,
        result.totals.change_blocks
    ));
    if !result.algorithm_note.is_empty() {
        body.push_str(&format!("- 算法：{}\n", result.algorithm_note));
    }

    if !result.degradations.is_empty() {
        body.push_str("\n## 降级说明\n\n");
        for reason in &result.degradations {
            body.push_str(&format!("- {reason}\n"));
        }
    }

    if result.mode == "composite" {
        body.push_str("\n## 对照正文\n\n");
        body.push_str("```text\n");
        for op in &result.ops {
            match op.kind {
                DiffOpKind::Equal => {
                    body.push_str(&format!("  {}\n", op.text));
                }
                DiffOpKind::Insert => {
                    let line = op.new_line.map(|value| value.to_string()).unwrap_or_else(|| "?".to_string());
                    body.push_str(&format!("{line:>5} {{+ {}}}\n", op.text));
                }
                DiffOpKind::Delete => {
                    let line = op.old_line.map(|value| value.to_string()).unwrap_or_else(|| "?".to_string());
                    body.push_str(&format!("{line:>5} [-] {}\n", op.text));
                }
            }
        }
        body.push_str("```\n");
        body.push_str(
            "\n标记含义：`  ` 未变，`{+ }` 新增，`[-]` 删除。行号左列是基准文档的行号，\
             中列是对比文档的行号（此处单列显示，插入行只有新行号、删除行只有旧行号）。\n",
        );
    } else {
        body.push_str("\n## 分类清单\n\n");
        if result.by_class.is_empty() {
            body.push_str("（无变更）\n");
        } else {
            body.push_str("| 元素类别 | 新增 | 删除 |\n| --- | --- | --- |\n");
            for (class, stats) in &result.by_class {
                body.push_str(&format!("| {class} | {} | {} |\n", stats.inserted, stats.deleted));
            }
        }
        body.push_str("\n## 变更明细（前 200 处）\n\n");
        let mut shown = 0usize;
        for op in &result.ops {
            if shown >= 200 {
                body.push_str(&format!(
                    "\n（其余 {} 处未展开。完整行级差异请用 composite 模式。）\n",
                    result.ops.len().saturating_sub(shown)
                ));
                break;
            }
            match op.kind {
                DiffOpKind::Equal => {}
                DiffOpKind::Insert => {
                    let line = op.new_line.map(|value| value.to_string()).unwrap_or_else(|| "?".to_string());
                    body.push_str(&format!("- 新增（{class}，第 {line} 行）：{text}\n", class = ElementClass::of_line(&op.text).as_str(), text = op.text));
                    shown += 1;
                }
                DiffOpKind::Delete => {
                    let line = op.old_line.map(|value| value.to_string()).unwrap_or_else(|| "?".to_string());
                    body.push_str(&format!("- 删除（{class}，第 {line} 行）：{text}\n", class = ElementClass::of_line(&op.text).as_str(), text = op.text));
                    shown += 1;
                }
            }
        }
        body.push_str(
            "\n元素类别按**行的文本形状**判定（`#` 开头算标题、`|` 开头算表格行、\
             `-`/`*` 开头算列表项、空行算空行），不是文档结构解析——\
             签收时要知道这个口径。\n",
        );
    }
    body
}

// ── 文本层抽取 ──────────────────────────────────────────────────────────────

/// 扩展名 → 文本层容器。未知类型一律拒绝，不猜。
fn container_of(path: &Path) -> Option<TextSource> {
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "txt" | "md" | "markdown" | "log" => Some(TextSource::Plain),
        "json" | "jsonl" | "xml" | "csv" | "tsv" | "yaml" | "yml" | "html" | "htm" => {
            Some(TextSource::Structured)
        }
        "pdf" => Some(TextSource::Pdf),
        "docx" => Some(TextSource::Docx),
        _ => None,
    }
}

/// 图片/扫描件扩展名。这些**没有文本层**，报降级而不是报空。
fn is_image(path: &Path) -> bool {
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        extension.as_str(),
        "jpg" | "jpeg" | "png" | "tif" | "tiff" | "bmp" | "gif" | "webp" | "heic" | "pdf" | "doc" | "rtf"
    )
}

/// 同步能抽的文本层：纯文本、结构化文本、docx。
///
/// PDF 走异步抽取器（`parse::pdf_extractor`），不在这里同步做——
/// 把异步硬塞进同步函数只有两条路：阻塞运行时或造假。两条都不走。
pub fn extract_text_layer_sync(path: &Path) -> anyhow::Result<TextLayer> {
    if !path.exists() {
        anyhow::bail!("文件不存在：{}", path.display());
    }
    let Some(source) = container_of(path) else {
        if is_image(path) {
            anyhow::bail!(
                "{} 是图片/扫描件，没有文本层。要对比它必须先 OCR，而 OCR 不在本次对比范围内——\
                 所以这里给不出差异结论，也不给一份假结论。",
                path.display()
            );
        }
        anyhow::bail!(
            "不支持从这个类型抽文本层：{}（{}）",
            path.display(),
            path.extension().map(|value| value.to_string_lossy().to_string()).unwrap_or_else(|| "无扩展名".to_string())
        );
    };
    match source {
        TextSource::Plain | TextSource::Structured => {
            let text = std::fs::read_to_string(path)
                .map_err(|error| anyhow::anyhow!("读 {} 失败：{error}", path.display()))?;
            Ok(TextLayer {
                source,
                line_count: text.lines().count() as i64,
                char_count: text.chars().count() as i64,
                degradation: None,
                text,
            })
        }
        TextSource::Docx => extract_docx_text(path),
        TextSource::Pdf => extract_pdf_text(path),
    }
}

/// 同步抽 PDF 的文本层。`parse::pdf_extractor` 是 `spawn_blocking` 包着一层
/// 同步的 `pdf_extract::extract_text`，导出执行本身就在阻塞线程池里跑，
/// 所以这里直接调同步那一层，不再套一次运行时——套了反而可能死等自己。
///
/// 抽不出内容（扫描型 PDF、加密、异常）**明确降级**：此时说"没有差异"
/// 是彻头彻尾的谎。
fn extract_pdf_text(path: &Path) -> anyhow::Result<TextLayer> {
    let raw = pdf_extract::extract_text(path).map_err(|error| {
        anyhow::anyhow!(
            "PDF 文本层抽取失败（{}）：很可能是扫描件、加密或异常文件。{error}",
            path.display()
        )
    })?;
    let trimmed = raw.trim();
    // 与 parse::pdf_extractor 同一个阈值口径：整篇不足 50 个非空字符 = 没有文本层。
    if trimmed.chars().count() < 50 {
        anyhow::bail!(
            "{} 抽出的文本不足 50 个字符：这是扫描件（没有文本层），不是一份空文档。",
            path.display()
        );
    }
    Ok(TextLayer {
        source: TextSource::Pdf,
        line_count: raw.lines().count() as i64,
        char_count: raw.chars().count() as i64,
        text: raw,
        degradation: Some(
            "PDF 文本层来自自带的文本抽取；扫描页、注释、书签不在内，且分页信息已丢失。".to_string(),
        ),
    })
}

/// 解一个 XML 通用实体引用。`amp` → `&`，`#60` / `#x3C` → `<`。
///
/// 只认 XML 规范里那五个预定义实体与数字引用——docx 的 DTD 不会声明别的。
fn expand_entity(name: &str) -> Option<String> {
    match name {
        "amp" => Some("&".to_string()),
        "lt" => Some("<".to_string()),
        "gt" => Some(">".to_string()),
        "quot" => Some("\"".to_string()),
        "apos" => Some("'".to_string()),
        _ => {
            let digits = name.strip_prefix('#')?;
            let code = if let Some(hex) = digits.strip_prefix('x').or_else(|| digits.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                digits.parse::<u32>().ok()?
            };
            char::from_u32(code).map(|value| value.to_string())
        }
    }
}

/// 抽 docx 的文本层：解包 `word/document.xml`，取 `<w:t>` 的文本，
/// `<w:p>` 之间断开成行。**只读，不写**（legal blackline：原文档一个字节都不动）。
fn extract_docx_text(path: &Path) -> anyhow::Result<TextLayer> {
    let file = std::fs::File::open(path)
        .map_err(|error| anyhow::anyhow!("打开 {} 失败：{error}", path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|error| anyhow::anyhow!("{} 不是可读的 docx（zip）：{error}", path.display()))?;
    let mut entry = archive
        .by_name("word/document.xml")
        .map_err(|error| anyhow::anyhow!("{} 里没有 word/document.xml：{error}", path.display()))?;
    let mut xml = Vec::new();
    entry
        .read_to_end(&mut xml)
        .map_err(|error| anyhow::anyhow!("读 word/document.xml 失败：{error}"))?;
    let xml = String::from_utf8_lossy(&xml).into_owned();

    let mut paragraphs: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut reader = quick_xml::Reader::from_str(&xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(event)) | Ok(quick_xml::events::Event::Empty(event)) => {
                match event.name().as_ref() {
                    b"w:p" => current.clear(),
                    b"w:tab" => current.push('\t'),
                    b"w:br" => current.push('\n'),
                    _ => {}
                }
            }
            Ok(quick_xml::events::Event::Text(event)) => {
                let raw = std::str::from_utf8(event.as_ref()).unwrap_or("");
                current.push_str(raw);
            }
            // quick-xml 把 `&amp;` / `&#x4E2D;` 当成**通用实体引用**单独抛出来，
            // 不在 Event::Text 里。不接这个事件，正文里的 `&` `<` `>` 会整段消失——
            // 而法律文书里这些字符是有意义的（"甲 &amp; 乙"、"&lt;2020&gt; 年"）。
            Ok(quick_xml::events::Event::GeneralRef(event)) => {
                let name = String::from_utf8_lossy(event.as_ref()).into_owned();
                match expand_entity(&name) {
                    Some(text) => current.push_str(&text),
                    // 认不出的实体：留下原文，不静默丢。丢一个字符比留一个
                    // `&foo;` 危险得多——前者让段落变了意思，后者只是难看。
                    None => {
                        current.push('&');
                        current.push_str(&name);
                        current.push(';');
                    }
                }
            }
            Ok(quick_xml::events::Event::End(event)) => {
                if event.name().as_ref() == b"w:p" {
                    paragraphs.push(std::mem::take(&mut current));
                }
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(error) => return Err(anyhow::anyhow!("解析 docx XML 失败：{error}")),
        }
    }
    // 兜底：文档里没有一个 <w:p>（不该发生，但空壳 docx 存在）。
    if paragraphs.is_empty() {
        paragraphs.push(String::new());
    }
    let text = paragraphs.join("\n");
    // 降级说明：docx 抽的是 <w:t> 的拼接，批注、页眉页脚、脚注、域代码都不在里面。
    // 这不是缺陷说明，是口径说明——签收的人需要知道对比的是哪一部分。
    let degradation = Some(
        "docx 文本层取自主文档 XML 的 <w:t>；批注、页眉页脚、脚注、尾注、域代码不在内。"
            .to_string(),
    );
    Ok(TextLayer {
        source: TextSource::Docx,
        line_count: text.lines().count() as i64,
        char_count: text.chars().count() as i64,
        degradation,
        text,
    })
}

/// 给命令层用：能同步就同步，PDF 交给调用方的异步路径。
pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .map(|value| value.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false)
}

/// 把 PDF 抽取结果包成 `TextLayer`。抽取不出内容时**明确降级**：
/// 扫描型 PDF 就是这个下场，而此时说"没有差异"是彻头彻尾的谎。
pub fn pdf_text_layer(markdown: String, degradation: Option<String>) -> TextLayer {
    let line_count = markdown.lines().count() as i64;
    let char_count = markdown.chars().count() as i64;
    let degradation = if markdown.trim().is_empty() {
        Some(
            degradation
                .unwrap_or_else(|| "PDF 抽不出任何文本：很可能是扫描件（没有文本层）。".to_string()),
        )
    } else {
        degradation
    };
    TextLayer {
        source: TextSource::Pdf,
        line_count,
        char_count,
        degradation,
        text: markdown,
    }
}

/// 解析两侧路径，产出对比结果。路径解析失败（扫描件、不支持的类型、
/// 文件不在）都变成**明确的降级说明**，不是空差异列表。
pub fn diff_paths(
    mode: &str,
    baseline_path: &Path,
    target_path: &Path,
) -> anyhow::Result<DiffResult> {
    let baseline_label = path_label(baseline_path);
    let target_label = path_label(target_path);
    let (baseline, target) = match (
        extract_text_layer_sync(baseline_path),
        extract_text_layer_sync(target_path),
    ) {
        (Ok(baseline), Ok(target)) => (baseline, target),
        (Err(baseline_error), Ok(_)) => {
            return Ok(degraded_result(
                mode,
                &baseline_label,
                &target_label,
                TextSource::Plain,
                TextSource::Plain,
                &format!("基准文档抽不出文本层：{baseline_error}"),
            ));
        }
        (Ok(_), Err(target_error)) => {
            return Ok(degraded_result(
                mode,
                &baseline_label,
                &target_label,
                TextSource::Plain,
                TextSource::Plain,
                &format!("对比文档抽不出文本层：{target_error}"),
            ));
        }
        (Err(baseline_error), Err(target_error)) => {
            return Ok(degraded_result(
                mode,
                &baseline_label,
                &target_label,
                TextSource::Plain,
                TextSource::Plain,
                &format!(
                    "两侧都抽不出文本层。基准：{baseline_error}；对比：{target_error}"
                ),
            ));
        }
    };
    Ok(diff_texts(mode, &baseline_label, &target_label, baseline, target))
}

/// 一份"抽不出文本"的结果。`comparable = false`，所以任何读它的人
/// 都不会看到一份看起来正常的空差异。
pub fn degraded_result(
    mode: &str,
    baseline_label: &str,
    target_label: &str,
    baseline_source: TextSource,
    target_source: TextSource,
    reason: &str,
) -> DiffResult {
    let degraded = DiffResult {
        mode: mode.to_string(),
        baseline_label: baseline_label.to_string(),
        target_label: target_label.to_string(),
        baseline: TextLayer {
            source: baseline_source,
            text: String::new(),
            degradation: Some(reason.to_string()),
            line_count: 0,
            char_count: 0,
        },
        target: TextLayer {
            source: target_source,
            text: String::new(),
            degradation: Some(reason.to_string()),
            line_count: 0,
            char_count: 0,
        },
        ops: Vec::new(),
        totals: DiffTotals::default(),
        by_class: std::collections::BTreeMap::new(),
        degradations: vec![reason.to_string()],
        comparable: false,
        algorithm_note: "未执行对比：一侧或两侧没有文本层".to_string(),
        rendered: String::new(),
    };
    let rendered = render(&degraded);
    DiffResult { rendered, ..degraded }
}

/// 路径的显示名。用文件名，不用全路径——全路径在签收文档里是噪声。
pub fn path_label(path: &Path) -> String {
    path.file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// 供测试与调用方复用：把相对路径拼成绝对路径（不 canonicalize，
/// NAS 离线时文件可能不在，但路径仍要能算出来）。
pub fn join_under(root: &Path, relative: &str) -> PathBuf {
    root.join(relative.trim_start_matches('/'))
}

// ── 测试 ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn layer(text: &str) -> TextLayer {
        TextLayer {
            source: TextSource::Plain,
            text: text.to_string(),
            degradation: None,
            line_count: text.lines().count() as i64,
            char_count: text.chars().count() as i64,
        }
    }

    fn write_temp(name: &str, text: &str) -> PathBuf {
        write_temp_bytes(name, text.as_bytes())
    }

    fn write_temp_bytes(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("casy-diff-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(bytes).unwrap();
        path
    }

    /// 造一个最小但合法的 docx：zip 里放一个 word/document.xml。
    fn write_docx(paragraphs: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("casy-docx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.docx");
        let file = std::fs::File::create(&path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options: zip::write::FileOptions =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        writer.start_file("word/document.xml", options).unwrap();
        let body: String = paragraphs
            .iter()
            .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
            .collect();
        writer
            .write_all(format!("<?xml version=\"1.0\"?><w:document xmlns:w=\"x\">{body}</w:document>").as_bytes())
            .unwrap();
        writer.finish().unwrap();
        path
    }

    // ── 自检 8：两个 Word 版本对比 ──────────────────────────────────────────

    #[test]
    fn two_docx_versions_produce_a_signable_change_list() {
        let before = write_docx(&["1. 权利要求书", "一种方法，包括步骤 A。", "步骤 A 之后执行步骤 B。"]);
        let after = write_docx(&[
            "1. 权利要求书",
            "一种方法，包括步骤 A。",
            "步骤 A 之后执行步骤 C。",
            "步骤 C 之后执行步骤 D。",
        ]);
        let result = diff_paths("summary", &before, &after).unwrap();
        assert!(result.comparable, "两侧都抽到了文本：{:?}", result.degradations);
        assert_eq!(result.totals.inserted_lines, 2, "C 行改掉 + D 行新增");
        assert_eq!(result.totals.deleted_lines, 1);
        assert!(result.totals.equal_lines >= 2, "前两行有公共前缀");
        assert!(result.totals.change_blocks >= 1);

        let document = render(&result);
        // 可签收：标题、两侧标识、总计、分类清单、口径说明都要在。
        assert!(document.contains("# 变更摘要"));
        assert!(document.contains("t.docx"));
        assert!(document.contains("新增 2 行"));
        assert!(document.contains("分类清单"));
        assert!(document.contains("元素类别按"));
        assert!(document.contains("docx 文本层取自"), "降级口径要写进签收文档");

        // composite：修订标记。
        let composite = diff_paths("composite", &before, &after).unwrap();
        let rendered = render(&composite);
        assert!(rendered.contains("{+ "), "插入要用修订标记标出来");
        assert!(rendered.contains("[-] "), "删除要用修订标记标出来");
    }

    #[test]
    fn the_originals_are_never_touched_by_a_comparison() {
        let before = write_docx(&["第一段。", "第二段。"]);
        let after = write_docx(&["第一段。", "第二段改了。"]);
        let before_bytes = std::fs::read(&before).unwrap();
        let after_bytes = std::fs::read(&after).unwrap();
        diff_paths("composite", &before, &after).unwrap();
        diff_paths("summary", &before, &after).unwrap();
        // legal blackline：结果在第三个新文档里，两个原文档一个字节都不动。
        assert_eq!(std::fs::read(&before).unwrap(), before_bytes);
        assert_eq!(std::fs::read(&after).unwrap(), after_bytes);
    }

    // ── 自检 8（扫描件）：明确降级 ──────────────────────────────────────────

    #[test]
    fn a_scan_without_a_text_layer_degrades_loudly_instead_of_claiming_no_difference() {
        let scan = write_temp_bytes("扫描件.tiff", b"\x49\x49\x2a\x00 not really a tiff");
        let text = write_temp("甲意见.md", "# 甲意见\n\n正文一段。\n");
        let result = diff_paths("summary", &scan, &text).unwrap();
        assert!(!result.comparable, "抽不出文本层就不算可对比");
        assert!(result.degradations.iter().any(|reason| reason.contains("没有文本层")), "{:?}", result.degradations);
        assert!(result.totals.inserted_lines == 0 && result.totals.deleted_lines == 0, "不可对比时不该有差异计数");

        let document = render(&result);
        assert!(document.contains("无法对比"));
        assert!(document.contains("不要从空的差异列表里"), "必须堵住「空 = 相同」这个误读");
    }

    #[test]
    fn an_unsupported_type_says_so_rather_than_returning_an_empty_diff() {
        let mystery = write_temp("甲.xyz", "whatever");
        let text = write_temp("乙.md", "# 乙\n\n正文。\n");
        let result = diff_paths("composite", &mystery, &text).unwrap();
        assert!(!result.comparable);
        assert!(result.degradations[0].contains("不支持"));
    }

    #[test]
    fn a_pdf_with_no_text_at_all_is_flagged_as_a_probable_scan() {
        let empty_pdf = pdf_text_layer(String::new(), None);
        assert!(empty_pdf.degradation.is_some(), "空 PDF 必须降级");
        assert!(empty_pdf.degradation.as_deref().unwrap().contains("扫描件"));
        let with_text = pdf_text_layer("第一页正文".to_string(), None);
        assert!(with_text.degradation.is_none(), "抽到文本的 PDF 不降级");
        assert_eq!(with_text.line_count, 1);
    }

    #[test]
    fn two_empty_documents_are_not_reported_as_identical() {
        let empty_a = write_temp("空甲.md", "");
        let empty_b = write_temp("空乙.md", "");
        let result = diff_paths("summary", &empty_a, &empty_b).unwrap();
        assert!(!result.comparable, "两边都抽不到一行时不能算\"对比过了，相同\"");
        assert!(result.degradations.iter().any(|reason| reason.contains("两侧都抽不到")));
    }

    // ── 行级 diff 本身 ──────────────────────────────────────────────────────

    #[test]
    fn a_middle_edit_is_reported_as_one_delete_and_one_insert() {
        let before = layer("第一行\n第二行\n第三行\n第四行\n第五行");
        let after = layer("第一行\n第二行\n第三行改了\n第四行\n第五行");
        let result = diff_texts("composite", "a.md", "b.md", before, after);
        assert!(result.comparable);
        assert_eq!(result.totals.inserted_lines, 1);
        assert_eq!(result.totals.deleted_lines, 1);
        assert_eq!(result.totals.change_blocks, 1, "相邻的删+增算一处变更块");
        assert_eq!(result.totals.equal_lines, 4);
        // 行号必须连续：composite 要对得上原文。
        let equal_lines: Vec<i64> = result
            .ops
            .iter()
            .filter(|op| op.kind == DiffOpKind::Equal)
            .filter_map(|op| op.new_line)
            .collect();
        assert_eq!(equal_lines, vec![1, 2, 4, 5]);
    }

    #[test]
    fn an_append_at_the_end_is_a_pure_insert() {
        let before = layer("一\n二\n三");
        let after = layer("一\n二\n三\n四");
        let result = diff_texts("summary", "a", "b", before, after);
        assert_eq!(result.totals.inserted_lines, 1);
        assert_eq!(result.totals.deleted_lines, 0);
        let insert = result.ops.iter().find(|op| op.kind == DiffOpKind::Insert).unwrap();
        assert_eq!(insert.new_line, Some(4));
        assert_eq!(insert.old_line, None);
    }

    #[test]
    fn a_pure_deletion_keeps_the_old_line_numbers() {
        let before = layer("一\n二\n三\n四");
        let after = layer("一\n四");
        let result = diff_texts("summary", "a", "b", before, after);
        assert_eq!(result.totals.deleted_lines, 2);
        assert_eq!(result.totals.inserted_lines, 0);
        let deleted: Vec<i64> = result
            .ops
            .iter()
            .filter(|op| op.kind == DiffOpKind::Delete)
            .filter_map(|op| op.old_line)
            .collect();
        assert_eq!(deleted, vec![2, 3]);
    }

    #[test]
    fn element_classes_are_counted_separately() {
        let before = layer("# 标题\n\n正文一\n- 列表一");
        let after = layer("# 标题改了\n\n正文一\n- 列表一\n- 列表二\n| 表格 |");
        let result = diff_texts("summary", "a", "b", before, after);
        assert_eq!(result.by_class.get("标题").map(|value| value.inserted), Some(1));
        assert_eq!(result.by_class.get("标题").map(|value| value.deleted), Some(1));
        assert_eq!(result.by_class.get("列表项").map(|value| value.inserted), Some(1));
        assert_eq!(result.by_class.get("表格行").map(|value| value.inserted), Some(1));
        assert_eq!(result.by_class.get("空行").map(|value| value.inserted).unwrap_or(0), 0);
    }

    #[test]
    fn a_change_spanning_a_blank_line_counts_as_two_blocks() {
        let before = layer("一\n\n二");
        let after = layer("一改了\n\n二改了");
        let result = diff_texts("composite", "a", "b", before, after);
        assert_eq!(result.totals.change_blocks, 2, "中间夹一个未变行就必须算两处");
    }

    #[test]
    fn an_unknown_mode_is_refused_rather_than_silently_picking_one() {
        let result = std::panic::catch_unwind(|| {
            diff_texts("bogus", "a", "b", layer("一"), layer("二"))
        });
        assert!(result.is_err(), "两种模式的产物用途完全不同，不能默认挑一个");
    }

    #[test]
    fn docx_text_comes_from_the_document_body_and_paragraphs_become_lines() {
        let path = write_docx(&["第一段", "第二段 &amp; 转义"]);
        let extracted = extract_text_layer_sync(&path).unwrap();
        assert_eq!(extracted.source, TextSource::Docx);
        assert_eq!(extracted.text.lines().count(), 2);
        assert!(extracted.text.contains("第二段 & 转义"), "XML 实体要解：{}", extracted.text);
        assert!(extracted.degradation.is_some(), "docx 的口径限制要说明");
    }

    #[test]
    fn a_plain_text_file_needs_no_degradation_note() {
        let path = write_temp("甲.md", "# 甲\n\n正文。\n");
        let extracted = extract_text_layer_sync(&path).unwrap();
        assert_eq!(extracted.source, TextSource::Plain);
        assert!(extracted.degradation.is_none());
        assert_eq!(extracted.line_count, 3);
    }

    #[test]
    fn a_missing_file_is_an_error_not_an_empty_layer() {
        let missing = std::env::temp_dir().join("casy-diff-missing-does-not-exist.md");
        assert!(extract_text_layer_sync(&missing).is_err());
    }

    #[test]
    fn the_summary_says_which_lines_it_did_not_expand() {
        let mut before_lines: Vec<String> = (0..260).map(|index| format!("旧行 {index}")).collect();
        let mut after_lines: Vec<String> = (0..260).map(|index| format!("新行 {index}")).collect();
        before_lines.push("收尾".to_string());
        after_lines.push("收尾".to_string());
        let result = diff_texts(
            "summary",
            "a",
            "b",
            layer(&before_lines.join("\n")),
            layer(&after_lines.join("\n")),
        );
        let document = render(&result);
        assert!(document.contains("未展开"), "超长清单要说明截断了，不能看起来像全部");
    }
}

// ── 导出集成：附带变更摘要 ───────────────────────────────────────────────────

/// 一次变更摘要附件的产物。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSummaryEntry {
    /// 导出项的目标名（不是源路径——签收文档要对得上收件方拿到的东西）。
    pub destination: String,
    /// 基准版本的显示串。`None` = 这一项没有更早的版本。
    pub baseline_version: Option<String>,
    pub target_version: Option<String>,
    /// 对比结论。`None` = 没能对比，原因在 `note` 里。
    pub summary: Option<DiffResult>,
    /// 说明这一项为什么长这样。没有基准版本 / 抽不出文本 / 找不到路径，都说。
    pub note: String,
}

/// 一次导出批次的变更摘要附件。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSummaryReport {
    pub mode: String,
    pub entries: Vec<ChangeSummaryEntry>,
    /// 没能对比的项数。>0 时附件里必须写清楚，不能只列成功的那几个。
    pub degraded_count: i64,
}

/// 给导出批次算变更摘要。
///
/// **基准是同一个文件实例的前一版**：`dossier_revisions.supersedes_id` 指向它。
/// 找不到前一版 → 这一项就是"新增文件"，没有可对比的东西，明说。
///
/// **路径从 `case_files` 现算**：`dossier_blobs` 是内容寻址的、没有路径列
/// （同一个 blob 可以出现在很多路径下），所以"前一版的内容"要反过来找
/// 一个 `case_files.blob_sha256` 等于它的行。找不到就明说"前一版的内容在盘上
/// 没有对应文件"——**不编一份对比**。
pub fn change_summary_report(
    conn: &rusqlite::Connection,
    mode: &str,
    plan: &crate::dossier::export::DossierExportPlan,
    selected: &[&crate::dossier::export::ExportPlanItem],
) -> ChangeSummaryReport {
    let mut entries = Vec::new();
    let mut degraded = 0i64;
    for item in selected {
        // 这一项对应的 head revision：按 blob 反查（导出的是内容，不是版本行）。
        let current: Option<(String, i64, i64, Option<String>)> = conn
            .query_row(
                "SELECT id, version_major, version_minor, supersedes_id FROM dossier_revisions
                 WHERE blob_sha256 = ?1 ORDER BY created_at DESC LIMIT 1",
                params![item.expected_sha256.as_deref().unwrap_or("")],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .unwrap_or(None);

        let Some((_current_id, major, minor, supersedes)) = current else {
            degraded += 1;
            entries.push(ChangeSummaryEntry {
                destination: item.destination.clone(),
                baseline_version: None,
                target_version: None,
                summary: None,
                note: format!("{} 没有登记任何版本（dossier_revisions 里按 blob 查不到），无从对比。", item.destination),
            });
            continue;
        };
        let target_version = Some(format!("v{major}.{minor}"));

        let Some(supersedes) = supersedes.filter(|value| !value.trim().is_empty()) else {
            entries.push(ChangeSummaryEntry {
                destination: item.destination.clone(),
                baseline_version: None,
                target_version,
                summary: None,
                note: format!("{} 是这一版的第一条记录，没有更早的版本可对比。", item.destination),
            });
            continue;
        };

        let baseline: Option<(Option<String>, String)> = conn
            .query_row(
                "SELECT blob_sha256, version_major || '.' || version_minor FROM dossier_revisions
                 WHERE id = ?1",
                params![supersedes],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .unwrap_or(None);
        let Some((Some(baseline_blob), baseline_version)) = baseline else {
            degraded += 1;
            entries.push(ChangeSummaryEntry {
                destination: item.destination.clone(),
                baseline_version: Some(supersedes.clone()),
                target_version,
                summary: None,
                note: format!(
                    "{} 的前一版（{}）没有登记内容指针，对比不了。",
                    item.destination, supersedes
                ),
            });
            continue;
        };

        // 两侧路径：当前项用自己的 source_path；前一版按 blob 反查 case_files，
        // 一次查询同时取回相对路径与根地址（NAS 离线时相对路径仍要能算出来）。
        let baseline_path: Option<String> = conn
            .query_row(
                "SELECT f.relative_path, COALESCE(r.uri, '') FROM case_files f
                 LEFT JOIN dossier_roots r ON r.id = f.root_id
                 WHERE f.blob_sha256 = ?1 AND f.deleted_at IS NULL
                 ORDER BY f.id LIMIT 1",
                params![baseline_blob],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .unwrap_or(None)
            .map(|(relative, root)| format!("{}/{}", root.trim_end_matches('/'), relative));
        let Some(baseline_path) = baseline_path else {
            degraded += 1;
            entries.push(ChangeSummaryEntry {
                destination: item.destination.clone(),
                baseline_version: Some(baseline_version),
                target_version,
                summary: None,
                note: format!(
                    "{} 的前一版内容（{}）在已登记文件里找不到对应路径，无法读取对比。",
                    item.destination, baseline_blob
                ),
            });
            continue;
        };

        match diff_paths(mode, Path::new(&baseline_path), Path::new(&item.source_path)) {
            Ok(summary) => {
                if !summary.comparable {
                    degraded += 1;
                }
                entries.push(ChangeSummaryEntry {
                    destination: item.destination.clone(),
                    baseline_version: Some(baseline_version),
                    target_version,
                    summary: Some(summary),
                    note: String::new(),
                });
            }
            Err(error) => {
                degraded += 1;
                entries.push(ChangeSummaryEntry {
                    destination: item.destination.clone(),
                    baseline_version: Some(baseline_version),
                    target_version,
                    summary: None,
                    note: format!("{} 对比失败：{error}", item.destination),
                });
            }
        }
    }
    let _ = plan;
    ChangeSummaryReport { mode: mode.to_string(), entries, degraded_count: degraded }
}

/// 变更摘要附件的正文（`00-变更摘要.md`）。
///
/// 与其它四个附件同源：目录导出与 ZIP 导出共用这一份正文。
pub fn change_summary_body(report: &ChangeSummaryReport) -> String {
    let mut body = String::new();
    body.push_str("# 变更摘要\n\n");
    body.push_str(&format!("- 模式：{}\n", report.mode));
    body.push_str(&format!("- 附带项：{}\n", report.entries.len()));
    body.push_str(&format!("- 其中没能对比：{}\n\n", report.degraded_count));
    if report.degraded_count > 0 {
        body.push_str("**下面有没能对比的项。** 它们的说明就在各自条目里——\
                       「没对比」和「对比过了，没有差异」是两回事，别混。\n\n");
    }
    for entry in &report.entries {
        body.push_str(&format!("## {}\n\n", entry.destination));
        body.push_str(&format!(
            "- 基准：{}\n",
            entry.baseline_version.as_deref().unwrap_or("无（第一版）")
        ));
        body.push_str(&format!(
            "- 对比：{}\n",
            entry.target_version.as_deref().unwrap_or("未登记")
        ));
        match &entry.summary {
            // 可对比的项：整份签收文档原样收进来。摘要里只放一行计数是不够的——
            // 收件方要能指着某一行说"这行改了"，那需要行级明细。
            Some(summary) if summary.comparable => {
                body.push_str(&format!(
                    "- 变更：新增 {} 行、删除 {} 行、未变 {} 行，共 {} 处变更块\n",
                    summary.totals.inserted_lines,
                    summary.totals.deleted_lines,
                    summary.totals.equal_lines,
                    summary.totals.change_blocks
                ));
                for reason in &summary.degradations {
                    body.push_str(&format!("- 降级：{reason}\n"));
                }
                body.push('\n');
                body.push_str(&summary.rendered);
                body.push('\n');
            }
            Some(summary) => {
                for reason in &summary.degradations {
                    body.push_str(&format!("- 无法对比：{reason}\n"));
                }
                body.push('\n');
            }
            None => {
                body.push('\n');
            }
        }
        if !entry.note.is_empty() {
            body.push_str(&format!("- 说明：{}\n", entry.note));
        }
        body.push('\n');
    }
    body
}
