//! M1.2 命名策略与术语表：**完全确定性**的渲染链。
//!
//! 设计依据：设计文档 §6.1–§6.5、实施计划 §6 M1.2。
//!
//! 本模块的硬边界：
//! - **不接 AI**。模板 + 术语表 + 字段值 → 文件名，三步全是确定性的。
//!   AI 只在此后的任务里出文书类型与术语候选（带证据），不产最终文件名。
//! - **未知留空**。字段没有证据就省略对应 token，不用 mtime、当前位置或模型常识补齐。
//! - **不自动改名**。渲染结果只是提案；NFC 规范化、冲突消解一律留给用户确认。
//! - **绝不静默纠正历史名称**。原名写 405 而案件登记是 404 时，保留原名，
//!   把冲突写进 `dossier_field_observations`，由人裁决（`number_conflicts`）。
//! - **绝不产生 `-1` 后缀**。碰撞是预检报出的问题，不是自动消解的对象（铁律 4）。

use crate::db;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

// ── 模板 token ───────────────────────────────────────────────────────────────

/// 模板可用 token。顺序即文档顺序；`GLOSSARY_TOKENS` 是会过术语表的那两个。
pub const TOKENS: [&str; 12] = [
    "case_no",
    "case_short",
    "doc_type",
    "stage",
    "subject",
    "doc_date",
    "version",
    "patent_no",
    "evidence_no",
    "original_name",
    "ext",
    "seq",
];

/// 会过术语表查找的 token。其余 token 的字面值直接来自字段，不翻译。
pub const GLOSSARY_TOKENS: [&str; 2] = ["doc_type", "stage"];

/// 分隔符字符集合：token 值为空时，连同相邻的一个这类字符一起删掉，
/// 避免出现 `A__B` 或 `A_` 这种残渣。
fn is_separator(c: char) -> bool {
    matches!(
        c,
        '_' | '-' | '/' | '.' | ' ' | ',' | '(' | ')' | '[' | ']' | '、' | '，' | '－' | '·'
    )
}

fn is_pure_separator(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_separator)
}

/// 模板的一段：字面量或 token 引用。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seg {
    Lit(String),
    Tok(String),
}

/// 把 `{a}_b_{c}` 解析成段序列。无法识别的 `{...}` 保持字面量，
/// 这样模板里出现表情或普通花括号文本时不会静默丢失。
fn parse_template(template: &str) -> Vec<Seg> {
    let mut segs = Vec::new();
    let mut lit = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' {
            let mut name = String::new();
            let mut closed = false;
            while let Some(&n) = chars.peek() {
                chars.next();
                if n == '}' {
                    closed = true;
                    break;
                }
                name.push(n);
            }
            if closed && TOKENS.contains(&name.as_str()) {
                if !lit.is_empty() {
                    segs.push(Seg::Lit(std::mem::take(&mut lit)));
                }
                segs.push(Seg::Tok(name));
            } else {
                // 不是已知 token：按字面量保留（含花括号本身）。
                lit.push('{');
                lit.push_str(&name);
                if closed {
                    lit.push('}');
                }
            }
        } else {
            lit.push(c);
        }
    }
    if !lit.is_empty() {
        segs.push(Seg::Lit(lit));
    }
    segs
}

// ── 字段与结果 ───────────────────────────────────────────────────────────────

/// 渲染输入的字段值。**每个字段要么有证据、要么 None。**
///
/// 这里刻意不用 `String` 而用 `Option<String>`：空串与"没有证据"是两件事，
/// 后者必须省略 token 而不是渲染出一个空片段。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NamingFields {
    pub case_no: Option<String>,
    pub case_short: Option<String>,
    /// 文书类型；会过术语表（zh 恒等，en 查 `source_term`→`target_term`）
    pub doc_type: Option<String>,
    /// 程序阶段；会过术语表
    pub stage: Option<String>,
    pub subject: Option<String>,
    /// ISO 日期 `YYYY-MM-DD`。渲染时按策略语言格式化（zh `20260410` / en `2026-04-10`）
    pub doc_date: Option<String>,
    pub version: Option<String>,
    pub patent_no: Option<String>,
    pub evidence_no: Option<String>,
    /// 原名去扩展名。放它进模板是"不丢信息"的最直接保证
    pub original_name: Option<String>,
    pub ext: Option<String>,
    /// 数字序列（同批次内递增，从 1 起）。仅 `{seq}` 使用
    pub seq: Option<u32>,
}

impl NamingFields {
    fn value_of(&self, token: &str, language: &str) -> Option<String> {
        let raw = match token {
            "case_no" => self.case_no.clone(),
            "case_short" => self.case_short.clone(),
            "doc_type" => self.doc_type.clone(),
            "stage" => self.stage.clone(),
            "subject" => self.subject.clone(),
            "doc_date" => self.doc_date.as_deref().and_then(|d| format_date(d, language)),
            "version" => self.version.clone(),
            "patent_no" => self.patent_no.clone(),
            "evidence_no" => self.evidence_no.clone(),
            "original_name" => self.original_name.clone(),
            "ext" => self
                .ext
                .as_deref()
                .map(|e| e.trim().trim_start_matches('.').to_string())
                .filter(|e| !e.is_empty()),
            "seq" => self.seq.map(|n| n.to_string()),
            _ => None,
        };
        raw.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    }
}

/// 按策略语言格式化 ISO 日期。无法解析的日期返回 None（不虚构年份）。
fn format_date(iso: &str, language: &str) -> Option<String> {
    let trimmed = iso.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let (y, m, d) = (
        trimmed.get(0..4)?,
        trimmed.get(5..7)?,
        trimmed.get(8..10)?,
    );
    if !y.chars().all(|c| c.is_ascii_digit())
        || !m.chars().all(|c| c.is_ascii_digit())
        || !d.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    match language {
        "zh" => Some(format!("{y}{m}{d}")),
        _ => Some(format!("{y}-{m}-{d}")),
    }
}

/// 一条**已核定**的术语。`confirmed_by` / `confirmed_at` 由加载处保证非空。
#[derive(Debug, Clone)]
pub struct GlossaryEntry {
    pub source_term: String,
    pub target_term: String,
}

/// 信息保留检查发现的"将丢失片段"。
///
/// 需要 `Deserialize`：导出计划（`dossier_exports.manifest_json`）里带这份清单，
/// 恢复协议读回计划时不重算——中断前发现的丢失片段必须原样生效。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LostFragment {
    /// 片段类别：`case_number` / `patent_number` / `evidence_number` /
    /// `version_label` / `digit_run` / `cjk_token`
    pub kind: String,
    /// 从原名里抽出来的原文
    pub fragment: String,
    /// 它在原名里的字符偏移（界面要高亮就得有位置）
    pub offset: usize,
    /// 为什么认为它会丢
    pub reason: String,
}

/// 预检发现的问题。**没有一类是"已自动修复"的**——全部要人看一眼。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NamingIssue {
    /// `component_too_long` / `path_too_long` / `windows_reserved_name` /
    /// `control_character` / `trailing_dot_or_space` / `illegal_character` /
    /// `not_nfc` / `case_collision` / `number_conflict` / `unknown_token`
    pub kind: String,
    pub severity: String,
    pub detail: String,
    /// 相关路径分量或完整路径（碰撞类给全部参与方）
    pub subject: String,
}

/// 一次渲染的完整结果：提案 + 它自带的所有警告。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RenderedName {
    pub filename: String,
    pub directory: String,
    pub tokens_used: Vec<String>,
    /// 值为空/未知而被省略的 token——"未知留空"的可视化
    pub tokens_omitted: Vec<String>,
    /// 术语未核定、回退原词的 token 及原词
    pub glossary_fallbacks: Vec<String>,
    pub lost_fragments: Vec<LostFragment>,
    pub issues: Vec<NamingIssue>,
    /// 历史名称与登记事实的冲突（如文件名 405 vs 案件 404）。
    /// 非空时**不得采用本渲染结果**，调用方要把原名与冲突都写进字段观察。
    pub number_conflicts: Vec<NamingIssue>,
}

// ── 渲染 ─────────────────────────────────────────────────────────────────────

/// 渲染文件名与目录名。纯函数：同样的输入永远得到同样的输出。
///
/// 术语查找语义：`source_term` 视为规范词（中文），`target_term` 是其译名。
/// - zh 策略：`{doc_type}` / `{stage}` 直接用字段值（规范词本身就是中文）；
/// - en / other 策略：拿字段值查 `source_term`，命中**已核定**条目才用 `target_term`，
///   否则保留原词并记一条 `glossary_fallbacks`。
///
/// 未核定的术语一律不用——这是 §6.5「术语表人工核定界面；未核定的术语不用，
/// 回退到原词」的落点。
pub fn render(
    policy: &DossierNamingPolicy,
    fields: &NamingFields,
    glossary: &[GlossaryEntry],
) -> RenderedName {
    let mut tokens_used = Vec::new();
    let mut tokens_omitted = Vec::new();
    let mut issues = Vec::new();

    // 术语回退记录放在 RefCell 里：闭包要能同时被 filename 与 directory 两次
    // 调用（必须是 Fn），而回退列表要跨两次调用累积。
    let fallbacks = std::cell::RefCell::new(Vec::new());
    let resolve = |token: &str| -> Option<String> {
        let value = fields.value_of(token, &policy.language)?;
        if GLOSSARY_TOKENS.contains(&token) {
            if policy.language == "zh" {
                return Some(value);
            }
            let hit = glossary.iter().find(|entry| entry.source_term == value);
            match hit {
                Some(entry) if !entry.target_term.trim().is_empty() => Some(entry.target_term.clone()),
                _ => {
                    fallbacks.borrow_mut().push(format!("{token}={value}"));
                    Some(value)
                }
            }
        } else {
            Some(value)
        }
    };

    let filename = render_template(&policy.filename_template, &resolve, &mut tokens_used, &mut tokens_omitted, &mut issues);
    let directory = render_template(&policy.directory_template, &resolve, &mut tokens_used, &mut tokens_omitted, &mut issues);
    let glossary_fallbacks = fallbacks.into_inner();

    let lost_fragments = check_information_preservation(fields, &filename, &directory);

    RenderedName {
        filename,
        directory,
        tokens_used,
        tokens_omitted,
        glossary_fallbacks,
        lost_fragments,
        issues,
        number_conflicts: detect_number_conflicts(fields),
    }
}

fn render_template(
    template: &str,
    resolve: &impl Fn(&str) -> Option<String>,
    tokens_used: &mut Vec<String>,
    tokens_omitted: &mut Vec<String>,
    issues: &mut Vec<NamingIssue>,
) -> String {
    let segs = parse_template(template);
    let n = segs.len();
    let mut keep = vec![true; n];
    let mut values: Vec<Option<String>> = vec![None; n];

    for (i, seg) in segs.iter().enumerate() {
        if let Seg::Tok(name) = seg {
            match resolve(name) {
                Some(value) => {
                    tokens_used.push(name.clone());
                    values[i] = Some(value);
                }
                None => {
                    keep[i] = false;
                    tokens_omitted.push(name.clone());
                }
            }
        }
    }

    // 空 token 相邻的一个纯分隔符字面量一并删掉：优先删前面的，
    // 前面不是分隔符才删后面的。两个 token 连续为空时第二个会往前找，
    // 前一个已被删 → 改删后面的，最终不留残渣。
    for i in 0..n {
        if keep[i] {
            continue;
        }
        if i > 0 && keep[i - 1] {
            if let Seg::Lit(s) = &segs[i - 1] {
                if is_pure_separator(s) {
                    keep[i - 1] = false;
                    continue;
                }
            }
        }
        if i + 1 < n && keep[i + 1] {
            if let Seg::Lit(s) = &segs[i + 1] {
                if is_pure_separator(s) {
                    keep[i + 1] = false;
                }
            }
        }
    }

    // 模板里出现未知 {token} 时 parse_template 已按字面量保留；这里再报一条，
    // 因为"看起来像 token 但没生效"是最容易骗过人的一类错误。
    if template.contains('{') {
        for seg in &segs {
            if let Seg::Lit(s) = seg {
                if s.contains('{') {
                    issues.push(NamingIssue {
                        kind: "unknown_token".to_string(),
                        severity: "warning".to_string(),
                        detail: format!("模板含无法识别的 token 字面量 `{s}`，已按原样输出"),
                        subject: s.clone(),
                    });
                }
            }
        }
    }

    let mut out = String::new();
    for (i, seg) in segs.iter().enumerate() {
        if !keep[i] {
            continue;
        }
        match seg {
            Seg::Lit(s) => out.push_str(s),
            Seg::Tok(_) => {
                if let Some(value) = &values[i] {
                    out.push_str(value);
                }
            }
        }
    }
    // 名字里的路径分隔符必须是目录模板的事；文件名模板里出现 `/` 说明模板写错了。
    let trimmed: String = out.trim_matches(|c: char| is_separator(c) || c.is_whitespace()).to_string();
    if trimmed.contains('/') {
        issues.push(NamingIssue {
            kind: "illegal_character".to_string(),
            severity: "error".to_string(),
            detail: "文件名模板渲染结果含 `/`，请检查模板".to_string(),
            subject: trimmed.clone(),
        });
    }
    trimmed
}

// ── 信息保留检查（§6.2 / §6.5 硬要求） ──────────────────────────────────────

/// 从原名里抽出"标识性片段"。
///
/// 五类，全部用确定性规则抽，不猜：
/// 1. `case_number` —— 中式案号 `（2026）苏05民初404号` 及宽松变体；
/// 2. `patent_number` —— `ZL…` / `CN…` / `PCT…` / `US…` / `EP…` / `JP…` 及 `XX`+9 位以上数字；
/// 3. `evidence_number` —— `证据N` / `附件N` / `Exhibit N` / `Ex. N`；
/// 4. `version_label` —— `v1` / `V4.2` / `_r2` / `第2版` / `rev.3` / `final` / `draft` / `定稿` / `草稿`；
/// 5. `digit_run` —— 任何 ≥5 位连续数字（兜底：前四类没覆盖到的长编号仍要报）；
/// 6. `cjk_token` —— ≥2 字的 CJK 词（兜底：可能是标题或作者标记）。
///
/// 兜底两类会带来噪音，但**漏报的代价是不该丢的信息静默消失**，所以宁可多报。
fn extract_fragments(original_name: &str) -> Vec<(String, String, usize)> {
    let mut found: Vec<(String, String, usize)> = Vec::new();
    let mut push = |kind: &str, text: &str, offset: usize| {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        if found.iter().any(|(_, existing, _)| existing == t) {
            return;
        }
        found.push((kind.to_string(), t.to_string(), offset));
    };

    // 案号：宽松匹配「（四位年）」+ 中间任意非分隔内容 + 「…号」。
    let case_re = regex::Regex::new(r"[（(]\s*\d{4}\s*[）)][^，,；;]{0,24}?号").unwrap();
    for m in case_re.find_iter(original_name) {
        push("case_number", m.as_str(), m.start());
    }

    // 专利号：国家前缀 + 长数字（含小数点分隔）。
    // 贪婪吃到非 `[\d.]` 为止，再把尾部多余的点剃掉——不能用 `\b` 收尾，
    // 因为 `_` 也是单词字符，`ZL…470.9_证据` 里 `9` 与 `_` 之间没有边界，
    // 那样会把 `.9` 整段漏掉（专利号被截断，正是基准集要防的事）。
    let patent_re = regex::Regex::new(r"(?i)\b(?:ZL|CN|PCT|US|EP|JP|KR|WO)[A-Z]*\d[\d.]*").unwrap();
    for m in patent_re.find_iter(original_name) {
        let text = m.as_str().trim_end_matches('.');
        push("patent_number", text, m.start());
    }

    // 证据/附件编号。
    let evidence_re = regex::Regex::new(r"(?i)(?:证据|附件|Exhibit|Ex\.?|Att\.?)\s*[-_]?\s*[A-Za-z0-9]{1,6}").unwrap();
    for m in evidence_re.find_iter(original_name) {
        push("evidence_number", m.as_str(), m.start());
    }

    // 版本标签。
    let version_re = regex::Regex::new(
        r"(?i)(?:[vV]\d+(?:\.\d+)*|_r\d+|第\s*[0-9一二三四五六七八九十]+\s*版|rev\.?\s*\d+|final|draft|定稿|草稿|清洁版|修订版)",
    )
    .unwrap();
    for m in version_re.find_iter(original_name) {
        push("version_label", m.as_str(), m.start());
    }

    // 兜底一：连续数字。≥5 位一律算（长编号漏报代价太高）；
    // 3–4 位只在不可能是年份、也不是零填充序号时才算——否则每个 `2026`、`001`
    // 都会进丢失清单，用户反而看不见真正重要的那条。
    let digit_re = regex::Regex::new(r"\d{3,}").unwrap();
    for m in digit_re.find_iter(original_name) {
        let text = m.as_str();
        if text.len() <= 4 && !is_informative_short_number(text) {
            continue;
        }
        push("digit_run", text, m.start());
    }

    // 兜底二：≥2 个连续汉字的词。
    let cjk_re = regex::Regex::new(r"[\p{Han}]{2,}").unwrap();
    for m in cjk_re.find_iter(original_name) {
        push("cjk_token", m.as_str(), m.start());
    }

    // 子串去重：`证据` 是 `证据3` 的一部分，`201580010470` 是专利号的一部分。
    // 都留着会让"将丢失片段"列表变成噪音，用户反而看不见真正重要的那条。
    let snapshot = found.clone();
    found.retain(|(_, text, _)| {
        !snapshot
            .iter()
            .any(|(_, other, _)| other != text && other.contains(text))
    });
    found
}

/// 比对原名与渲染结果，报出"会丢"的片段。
///
/// **不是相似度比较**（§6.5 明令禁止）：逐个抽出的标识片段要么在渲染结果里出现，
/// 要么被报为将丢失。判定用的归一化会去掉分隔符并忽略大小写，
/// 所以 `_r2` 与 `r2`、`405` 与 `405` 不会误报；但 `405` 与 `404` 会正确报出。
fn check_information_preservation(
    fields: &NamingFields,
    filename: &str,
    directory: &str,
) -> Vec<LostFragment> {
    let Some(original) = fields.original_name.as_deref() else {
        return Vec::new();
    };
    // 渲染结果里显式带了原名 → 什么都不可能丢。
    if filename.contains(original) || directory.contains(original) {
        return Vec::new();
    }
    let haystack = normalize_for_compare(&format!("{filename}|{directory}"));
    let mut lost = Vec::new();
    for (kind, fragment, offset) in extract_fragments(original) {
        if normalize_for_compare(&fragment).is_empty() {
            continue;
        }
        if !haystack.contains(&normalize_for_compare(&fragment)) {
            lost.push(LostFragment {
                kind,
                reason: format!("原名中的「{fragment}」未进入新名；需明确确认丢失，或存入可检索别名"),
                fragment,
                offset,
            });
        }
    }
    lost
}

/// 比对用的归一化：小写、去分隔符、去空白、NFC 化（去掉组合记号）。
///
/// 这里做的 NFC 化只用于**比对**，绝不回写文件名——规范化文件名是一次改名，
/// 属于必须经用户确认的物理变更。
fn normalize_for_compare(s: &str) -> String {
    s.chars()
        .filter(|c| !is_separator(*c) && !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .filter(|c| !matches!(c, '\u{0300}'..='\u{036F}'))
        .collect()
}

/// 历史名称与登记事实的编号冲突。
///
/// 典型：文件名写 `405`，案件登记表是 `404`。**不静默纠正任何一边**：
/// 返回冲突，调用方保留原名并把冲突写进 `dossier_field_observations`。
fn detect_number_conflicts(fields: &NamingFields) -> Vec<NamingIssue> {
    let mut conflicts = Vec::new();
    let Some(original) = fields.original_name.as_deref() else {
        return conflicts;
    };
    if let Some(registered) = fields.case_no.as_deref() {
        for (_, fragment, _) in extract_fragments(original) {
            // 只在"两边都像案号、且内容不同"时判冲突：拿 405 与一个专利号比没有意义。
            if looks_like_case_number(&fragment)
                && looks_like_case_number(registered)
                && normalize_for_compare(&fragment) != normalize_for_compare(registered)
            {
                conflicts.push(NamingIssue {
                    kind: "number_conflict".to_string(),
                    severity: "error".to_string(),
                    detail: format!(
                        "原名中的案号「{fragment}」与案件登记的「{registered}」不一致；已保留原名，不静默纠正任何一边"
                    ),
                    subject: fragment.clone(),
                });
            }
        }
    }
    conflicts
}

fn looks_like_case_number(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed.contains('号') && trimmed.chars().any(|c| c.is_ascii_digit())
}

/// 3–4 位数字是否"有可能是标识"：排除年份区间与零填充序号。
///
/// `405` → 是（可能是案号/编号残余）；`2026` → 否（年份，单独有 doc_date 管）；
/// `001` → 否（序号，`{seq}` 管）。宁可漏报年份，不可漏报案号。
fn is_informative_short_number(text: &str) -> bool {
    if text.starts_with('0') {
        return false;
    }
    if let Ok(year) = text.parse::<u32>() {
        if (1900..=2100).contains(&year) {
            return false;
        }
    }
    true
}

// ── 预检 ─────────────────────────────────────────────────────────────────────

/// 单条路径分量字节长度的安全上限（ext4/APFS/NTFS 都是 255 字节）。
pub const MAX_COMPONENT_BYTES: usize = 255;
/// 完整路径长度的安全上限。Windows MAX_PATH 是 260，这里留 20 字节余量。
pub const MAX_PATH_BYTES: usize = 240;
/// Windows 保留设备名（不分大小写，忽略扩展名）。
pub const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// 文件名/目录名里的非法字符。`/` 单独处理：它在分量里非法、在路径里是分隔符。
const ILLEGAL_IN_FILENAME: [char; 7] = ['<', '>', ':', '"', '|', '?', '*'];

/// 对一组候选路径做预检。返回全部问题；`case_collision` 需要全组才能发现，
/// 所以碰撞检测在这里做而不是逐条做。
pub fn precheck(paths: &[String]) -> Vec<NamingIssue> {
    let mut issues = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();

    for path in paths {
        let full_bytes = path.len();
        if full_bytes > MAX_PATH_BYTES {
            issues.push(NamingIssue {
                kind: "path_too_long".to_string(),
                severity: "error".to_string(),
                detail: format!("完整路径 {full_bytes} 字节，超过上限 {MAX_PATH_BYTES}"),
                subject: path.clone(),
            });
        }
        for component in path.split(['/', '\\']) {
            if component.is_empty() {
                continue;
            }
            if component.len() > MAX_COMPONENT_BYTES {
                issues.push(NamingIssue {
                    kind: "component_too_long".to_string(),
                    severity: "error".to_string(),
                    detail: format!(
                        "分量 `{}` {} 字节，超过上限 {MAX_COMPONENT_BYTES}",
                        truncate_for_message(component),
                        component.len()
                    ),
                    subject: component.to_string(),
                });
            }
            if component.chars().any(|c| ILLEGAL_IN_FILENAME.contains(&c) || c == '\\') {
                let bad: Vec<char> = component
                    .chars()
                    .filter(|c| ILLEGAL_IN_FILENAME.contains(c) || *c == '\\')
                    .collect();
                issues.push(NamingIssue {
                    kind: "illegal_character".to_string(),
                    severity: "error".to_string(),
                    detail: format!("分量含目标平台非法字符 {:?}", bad),
                    subject: component.to_string(),
                });
            }
            if component.chars().any(|c| c.is_control()) {
                issues.push(NamingIssue {
                    kind: "control_character".to_string(),
                    severity: "error".to_string(),
                    detail: "分量含控制字符".to_string(),
                    subject: component.to_string(),
                });
            }
            if component.ends_with('.') || component.ends_with(' ') {
                issues.push(NamingIssue {
                    kind: "trailing_dot_or_space".to_string(),
                    severity: "error".to_string(),
                    detail: "分量以点或空格结尾；Windows 会静默剥离它，造成名实不符".to_string(),
                    subject: component.to_string(),
                });
            }
            let stem = component.split('.').next().unwrap_or(component).to_uppercase();
            if WINDOWS_RESERVED.contains(&stem.as_str()) {
                issues.push(NamingIssue {
                    kind: "windows_reserved_name".to_string(),
                    severity: "error".to_string(),
                    detail: format!("`{stem}` 是 Windows 保留设备名"),
                    subject: component.to_string(),
                });
            }
            // NFD / 全角：只报不改。规范化分量是一次改名，必须经用户确认。
            if !is_nfc_normalized(component) {
                issues.push(NamingIssue {
                    kind: "not_nfc".to_string(),
                    severity: "warning".to_string(),
                    detail: "分量疑似 NFD 或含全角/兼容字符；跨平台可能名实不符。不自动规范化——那是改名".to_string(),
                    subject: component.to_string(),
                });
            }
        }

        // 忽略大小写 + NFC 折叠后的碰撞。
        let key = normalize_for_compare(path).to_lowercase();
        if let Some((_, first)) = seen.iter().find(|(k, _)| *k == key) {
            issues.push(NamingIssue {
                kind: "case_collision".to_string(),
                severity: "error".to_string(),
                detail: format!("与 `{first}` 在忽略大小写/NFC 后碰撞；不得自动追加 `-1`"),
                subject: path.clone(),
            });
        } else {
            seen.push((key, path.clone()));
        }
    }
    issues
}

fn truncate_for_message(s: &str) -> String {
    s.chars().take(40).collect()
}

/// 是否已是 NFC。没有 unicode-normalization crate，用两个可观测特征判断：
/// 组合记号（U+0300–U+036F，拉丁 NFD 的典型形态）与全角/兼容区（U+FF00–U+FFEF、
/// U+F900–U+FAFF）。**判不出时说"疑似"**，由用户决定，绝不自动改写。
fn is_nfc_normalized(s: &str) -> bool {
    !s.chars().any(|c| {
        matches!(c, '\u{0300}'..='\u{036F}')
            || matches!(c, '\u{F900}'..='\u{FAFF}')
            || matches!(c, '\u{FF00}'..='\u{FFEF}')
    })
}

// ── DB 访问 ──────────────────────────────────────────────────────────────────

fn row_to_policy_dto(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierNamingPolicy> {
    Ok(DossierNamingPolicy {
        id: row.get("id")?,
        name: row.get("name")?,
        language: row.get("language")?,
        filename_template: row.get("filename_template")?,
        directory_template: row.get("directory_template")?,
        glossary_version: row.get("glossary_version")?,
        is_builtin: row.get::<_, i64>("is_builtin")? != 0,
    })
}

/// 全部命名策略（内置在前）。
pub fn list_naming_policies(conn: &rusqlite::Connection) -> anyhow::Result<Vec<DossierNamingPolicy>> {
    let mut statement = conn.prepare(
        "SELECT id, name, language, filename_template, directory_template, glossary_version, is_builtin
         FROM dossier_naming_policies ORDER BY is_builtin DESC, language, id",
    )?;
    let rows = statement.query_map([], row_to_policy_dto)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_naming_policy(
    conn: &rusqlite::Connection,
    policy_id: &str,
) -> anyhow::Result<DossierNamingPolicy> {
    conn.prepare(
        "SELECT id, name, language, filename_template, directory_template, glossary_version, is_builtin
         FROM dossier_naming_policies WHERE id = ?1",
    )?
    .query_row(params![policy_id], row_to_policy_dto)
    .optional()?
    .ok_or_else(|| anyhow::anyhow!("命名策略不存在: {policy_id}"))
}

/// 一条命名策略 DTO。`is_builtin` 的两套（zh / en）由迁移播种，
/// 界面可以显示模板但不提供删除入口——删掉就没人知道默认口径是什么了。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierNamingPolicy {
    pub id: String,
    pub name: String,
    pub language: String,
    pub filename_template: String,
    pub directory_template: String,
    /// 核定次数。导出批次据此证明用的是哪一版术语表。
    pub glossary_version: i64,
    pub is_builtin: bool,
}

/// 一条术语（含核定状态）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierGlossaryTerm {
    pub id: String,
    pub policy_id: String,
    pub source_term: String,
    pub target_term: String,
    pub domain: Option<String>,
    pub confirmed_by: Option<String>,
    pub confirmed_at: Option<String>,
    /// 前端据此决定能否用它：未核定的术语在渲染时被跳过
    pub confirmed: bool,
    pub notes: Option<String>,
}

fn row_to_term(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierGlossaryTerm> {
    let confirmed_by: Option<String> = row.get("confirmed_by")?;
    let confirmed_at: Option<String> = row.get("confirmed_at")?;
    Ok(DossierGlossaryTerm {
        id: row.get("id")?,
        policy_id: row.get("policy_id")?,
        source_term: row.get("source_term")?,
        target_term: row.get("target_term")?,
        domain: row.get("domain")?,
        confirmed: confirmed_by.is_some() && confirmed_at.is_some(),
        confirmed_by,
        confirmed_at,
        notes: row.get("notes")?,
    })
}

/// 术语表。`unconfirmed_only` 为 true 时只列未核定条目（界面"还有 N 条等你核定"）。
pub fn list_glossary(
    conn: &rusqlite::Connection,
    policy_id: &str,
    unconfirmed_only: bool,
) -> anyhow::Result<Vec<DossierGlossaryTerm>> {
    let filter = if unconfirmed_only {
        "AND t.confirmed_at IS NULL"
    } else {
        ""
    };
    let sql = format!(
        "SELECT id, policy_id, source_term, target_term, domain, confirmed_by, confirmed_at, notes
         FROM dossier_term_glossary t WHERE t.policy_id = ?1 {filter}
         ORDER BY t.confirmed_at IS NULL DESC, t.source_term"
    );
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(params![policy_id], row_to_term)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// **已核定**术语——渲染时唯一被采信的那一批。
pub fn load_confirmed_glossary(
    conn: &rusqlite::Connection,
    policy_id: &str,
) -> anyhow::Result<Vec<GlossaryEntry>> {
    let mut statement = conn.prepare(
        "SELECT source_term, target_term FROM dossier_term_glossary
         WHERE policy_id = ?1 AND confirmed_by IS NOT NULL AND confirmed_at IS NOT NULL
         ORDER BY source_term",
    )?;
    let rows = statement.query_map(params![policy_id], |row| {
        Ok(GlossaryEntry {
            source_term: row.get(0)?,
            target_term: row.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 新增或更新一条术语。同 `(policy_id, source_term)` 视为同一条。
///
/// 更新**不清空核定状态**：改译名是修订，不是重新提名。若要重新提名，
/// 显式调 `confirm_glossary_term` 之前先 `unconfirm`——这里不提供静默重置。
pub fn upsert_glossary_term(
    conn: &rusqlite::Connection,
    policy_id: &str,
    source_term: &str,
    target_term: &str,
    domain: Option<&str>,
    notes: Option<&str>,
) -> anyhow::Result<String> {
    let source = source_term.trim();
    let target = target_term.trim();
    if source.is_empty() || target.is_empty() {
        anyhow::bail!("原文词与译名都不能为空");
    }
    let existing: Option<String> = conn
        .prepare(
            "SELECT id FROM dossier_term_glossary WHERE policy_id = ?1 AND source_term = ?2",
        )?
        .query_row(params![policy_id, source], |row| row.get(0))
        .optional()?;
    let id = match existing {
        Some(id) => {
            conn.execute(
                "UPDATE dossier_term_glossary
                   SET target_term = ?2, domain = COALESCE(?3, domain), notes = COALESCE(?4, notes),
                       updated_at = datetime('now','localtime')
                 WHERE id = ?1",
                params![id, target, domain, notes],
            )?;
            id
        }
        None => {
            let id = db::new_id();
            conn.execute(
                "INSERT INTO dossier_term_glossary
                   (id, policy_id, source_term, target_term, domain, notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, policy_id, source, target, domain, notes],
            )?;
            id
        }
    };
    Ok(id)
}

/// 人工核定一条术语。核定即把策略的 `glossary_version` 升一级——
/// 导出批次靠这个版本证明"这批文件名是用哪一版术语渲染的"（M1.5）。
pub fn confirm_glossary_term(
    conn: &rusqlite::Connection,
    term_id: &str,
    confirmed_by: &str,
) -> anyhow::Result<DossierGlossaryTerm> {
    let who = confirmed_by.trim();
    if who.is_empty() {
        anyhow::bail!("核定人不能为空：术语必须能追溯到是谁核准的");
    }
    let policy_id: String = conn
        .prepare("SELECT policy_id FROM dossier_term_glossary WHERE id = ?1")?
        .query_row(params![term_id], |row| row.get(0))
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("术语不存在: {term_id}"))?;
    let already: bool = conn
        .prepare("SELECT confirmed_at IS NOT NULL FROM dossier_term_glossary WHERE id = ?1")?
        .query_row(params![term_id], |row| row.get(0))?;
    conn.execute(
        "UPDATE dossier_term_glossary
           SET confirmed_by = ?2, confirmed_at = datetime('now','localtime'),
               updated_at = datetime('now','localtime')
         WHERE id = ?1",
        params![term_id, who],
    )?;
    // 只有从未核定变为已核定才升版本：重复核定同一条不该让版本号空转。
    if !already {
        conn.execute(
            "UPDATE dossier_naming_policies
               SET glossary_version = glossary_version + 1, updated_at = datetime('now','localtime')
             WHERE id = ?1",
            params![policy_id],
        )?;
    }
    conn.prepare(
        "SELECT id, policy_id, source_term, target_term, domain, confirmed_by, confirmed_at, notes
         FROM dossier_term_glossary WHERE id = ?1",
    )?
    .query_row(params![term_id], row_to_term)
    .map_err(Into::into)
}

/// 取消核定（重新提名）。同样升 `glossary_version`——可采信术语集变了。
pub fn unconfirm_glossary_term(conn: &rusqlite::Connection, term_id: &str) -> anyhow::Result<()> {
    let row: Option<(String, bool)> = conn
        .prepare("SELECT policy_id, confirmed_at IS NOT NULL FROM dossier_term_glossary WHERE id = ?1")?
        .query_row(params![term_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((policy_id, was_confirmed)) = row else {
        anyhow::bail!("术语不存在: {term_id}");
    };
    conn.execute(
        "UPDATE dossier_term_glossary
           SET confirmed_by = NULL, confirmed_at = NULL, updated_at = datetime('now','localtime')
         WHERE id = ?1",
        params![term_id],
    )?;
    if was_confirmed {
        conn.execute(
            "UPDATE dossier_naming_policies
               SET glossary_version = glossary_version + 1, updated_at = datetime('now','localtime')
             WHERE id = ?1",
            params![policy_id],
        )?;
    }
    Ok(())
}

// ── 批量预览 ─────────────────────────────────────────────────────────────────

/// 一条材料的命名预览。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierNamePreview {
    pub file_id: String,
    pub file_name: String,
    pub relative_path: Option<String>,
    pub rendered: Option<RenderedName>,
    /// 渲染失败的原因（策略不存在等）。失败不影响其它条目
    pub error: Option<String>,
}

/// `preview_names` 从库里取的四个字段：原名、登记原名、相对路径、案号。
/// 只有这四个有证据——其余 token 全部留空，不推测。
type PreviewSourceRow = (String, Option<String>, Option<String>, Option<String>);

fn row_to_preview_source(row: &rusqlite::Row<'_>) -> rusqlite::Result<PreviewSourceRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

/// 从 `case_files` 读字段并渲染。**只读**：不写库、不改名、不移动。
///
/// 字段来源全部是库内已有证据：
/// - `original_name` ← `case_files.original_name` 或 `file_name` 去扩展名；
/// - `case_no` / `case_short` ← 关联 `cases` 行；
/// - 其余 token 没有对应列，一律留空（M1.2 不接 AI，不抽取）。
pub fn preview_names(
    conn: &rusqlite::Connection,
    policy_id: &str,
    file_ids: &[String],
) -> anyhow::Result<Vec<DossierNamePreview>> {
    let policy = match load_naming_policy(conn, policy_id) {
        Ok(policy) => policy,
        Err(error) => {
            // 策略不存在：每个文件都报同一条错，不要把错藏在第一条里。
            return Ok(file_ids
                .iter()
                .map(|file_id| DossierNamePreview {
                    file_id: file_id.clone(),
                    file_name: String::new(),
                    relative_path: None,
                    rendered: None,
                    error: Some(error.to_string()),
                })
                .collect());
        }
    };
    let glossary = load_confirmed_glossary(conn, policy_id)?;
    let mut out = Vec::with_capacity(file_ids.len());
    for file_id in file_ids {
        let row: Option<PreviewSourceRow> = conn
            .prepare(
                "SELECT f.file_name, f.original_name, f.relative_path, c.case_no
                 FROM case_files f LEFT JOIN cases c ON c.id = f.case_id
                 WHERE f.id = ?1 AND f.deleted_at IS NULL",
            )?
            .query_row(params![file_id], row_to_preview_source)
            .optional()?;
        let Some((file_name, original_name, relative_path, case_no)) = row else {
            out.push(DossierNamePreview {
                file_id: file_id.clone(),
                file_name: String::new(),
                relative_path: None,
                rendered: None,
                error: Some(format!("文件不存在或已删除: {file_id}")),
            });
            continue;
        };
        let stem = original_name
            .as_deref()
            .unwrap_or(&file_name)
            .rsplit_once('.')
            .map(|(stem, _)| stem.to_string())
            .unwrap_or_else(|| original_name.clone().unwrap_or_else(|| file_name.clone()));
        let ext = file_name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_string())
            .filter(|ext| !ext.is_empty());
        let fields = NamingFields {
            case_no,
            // 案件短名没有专门列，先用案号顶替；没有案号就留空（不虚构）。
            case_short: None,
            original_name: Some(stem),
            ext,
            ..Default::default()
        };
        out.push(DossierNamePreview {
            file_id: file_id.clone(),
            file_name,
            relative_path,
            rendered: Some(render(&policy, &fields, &glossary)),
            error: None,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 与 `schema::seed_dossier_naming_policies` 一致的两套内置策略：
    /// 中文案号起头、英文日期起头。测试必须用真实模板，否则测的是假策略。
    fn policy(language: &str) -> DossierNamingPolicy {
        let (filename, directory) = match language {
            "zh" => (
                "{case_no}_{doc_date}_{doc_type}_{subject}_{version}_{original_name}",
                "{case_short}/{stage}",
            ),
            _ => (
                "{doc_date}_{case_no}_{doc_type}_{subject}_{version}_{original_name}",
                "{case_short}/{stage}",
            ),
        };
        DossierNamingPolicy {
            id: format!("p-{language}"),
            name: "test".to_string(),
            language: language.to_string(),
            filename_template: filename.to_string(),
            directory_template: directory.to_string(),
            glossary_version: 0,
            is_builtin: true,
        }
    }

    fn glossary() -> Vec<GlossaryEntry> {
        vec![GlossaryEntry {
            source_term: "民事起诉状".to_string(),
            target_term: "Civil Complaint".to_string(),
        }]
    }

    #[test]
    fn renders_two_languages_from_one_material_without_touching_bytes() {
        let fields = NamingFields {
            case_no: Some("（2026）苏05民初404号".to_string()),
            case_short: Some("甲案".to_string()),
            doc_type: Some("民事起诉状".to_string()),
            stage: Some("立案".to_string()),
            subject: Some("侵权赔偿".to_string()),
            doc_date: Some("2026-04-10".to_string()),
            version: Some("V4.2".to_string()),
            original_name: Some("scan_001".to_string()),
            ext: Some("pdf".to_string()),
            ..Default::default()
        };
        let zh = render(&policy("zh"), &fields, &glossary());
        let en = render(&policy("en"), &fields, &glossary());
        assert_eq!(
            zh.filename,
            "（2026）苏05民初404号_20260410_民事起诉状_侵权赔偿_V4.2_scan_001"
        );
        assert_eq!(
            en.filename,
            "2026-04-10_（2026）苏05民初404号_Civil Complaint_侵权赔偿_V4.2_scan_001"
        );
        assert_ne!(zh.filename, en.filename, "两套策略必须给出两套名字");
        // 渲染只产字符串，不碰任何字节——这一点由"render 是纯函数"保证。
        assert!(zh.tokens_omitted.is_empty());
        assert_eq!(zh.directory, "甲案/立案");
    }

    #[test]
    fn unknown_fields_are_omitted_without_leaving_separator_residue() {
        let fields = NamingFields {
            case_no: Some("404".to_string()),
            original_name: Some("a".to_string()),
            ..Default::default()
        };
        let out = render(&policy("zh"), &fields, &[]);
        assert_eq!(out.filename, "404_a");
        // 文件名模板省略 4 个，目录模板省略 2 个（case_short / stage 也为空）。
        assert_eq!(
            out.tokens_omitted,
            vec![
                "doc_date", "doc_type", "subject", "version", "case_short", "stage"
            ]
        );
        assert!(!out.filename.contains("__"), "空 token 不得留下双分隔符");
        assert!(!out.filename.ends_with('_'));
        assert_eq!(out.directory, "", "目录模板全部为空时结果为空");
    }

    #[test]
    fn consecutive_empty_tokens_collapse_to_nothing() {
        let fields = NamingFields {
            case_no: Some("A".to_string()),
            original_name: Some("E".to_string()),
            ..Default::default()
        };
        let out = render(&policy("zh"), &fields, &[]);
        assert_eq!(out.filename, "A_E", "{:?}", out.filename);
    }

    #[test]
    fn leading_empty_token_does_not_leave_a_leading_separator() {
        let fields = NamingFields {
            doc_date: Some("2026-04-10".to_string()),
            original_name: Some("E".to_string()),
            ..Default::default()
        };
        let out = render(&policy("zh"), &fields, &[]);
        assert_eq!(out.filename, "20260410_E");
    }

    #[test]
    fn information_loss_is_reported_fragment_by_fragment() {
        // 原名含专利号与证据编号，新模板只留 {original_name} 之外的两个 token。
        let fields = NamingFields {
            case_no: Some("（2026）苏05民初404号".to_string()),
            original_name: Some("ZL201580010470.9_证据3_起诉状_v2".to_string()),
            ..Default::default()
        };
        let out = render(&policy("zh"), &fields, &[]);
        // 注意：模板里有 {original_name}，所以原名整体进入新名 → 什么都不丢。
        assert!(out.lost_fragments.is_empty());

        // 换成不带 {original_name} 的模板，片段就真的会丢。
        let mut p = policy("zh");
        p.filename_template = "{case_no}_{doc_type}".to_string();
        let out = render(&p, &fields, &[]);
        let kinds: Vec<&str> = out.lost_fragments.iter().map(|f| f.kind.as_str()).collect();
        for expected in ["patent_number", "evidence_number", "version_label", "cjk_token"] {
            assert!(kinds.contains(&expected), "{kinds:?} 缺 {expected}");
        }
        assert!(!kinds.contains(&"digit_run"), "纯数字串已被专利号覆盖，不该重复报: {kinds:?}");
        // 报出来的必须是原文片段本身，不是"新旧名不相似"这种空话。
        let fragments: Vec<&str> = out.lost_fragments.iter().map(|f| f.fragment.as_str()).collect();
        assert!(fragments.contains(&"ZL201580010470.9"), "专利号不得被截断: {fragments:?}");
        assert!(fragments.contains(&"证据3"), "{fragments:?}");
        assert!(fragments.contains(&"v2"), "{fragments:?}");
        // 每条都要带理由与偏移，界面要高亮就得有位置。
        for fragment in &out.lost_fragments {
            assert!(!fragment.reason.is_empty());
        }
    }

    #[test]
    fn separator_and_case_differences_do_not_false_positive() {
        let fields = NamingFields {
            case_no: Some("（2026）苏05民初404号".to_string()),
            // 原名里的 `_r2` 由 version token 带进新名；`405` 没有任何 token 带它。
            version: Some("r2".to_string()),
            original_name: Some("_r2_405".to_string()),
            ..Default::default()
        };
        let mut p = policy("zh");
        p.filename_template = "{case_no}_{version}".to_string();
        let out = render(&p, &fields, &[]);
        let fragments: Vec<&str> = out.lost_fragments.iter().map(|f| f.fragment.as_str()).collect();
        assert!(!fragments.contains(&"_r2"), "分隔符与大小写差异不该误报: {fragments:?}");
        assert!(!fragments.contains(&"r2"), "归一化后相同即视为已保留: {fragments:?}");
        assert!(fragments.contains(&"405"), "真的丢了就要报: {fragments:?}");
    }

    #[test]
    fn patent_numbers_are_never_truncated() {
        let fields = NamingFields {
            patent_no: Some("ZL201580010470.9".to_string()),
            original_name: Some("x".to_string()),
            ..Default::default()
        };
        let mut p = policy("zh");
        p.filename_template = "{patent_no}_{original_name}".to_string();
        let out = render(&p, &fields, &[]);
        assert_eq!(out.filename, "ZL201580010470.9_x");
        assert!(out.filename.contains("201580010470.9"), "小数点后不能被截");
    }

    #[test]
    fn no_invented_year_and_no_auto_dash_one_suffix() {
        // 没有日期的材料不得被补一个年份。
        let fields = NamingFields {
            original_name: Some("无日期材料".to_string()),
            ..Default::default()
        };
        let out = render(&policy("zh"), &fields, &[]);
        assert_eq!(out.filename, "无日期材料");
        assert!(!out.filename.chars().any(|c| c.is_ascii_digit()), "不得虚构数字");

        // 两个完全同名的候选 → 预检报碰撞，而不是给第二个改名成 -1。
        let issues = precheck(&["甲/a.pdf".to_string(), "甲/A.PDF".to_string()]);
        assert!(issues.iter().any(|i| i.kind == "case_collision"));
        let suffixed = precheck(&["甲/a.pdf".to_string(), "甲/a-1.pdf".to_string()]);
        assert!(suffixed.is_empty(), "`a-1` 与 `a` 不是碰撞，预检不得造它");
    }

    #[test]
    fn precheck_catches_length_reserved_control_and_illegal() {
        let long = "x".repeat(300);
        let mut issues = precheck(&[
            format!("甲/{long}.pdf"),
            "甲/CON.txt".to_string(),
            "甲/a\u{7}b.pdf".to_string(),
            "甲/a<b>.pdf".to_string(),
            "甲/trailing .pdf".to_string(),
            "甲/尾.".to_string(),
        ]);
        issues.sort_by(|a, b| a.kind.cmp(&b.kind));
        let kinds: Vec<&str> = issues.iter().map(|i| i.kind.as_str()).collect();
        for expected in [
            "component_too_long",
            "windows_reserved_name",
            "control_character",
            "illegal_character",
            "trailing_dot_or_space",
        ] {
            assert!(kinds.contains(&expected), "{kinds:?} 缺 {expected}");
        }
        assert!(
            issues.iter().all(|i| i.severity == "error"),
            "这几类都是硬错误，不该是 warning"
        );
    }

    #[test]
    fn path_too_long_is_reported_with_byte_count() {
        let deep = format!("{}/", "目录".repeat(60));
        let issues = precheck(&[format!("{deep}a.pdf")]);
        assert!(issues.iter().any(|i| i.kind == "path_too_long"));
    }

    #[test]
    fn nfd_and_fullwidth_are_flagged_but_never_auto_rewritten() {
        // "é" 的 NFD 形态 = e + U+0301。
        let nfd = "cafe\u{301}.pdf";
        let issues = precheck(&[nfd.to_string()]);
        let nfc_issue = issues.iter().find(|i| i.kind == "not_nfc");
        assert!(nfc_issue.is_some(), "NFD 必须被报出来");
        assert_eq!(nfc_issue.unwrap().severity, "warning");
        // 渲染结果一个字都没改。
        let fields = NamingFields {
            original_name: Some("cafe\u{301}".to_string()),
            ..Default::default()
        };
        let mut p = policy("zh");
        p.filename_template = "{original_name}.{ext}".to_string();
        let out = render(&p, &fields, &[]);
        assert_eq!(out.filename, "cafe\u{301}");
    }

    #[test]
    fn unconfirmed_terms_fall_back_to_the_original_word() {
        let fields = NamingFields {
            doc_type: Some("民事起诉状".to_string()),
            original_name: Some("a".to_string()),
            ..Default::default()
        };
        // 术语表里没有这条 → en 策略回退原词并记一条 fallback。
        let out = render(&policy("en"), &fields, &[]);
        assert_eq!(out.filename, "民事起诉状_a");
        assert_eq!(out.glossary_fallbacks, vec!["doc_type=民事起诉状".to_string()]);

        // zh 策略本就用规范词，不该记 fallback。
        let zh = render(&policy("zh"), &fields, &[]);
        assert!(zh.glossary_fallbacks.is_empty());
    }

    #[test]
    fn historical_name_conflict_is_reported_not_silently_corrected() {
        let fields = NamingFields {
            // 案件登记是 404，原名写 405。
            case_no: Some("（2026）苏05民初404号".to_string()),
            original_name: Some("（2026）苏05民初405号_起诉状".to_string()),
            ..Default::default()
        };
        let conflicts = detect_number_conflicts(&fields);
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert_eq!(conflicts[0].kind, "number_conflict");
        assert!(conflicts[0].detail.contains("405"));
        assert!(conflicts[0].detail.contains("404"));
        // 渲染链本身不纠正任何一边：原名整体进了新名。
        let out = render(&policy("zh"), &fields, &[]);
        assert!(out.filename.contains("405"), "不得把 405 悄悄改成 404");
        assert_eq!(out.number_conflicts.len(), 1);
    }

    #[test]
    fn unparseable_dates_yield_no_date_rather_than_a_guess() {
        assert_eq!(format_date("2026-04-10", "zh"), Some("20260410".to_string()));
        assert_eq!(format_date("2026-04-10", "en"), Some("2026-04-10".to_string()));
        assert_eq!(format_date("2026-4-10", "zh"), None, "月/日不足两位不猜");
        assert_eq!(format_date("", "zh"), None);
        assert_eq!(format_date("20260410", "zh"), None, "没有连字符不猜");
    }

    #[test]
    fn unknown_tokens_in_a_template_stay_literal_and_are_reported() {
        let mut p = policy("zh");
        p.filename_template = "{case_no}_{bogus}_x".to_string();
        let fields = NamingFields {
            case_no: Some("404".to_string()),
            ..Default::default()
        };
        let out = render(&p, &fields, &[]);
        assert_eq!(out.filename, "404_{bogus}_x", "未知 token 不得静默消失");
        assert!(out.issues.iter().any(|i| i.kind == "unknown_token"));
    }

    #[test]
    fn filename_template_with_a_slash_is_an_error() {
        let mut p = policy("zh");
        p.filename_template = "{case_no}/{original_name}".to_string();
        let fields = NamingFields {
            case_no: Some("404".to_string()),
            original_name: Some("a".to_string()),
            ..Default::default()
        };
        let out = render(&p, &fields, &[]);
        assert!(out.issues.iter().any(|i| i.kind == "illegal_character"));
    }
}

#[cfg(test)]
mod db_tests {
    use super::*;
    use crate::db::schema::run_migrations;

    fn conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        run_migrations(&conn, 0).unwrap();
        conn
    }

    #[test]
    fn builtin_policies_exist_after_migration_and_render() {
        let conn = conn();
        let policies = list_naming_policies(&conn).unwrap();
        assert_eq!(policies.len(), 2, "内置 zh / en 两套");
        let zh = policies.iter().find(|p| p.language == "zh").unwrap();
        assert!(zh.is_builtin);
        // 种子模板必须真的能渲染，不能是占位符。
        let fields = NamingFields {
            case_no: Some("（2026）苏05民初404号".to_string()),
            original_name: Some("a".to_string()),
            ..Default::default()
        };
        let out = render(zh, &fields, &[]);
        assert!(out.filename.contains("（2026）苏05民初404号"), "{out:?}");
    }

    #[test]
    fn only_confirmed_terms_reach_the_renderer() {
        let conn = conn();
        let id = upsert_glossary_term(
            &conn,
            "naming-builtin-zh",
            "民事起诉状",
            "Civil Complaint",
            None,
            None,
        )
        .unwrap();
        // 未核定：渲染器看不到它。
        assert!(load_confirmed_glossary(&conn, "naming-builtin-zh")
            .unwrap()
            .is_empty());
        assert_eq!(
            list_glossary(&conn, "naming-builtin-zh", true).unwrap().len(),
            1,
            "未核定条目要能被界面列出"
        );

        let version_before: i64 = conn
            .query_row(
                "SELECT glossary_version FROM dossier_naming_policies WHERE id = 'naming-builtin-zh'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let confirmed = confirm_glossary_term(&conn, &id, "张律师").unwrap();
        assert!(confirmed.confirmed);
        assert_eq!(confirmed.confirmed_by.as_deref(), Some("张律师"));

        let glossary = load_confirmed_glossary(&conn, "naming-builtin-zh").unwrap();
        assert_eq!(glossary.len(), 1);
        assert_eq!(glossary[0].target_term, "Civil Complaint");
        assert!(
            list_glossary(&conn, "naming-builtin-zh", true).unwrap().is_empty(),
            "核定后不再属于待核定队列"
        );

        // 核定必须升 glossary_version：导出批次靠它证明用的是哪一版术语。
        let version_after: i64 = conn
            .query_row(
                "SELECT glossary_version FROM dossier_naming_policies WHERE id = 'naming-builtin-zh'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version_after, version_before + 1);

        // 重复核定同一条不空转版本号。
        confirm_glossary_term(&conn, &id, "张律师").unwrap();
        let version_again: i64 = conn
            .query_row(
                "SELECT glossary_version FROM dossier_naming_policies WHERE id = 'naming-builtin-zh'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version_again, version_after);

        // 取消核定也升版本（可采信术语集变了），且条目回到未核定队列。
        unconfirm_glossary_term(&conn, &id).unwrap();
        assert!(load_confirmed_glossary(&conn, "naming-builtin-zh")
            .unwrap()
            .is_empty());
        let version_unconfirmed: i64 = conn
            .query_row(
                "SELECT glossary_version FROM dossier_naming_policies WHERE id = 'naming-builtin-zh'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version_unconfirmed, version_again + 1);
    }

    #[test]
    fn upserting_the_same_source_term_updates_in_place() {
        let conn = conn();
        let first = upsert_glossary_term(&conn, "naming-builtin-zh", "起诉状", "Complaint", None, None).unwrap();
        let second = upsert_glossary_term(&conn, "naming-builtin-zh", "起诉状", "Civil Complaint", None, None).unwrap();
        assert_eq!(first, second, "同 (policy, source_term) 应是同一条");
        let terms = list_glossary(&conn, "naming-builtin-zh", false).unwrap();
        assert_eq!(terms.len(), 1);
        assert_eq!(terms[0].target_term, "Civil Complaint");
        // 空值被拒：没有译名的术语不该进表。
        assert!(upsert_glossary_term(&conn, "naming-builtin-zh", "  ", "x", None, None).is_err());
        assert!(upsert_glossary_term(&conn, "naming-builtin-zh", "x", "  ", None, None).is_err());
    }

    #[test]
    fn confirm_requires_a_named_human() {
        let conn = conn();
        let id = upsert_glossary_term(&conn, "naming-builtin-zh", "a", "b", None, None).unwrap();
        assert!(confirm_glossary_term(&conn, &id, "   ").is_err(), "核定人不能为空");
    }

    #[test]
    fn preview_names_reads_only_existing_evidence() {
        let conn = conn();
        conn.execute(
            "INSERT INTO cases (id, case_name, client_name, case_no)
             VALUES ('c1', '甲案', '委托人', '（2026）苏05民初404号')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, category, root_id, relative_path)
             VALUES ('f1', 'c1', 'scan_001.pdf', '/nas/scan_001.pdf', 'evidence', NULL, '甲案/scan_001.pdf')",
            [],
        )
        .unwrap();

        let previews = preview_names(&conn, "naming-builtin-zh", &["f1".to_string()]).unwrap();
        assert_eq!(previews.len(), 1);
        let rendered = previews[0].rendered.as_ref().unwrap();
        // 案号来自 cases 行，原名去扩展名来自 file_name。
        assert_eq!(rendered.filename, "（2026）苏05民初404号_scan_001");
        // 没有证据的 token 全部省略，不虚构。
        assert_eq!(rendered.tokens_omitted, vec!["doc_date", "doc_type", "subject", "version", "case_short", "stage"]);

        // 不存在的文件给 error，不影响其它条目。
        let mixed = preview_names(&conn, "naming-builtin-zh", &["f1".to_string(), "nope".to_string()]).unwrap();
        assert!(mixed[0].error.is_none());
        assert!(mixed[1].error.is_some());

        // 策略不存在时每条都给同一个原因，而不是静默返回空。
        let bad = preview_names(&conn, "no-such-policy", &["f1".to_string()]).unwrap();
        assert!(bad[0].error.as_ref().unwrap().contains("命名策略不存在"));
    }
}
