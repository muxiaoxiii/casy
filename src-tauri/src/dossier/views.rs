//! M1.3 视图规格与投影：`dossier_saved_views` + 四种投影查询。
//!
//! 设计依据：设计文档 §3.3（`dossier_saved_views`）、§6.5；实施计划 §6 M1.3。
//!
//! 本模块的硬边界：
//! - **投影是查询，不是物理目录**。四种投影全部在 SQL 里算完，返回一棵虚拟分组树；
//!   界面内即时切换，不复制文件、不改路径、不生成第二套物理目录树
//!   （M1.3「不做」第一条：那不就是要消除的 56 GB 冗余）。
//! - **未知留空**。阶段/文书类型/日期没有证据时，分组键就是 `unknown`，
//!   界面显示"未置明"，不用 mtime、当前位置或模型常识补齐。
//! - **关联案件不合并**。同专利不同请求方的两个案件在 by_stage 下出现在**同一个视图**里，
//!   但仍是两个分组贡献者，不会被并成一个案件（追加需求 §3.1 边界 4）。
//! - 保存的视图只存查询参数与渲染偏好。`view_spec_json` 里的缓存可丢，丢了重算。

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db;

// ── 投影种类 ─────────────────────────────────────────────────────────────────

/// 四种投影（`dossier_saved_views.projection` / `dossier_export_specs.projection`）。
pub const PROJECTIONS: [&str; 4] = ["by_case", "by_stage", "by_evidence", "by_batch"];

/// 视图语言（`dossier_saved_views.language`）。
pub const VIEW_LANGUAGES: [&str; 3] = ["zh", "en", "other"];

/// 没有证据时的分组键。界面据此显示"未置明"，而不是猜一个阶段。
pub const UNKNOWN_GROUP_KEY: &str = "unknown";

// ── DTO ─────────────────────────────────────────────────────────────────────

/// 一条保存的视图（`dossier_saved_views` 全列）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierSavedView {
    pub id: String,
    pub name: String,
    pub query_json: serde_json::Value,
    pub sort_json: Option<serde_json::Value>,
    pub projection: String,
    pub language: String,
    pub naming_policy_id: Option<String>,
    /// 是否允许被导出规格直接引用。查询视图默认 false
    pub exportable: bool,
    pub view_spec_json: Option<serde_json::Value>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// 一条投影里的材料（文件实例级）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionItem {
    pub file_id: String,
    pub file_name: String,
    /// 当前相对路径（`root_id` + `relative_path` 的逻辑定位；绝对挂载路径只是根的连接属性）
    pub relative_path: Option<String>,
    pub root_id: Option<String>,
    pub root_uri: Option<String>,
    pub root_kind: Option<String>,
    pub blob_sha256: Option<String>,
    pub file_size: Option<i64>,
    /// 分组键来源：`observed`（有观察记录）/ `category`（case_files.category）/
    /// `unknown`（没有证据）。界面据此说明"这个分组是怎么来的"
    pub stage_basis: String,
    pub stage: Option<String>,
    pub doc_type: Option<String>,
    pub document_date: Option<String>,
    pub evidence_label: Option<String>,
    pub party_role: Option<String>,
    pub case_id: Option<String>,
    pub case_no: Option<String>,
    /// 案件摘要字段。只为 `ProjectionCase` / 关联案件簇服务，不参与分组。
    pub case_name: Option<String>,
    pub client_name: Option<String>,
    pub our_role: Option<String>,
    pub patent_app_no: Option<String>,
    pub patent_name: Option<String>,
    /// 归因置信度（`dossier_intake.confidence`）。没有 intake 记录就是空，
    /// 界面据此说"这条归属还没有证据"，不用 mtime/当前位置猜。
    pub intake_confidence: Option<String>,
}

/// 投影里的一个分组。`children` 支持嵌套（by_case → 阶段）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionGroup {
    pub key: String,
    pub label: String,
    /// `case` / `stage` / `evidence` / `batch` / `unassigned`
    pub group_kind: String,
    pub items: Vec<ProjectionItem>,
    pub children: Vec<ProjectionGroup>,
    /// 这个分组的贡献案件（跨案投影的关键可观测事实）
    pub cases: Vec<ProjectionCase>,
    /// 同专利关联案件簇（`patent_app_no` 相同 → 不同请求方）。只在跨案投影里填
    pub linked_patent_groups: Vec<LinkedPatentGroup>,
    pub total_bytes: i64,
}

/// 一个案件在投影里的摘要。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionCase {
    pub id: String,
    pub case_no: Option<String>,
    pub case_name: Option<String>,
    pub client_name: Option<String>,
    pub our_role: Option<String>,
    pub patent_app_no: Option<String>,
    pub patent_name: Option<String>,
    /// 该案件在该分组内贡献的材料数
    pub item_count: i64,
}

/// 同专利关联案件簇：`patent_app_no` 相同但请求方（`client_name`）不同的两个以上案件。
///
/// 这是"关联案件（同专利不同请求方）"的可观测定义：只认库里已有的两列，
/// 不引入推测性的案件关系表（`dossier_case_links` 尚不在任何已建表清单内）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkedPatentGroup {
    pub patent_app_no: String,
    pub patent_name: Option<String>,
    pub cases: Vec<ProjectionCase>,
}

/// 一次投影查询的结果。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierProjection {
    pub projection: String,
    pub language: String,
    pub naming_policy_id: Option<String>,
    pub groups: Vec<ProjectionGroup>,
    /// 未进入任何分组的材料数（没有案件归属、没有阶段、没有证据编号……）
    pub unassigned_count: i64,
    pub total_items: i64,
    /// 参与投影的去重 blob 数（逻辑材料数，不是文件实例数）
    pub distinct_blobs: i64,
    pub total_bytes: i64,
}

/// 投影查询参数。`query_json` 的强类型一侧，前端传这个结构。
///
/// 两个方向都要用：导出引擎把它序列化进 `dossier_export_specs.scope_query_json`，
/// 读回来时再反序列化。`default` 让 `..Default::default()` 的展开写法可用。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierProjectionQuery {
    pub projection: Option<String>,
    pub language: Option<String>,
    pub naming_policy_id: Option<String>,
    /// 只投影某个根下的材料
    pub root_id: Option<String>,
    /// 只投影某个案件的 material
    pub case_id: Option<String>,
    /// 只投影已裁决归属的材料（`dossier_intake.resolution IS NOT NULL`）
    pub resolved_only: Option<bool>,
    pub limit: Option<i64>,
}

// ── 查询 ─────────────────────────────────────────────────────────────────────

/// 一条材料在四种投影里共享的列。阶段/文书类型/日期都走**字段观察**优先、
/// `case_files` 既有列兜底，两者都没有就留空——不猜。
///
/// 案件侧的 5 列（case_name / client_name / our_role / patent_name / patent_app_no）
/// 只为 `ProjectionCase` 与关联案件簇服务：它们决定"同专利不同请求方"能否被看出来。
const ITEM_COLUMNS: &str = "
    f.id,
    f.file_name,
    f.relative_path,
    f.root_id,
    r.uri AS root_uri,
    r.kind AS root_kind,
    f.blob_sha256,
    f.file_size,
    f.case_id,
    c.case_no,
    c.case_name,
    c.client_name,
    c.our_role,
    c.patent_app_no,
    c.patent_name,
    f.document_date,
    f.sub_category AS doc_type,
    (
      SELECT i.confidence FROM dossier_intake i WHERE i.file_id = f.id LIMIT 1
    ) AS intake_confidence,
    ea.evidence_label,
    ea.party_role,
    (
      SELECT o.normalized_value FROM dossier_field_observations o
       WHERE o.file_id = f.id AND o.field = 'stage'
         AND o.status IN ('current','confirmed')
       ORDER BY o.status = 'confirmed' DESC, o.created_at DESC LIMIT 1
    ) AS stage_observed,
    f.category
";

/// 四种投影共用的 FROM/JOIN 骨架。
///
/// `dossier_documents` 在 M1.3 还没有与 `case_files` 的外键（v52 只扩展了 case_files），
/// 所以文书类型只能取 `case_files.sub_category`——没有就不填，不猜。
/// 等 document 关联建立，`COALESCE` 就是接入点。
const ITEM_FROM: &str = "
    FROM case_files f
    LEFT JOIN dossier_roots r ON r.id = f.root_id
    LEFT JOIN cases c ON c.id = f.case_id
    LEFT JOIN dossier_evidence_assignments ea ON ea.file_id = f.id
    WHERE f.deleted_at IS NULL
";

/// 投影入口。**纯查询**：不写库、不碰文件系统。
pub fn project(
    conn: &rusqlite::Connection,
    query: &DossierProjectionQuery,
) -> anyhow::Result<DossierProjection> {
    let projection = query
        .projection
        .clone()
        .unwrap_or_else(|| "by_case".to_string());
    if !PROJECTIONS.contains(&projection.as_str()) {
        anyhow::bail!("未知投影 {projection}；仅支持 {}", PROJECTIONS.join(" / "));
    }
    let language = query.language.clone().unwrap_or_else(|| "zh".to_string());
    if !VIEW_LANGUAGES.contains(&language.as_str()) {
        anyhow::bail!("未知视图语言 {language}；仅支持 {}", VIEW_LANGUAGES.join(" / "));
    }
    let items = load_items(conn, query)?;
    let groups = match projection.as_str() {
        "by_case" => group_by_case(&items),
        "by_stage" => group_by_stage(&items),
        "by_evidence" => group_by_evidence(&items),
        "by_batch" => group_by_batch(&items),
        _ => unreachable!("投影已在上面校验"),
    };
    let distinct_blobs = items
        .iter()
        .filter_map(|item| item.blob_sha256.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .len() as i64;
    let total_bytes = items.iter().filter_map(|item| item.file_size).sum::<i64>();
    let unassigned_count = groups
        .iter()
        .filter(|group| group.group_kind == "unassigned")
        .map(|group| group.items.len() as i64)
        .sum();
    Ok(DossierProjection {
        projection,
        language,
        naming_policy_id: query.naming_policy_id.clone(),
        total_items: items.len() as i64,
        distinct_blobs,
        total_bytes,
        unassigned_count,
        groups,
    })
}

/// 把过滤条件拼进 SQL。**只用参数绑定**，不拼接用户字符串。
fn load_items(
    conn: &rusqlite::Connection,
    query: &DossierProjectionQuery,
) -> anyhow::Result<Vec<ProjectionItem>> {
    let mut sql = format!("SELECT {ITEM_COLUMNS}{ITEM_FROM}");
    let mut conditions: Vec<String> = Vec::new();
    let mut bound: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    // `?N` 编号与 push 顺序一一对应；这里显式记数而不是让 SQL 自己编号，
    // 因为 resolved_only 分支不绑定参数，跳号会让绑定顺序错位。
    let mut index = 1usize;
    let mut push_eq = |column: &str, value: String, conditions: &mut Vec<String>, bound: &mut Vec<Box<dyn rusqlite::ToSql>>| {
        conditions.push(format!("{column} = ?{index}"));
        bound.push(Box::new(value));
        index += 1;
    };

    if let Some(root_id) = &query.root_id {
        push_eq("f.root_id", root_id.clone(), &mut conditions, &mut bound);
    }
    if let Some(case_id) = &query.case_id {
        push_eq("f.case_id", case_id.clone(), &mut conditions, &mut bound);
    }
    if query.resolved_only.unwrap_or(false) {
        conditions.push(
            "EXISTS (SELECT 1 FROM dossier_intake i WHERE i.file_id = f.id
                      AND i.resolution IS NOT NULL)"
                .to_string(),
        );
    }
    if !conditions.is_empty() {
        sql.push_str(" AND ");
        sql.push_str(&conditions.join(" AND "));
    }
    // 稳定排序：同一次查询两次调用必须给出同一棵树，否则界面切换会跳动。
    sql.push_str(" ORDER BY c.case_no IS NULL, c.case_no, f.relative_path, f.file_name, f.id");
    if let Some(limit) = query.limit {
        sql.push_str(&format!(" LIMIT {limit}"));
    }

    let mut statement = conn.prepare(&sql)?;
    let params: Vec<&dyn rusqlite::ToSql> = bound.iter().map(|value| value.as_ref()).collect();
    let rows = statement.query_map(params.as_slice(), row_to_item)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn row_to_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectionItem> {
    let stage_observed: Option<String> = row.get("stage_observed")?;
    let category: String = row.get("category")?;
    let (stage, stage_basis) = match stage_observed {
        Some(value) if !value.trim().is_empty() => (Some(value), "observed".to_string()),
        _ => (
            Some(category),
            "category".to_string(),
        ),
    };
    Ok(ProjectionItem {
        file_id: row.get("id")?,
        file_name: row.get("file_name")?,
        relative_path: row.get("relative_path")?,
        root_id: row.get("root_id")?,
        root_uri: row.get("root_uri")?,
        root_kind: row.get("root_kind")?,
        blob_sha256: row.get("blob_sha256")?,
        file_size: row.get("file_size")?,
        case_id: row.get("case_id")?,
        case_no: row.get("case_no")?,
        case_name: row.get("case_name")?,
        client_name: row.get("client_name")?,
        our_role: row.get("our_role")?,
        patent_app_no: row.get("patent_app_no")?,
        patent_name: row.get("patent_name")?,
        document_date: row.get("document_date")?,
        doc_type: row.get("doc_type")?,
        intake_confidence: row.get("intake_confidence")?,
        evidence_label: row.get("evidence_label")?,
        party_role: row.get("party_role")?,
        stage,
        stage_basis,
    })
}

// ── 四种投影 ────────────────────────────────────────────────────────────────

/// by_case：按案件分组，组内再按阶段分一层。传统目录放置的虚拟等价物。
fn group_by_case(items: &[ProjectionItem]) -> Vec<ProjectionGroup> {
    let mut order: Vec<String> = Vec::new();
    let mut buckets: std::collections::BTreeMap<String, Vec<&ProjectionItem>> =
        std::collections::BTreeMap::new();
    for item in items {
        let key = match &item.case_id {
            Some(case_id) => case_id.clone(),
            None => UNKNOWN_GROUP_KEY.to_string(),
        };
        if !buckets.contains_key(&key) {
            order.push(key.clone());
        }
        buckets.entry(key).or_default().push(item);
    }
    order
        .into_iter()
        .map(|key| {
            let members = buckets.remove(&key).unwrap_or_default();
            let unassigned = key == UNKNOWN_GROUP_KEY;
            let label = if unassigned {
                "未归属案件".to_string()
            } else {
                members
                    .iter()
                    .find_map(|item| item.case_no.clone())
                    .unwrap_or_else(|| key.clone())
            };
            let children = group_by_stage_key(&members);
            ProjectionGroup {
                total_bytes: sum_bytes(&members),
                key,
                label,
                group_kind: if unassigned { "unassigned" } else { "case" }.to_string(),
                cases: summarize_cases(&members),
                linked_patent_groups: linked_patent_groups(&summarize_cases(&members)),
                items: to_owned(&members),
                children,
            }
        })
        .collect()
}

/// by_stage：按阶段/文件类型**跨案**分组。
///
/// 关联案件（同专利不同请求方）的材料自然落进同一个阶段分组——这就是它们
/// "出现在同一视图"的含义：不合并案件，只是分组键不再是案件。
fn group_by_stage(items: &[ProjectionItem]) -> Vec<ProjectionGroup> {
    let mut order: Vec<String> = Vec::new();
    let mut buckets: std::collections::BTreeMap<String, Vec<&ProjectionItem>> =
        std::collections::BTreeMap::new();
    for item in items {
        let key = stage_key(item);
        if !buckets.contains_key(&key) {
            order.push(key.clone());
        }
        buckets.entry(key).or_default().push(item);
    }
    order
        .into_iter()
        .map(|key| {
            let members = buckets.remove(&key).unwrap_or_default();
            let unassigned = key == UNKNOWN_GROUP_KEY;
            let cases = summarize_cases(&members);
            ProjectionGroup {
                total_bytes: sum_bytes(&members),
                key: key.clone(),
                label: if unassigned {
                    "未置明阶段".to_string()
                } else {
                    key.clone()
                },
                group_kind: if unassigned { "unassigned" } else { "stage" }.to_string(),
                // 同专利关联簇在这一层最有用：一眼看出哪些请求方在同一个阶段都有材料。
                linked_patent_groups: linked_patent_groups(&cases),
                cases,
                items: to_owned(&members),
                children: Vec::new(),
            }
        })
        .collect()
}

/// by_evidence：按证据/附件编号分组。编号只在 案件 + 提交方 + 批次 作用域内有意义
/// （§3.2），所以分组键是 `案件号｜提交方｜编号`，不是裸编号。
fn group_by_evidence(items: &[ProjectionItem]) -> Vec<ProjectionGroup> {
    let mut order: Vec<(String, String)> = Vec::new();
    let mut buckets: std::collections::BTreeMap<String, Vec<&ProjectionItem>> =
        std::collections::BTreeMap::new();
    for item in items {
        let (key, label) = match &item.evidence_label {
            Some(label) if !label.trim().is_empty() => {
                let scope = item.case_no.clone().unwrap_or_else(|| "未归属案件".to_string());
                let party = item.party_role.clone().unwrap_or_else(|| "未置明提交方".to_string());
                (format!("{scope}｜{party}｜{label}"), format!("{scope}｜{party}｜{label}"))
            }
            _ => (UNKNOWN_GROUP_KEY.to_string(), "未分配证据编号".to_string()),
        };
        if !buckets.contains_key(&key) {
            order.push((key.clone(), label));
        }
        buckets.entry(key).or_default().push(item);
    }
    order
        .into_iter()
        .map(|(key, label)| {
            let members = buckets.remove(&key).unwrap_or_default();
            let unassigned = key == UNKNOWN_GROUP_KEY;
            ProjectionGroup {
                total_bytes: sum_bytes(&members),
                key,
                label,
                group_kind: if unassigned { "unassigned" } else { "evidence" }.to_string(),
                cases: summarize_cases(&members),
                linked_patent_groups: Vec::new(),
                items: to_owned(&members),
                children: Vec::new(),
            }
        })
        .collect()
}

/// by_batch：按提交批次分组。批次事实在 `dossier_evidence_assignments.process_event_id`
/// （`dossier_process_events` 要到 M1.5 才建表），所以在 M1.3 里批次键只能是
/// 事件 id 或"未登记批次"——**不拿日期硬凑批次**，那会把不同批次合成一个。
fn group_by_batch(items: &[ProjectionItem]) -> Vec<ProjectionGroup> {
    let members: Vec<&ProjectionItem> = items.iter().collect();
    vec![ProjectionGroup {
        total_bytes: sum_bytes(&members),
        // M1.5 建 `dossier_process_events` 之前，批次维度没有事实源。
        // 明确报未登记，不按日期/目录/文件名推测批次（未知留空）。
        key: UNKNOWN_GROUP_KEY.to_string(),
        label: "未登记提交批次".to_string(),
        group_kind: "unassigned".to_string(),
        cases: summarize_cases(&members),
        linked_patent_groups: Vec::new(),
        items: to_owned(&members),
        children: Vec::new(),
    }]
}

/// by_case 组内的第二层：按阶段分。与 `group_by_stage` 用同一个键函数，
/// 保证"个案里的阶段"和"汇总里的阶段"是同一套口径。
fn group_by_stage_key(members: &[&ProjectionItem]) -> Vec<ProjectionGroup> {
    let owned: Vec<ProjectionItem> = to_owned(members);
    group_by_stage(&owned)
        .into_iter()
        .map(|mut group| {
            group.total_bytes = group.items.iter().filter_map(|item| item.file_size).sum::<i64>();
            group
        })
        .collect()
}

fn stage_key(item: &ProjectionItem) -> String {
    match &item.stage {
        Some(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => UNKNOWN_GROUP_KEY.to_string(),
    }
}

fn sum_bytes(members: &[&ProjectionItem]) -> i64 {
    members.iter().filter_map(|item| item.file_size).sum::<i64>()
}

fn to_owned(members: &[&ProjectionItem]) -> Vec<ProjectionItem> {
    members.iter().map(|item| (*item).clone()).collect()
}

/// 汇总一个分组的贡献案件。同案件出现多次只算一次，`item_count` 是它的材料数。
fn summarize_cases(members: &[&ProjectionItem]) -> Vec<ProjectionCase> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    let mut rows: std::collections::BTreeMap<String, ProjectionCase> =
        std::collections::BTreeMap::new();
    for item in members {
        let Some(case_id) = item.case_id.clone() else {
            continue;
        };
        *counts.entry(case_id.clone()).or_insert(0) += 1;
        rows.entry(case_id.clone()).or_insert_with(|| ProjectionCase {
            id: case_id.clone(),
            case_no: item.case_no.clone(),
            case_name: item.case_name.clone(),
            client_name: item.client_name.clone(),
            our_role: item.our_role.clone(),
            patent_app_no: item.patent_app_no.clone(),
            patent_name: item.patent_name.clone(),
            item_count: 0,
        });
        if !order.contains(&case_id) {
            order.push(case_id);
        }
    }
    order
        .into_iter()
        .filter_map(|case_id| {
            let mut case = rows.remove(&case_id)?;
            case.item_count = counts.get(&case_id).copied().unwrap_or(0);
            Some(case)
        })
        .collect()
}

/// 同专利关联簇：`patent_app_no` 相同且请求方（`client_name`）不同的两个以上案件。
///
/// 两个案件才算一簇——同专利同请求方在库里本该是同一个案件，出现两条说明数据有重复，
/// 那也不该在这里被悄悄合并，所以阈值是 `> 1` 而不是"专利相同即成群"。
fn linked_patent_groups(cases: &[ProjectionCase]) -> Vec<LinkedPatentGroup> {
    let mut by_patent: std::collections::BTreeMap<String, Vec<ProjectionCase>> =
        std::collections::BTreeMap::new();
    for case in cases {
        if let Some(patent) = case.patent_app_no.as_ref().filter(|value| !value.trim().is_empty()) {
            by_patent.entry(patent.clone()).or_default().push(case.clone());
        }
    }
    by_patent
        .into_iter()
        .filter(|(_, members)| members.len() > 1)
        .map(|(patent, members)| LinkedPatentGroup {
            patent_app_no: patent,
            patent_name: members.iter().find_map(|case| case.patent_name.clone()),
            cases: members,
        })
        .collect()
}

// ── 保存的视图 CRUD ─────────────────────────────────────────────────────────

fn row_to_view(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierSavedView> {
    let query_raw: String = row.get("query_json")?;
    let sort_raw: Option<String> = row.get("sort_json")?;
    let spec_raw: Option<String> = row.get("view_spec_json")?;
    Ok(DossierSavedView {
        id: row.get("id")?,
        name: row.get("name")?,
        query_json: serde_json::from_str(&query_raw).unwrap_or(serde_json::json!({})),
        sort_json: sort_raw.as_deref().and_then(|raw| serde_json::from_str(raw).ok()),
        projection: row.get("projection")?,
        language: row.get("language")?,
        naming_policy_id: row.get("naming_policy_id")?,
        exportable: row.get::<_, i64>("exportable")? != 0,
        view_spec_json: spec_raw.as_deref().and_then(|raw| serde_json::from_str(raw).ok()),
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

const VIEW_COLUMNS: &str = "id, name, query_json, sort_json, projection, language, \
naming_policy_id, exportable, view_spec_json, created_at, updated_at";

pub fn list_saved_views(conn: &rusqlite::Connection) -> anyhow::Result<Vec<DossierSavedView>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {VIEW_COLUMNS} FROM dossier_saved_views ORDER BY created_at, name"
    ))?;
    let rows = statement.query_map([], row_to_view)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_saved_view(
    conn: &rusqlite::Connection,
    view_id: &str,
) -> anyhow::Result<DossierSavedView> {
    conn.prepare(&format!(
        "SELECT {VIEW_COLUMNS} FROM dossier_saved_views WHERE id = ?1"
    ))?
    .query_row(params![view_id], row_to_view)
    .optional()?
    .ok_or_else(|| anyhow::anyhow!("保存的视图不存在: {view_id}"))
}

/// 新增或更新一个保存的视图。同名即更新（`idx_dossier_saved_views_name` 唯一），
/// 不产生第二份——"保存视图"是覆盖语义，不是追加语义。
pub fn save_saved_view(
    conn: &rusqlite::Connection,
    view_id: Option<&str>,
    name: &str,
    query: &DossierProjectionQuery,
    exportable: bool,
) -> anyhow::Result<DossierSavedView> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        anyhow::bail!("视图名称不能为空");
    }
    let projection = query.projection.clone().unwrap_or_else(|| "by_case".to_string());
    if !PROJECTIONS.contains(&projection.as_str()) {
        anyhow::bail!("未知投影 {projection}；仅支持 {}", PROJECTIONS.join(" / "));
    }
    let language = query.language.clone().unwrap_or_else(|| "zh".to_string());
    if !VIEW_LANGUAGES.contains(&language.as_str()) {
        anyhow::bail!("未知视图语言 {language}；仅支持 {}", VIEW_LANGUAGES.join(" / "));
    }
    let query_json = serde_json::to_string(&serde_json::json!({
        "rootId": query.root_id,
        "caseId": query.case_id,
        "resolvedOnly": query.resolved_only.unwrap_or(false),
        "limit": query.limit,
    }))?;
    let now = db::now_local();

    if let Some(id) = view_id {
        let changed = conn.execute(
            "UPDATE dossier_saved_views SET name = ?2, query_json = ?3, projection = ?4,
               language = ?5, naming_policy_id = ?6, exportable = ?7, updated_at = ?8
             WHERE id = ?1",
            params![
                id,
                trimmed,
                query_json,
                projection,
                language,
                query.naming_policy_id,
                exportable as i64,
                now
            ],
        )?;
        if changed == 0 {
            anyhow::bail!("保存的视图不存在: {id}");
        }
        return load_saved_view(conn, id);
    }

    let id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_saved_views
           (id, name, query_json, projection, language, naming_policy_id, exportable,
            created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
         ON CONFLICT(name) DO UPDATE SET
           query_json = excluded.query_json,
           projection = excluded.projection,
           language = excluded.language,
           naming_policy_id = excluded.naming_policy_id,
           exportable = excluded.exportable,
           updated_at = excluded.updated_at",
        params![
            id,
            trimmed,
            query_json,
            projection,
            language,
            query.naming_policy_id,
            exportable as i64,
            now
        ],
    )?;
    // ON CONFLICT 走的是更新分支，拿回来的 id 是被更新那一行的。
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM dossier_saved_views WHERE name = ?1",
            params![trimmed],
            |row| row.get(0),
        )
        .optional()?;
    load_saved_view(conn, existing.as_deref().unwrap_or(&id))
}

pub fn delete_saved_view(conn: &rusqlite::Connection, view_id: &str) -> anyhow::Result<()> {
    let changed = conn.execute(
        "DELETE FROM dossier_saved_views WHERE id = ?1",
        params![view_id],
    )?;
    if changed == 0 {
        anyhow::bail!("保存的视图不存在: {view_id}");
    }
    Ok(())
}

/// 用一个保存的视图跑投影。
pub fn project_saved_view(
    conn: &rusqlite::Connection,
    view_id: &str,
) -> anyhow::Result<DossierProjection> {
    let view = load_saved_view(conn, view_id)?;
    let query: DossierProjectionQuery = serde_json::from_value(view.query_json.clone())
        .unwrap_or_else(|_| DossierProjectionQuery::default());
    let merged = DossierProjectionQuery {
        projection: Some(view.projection.clone()),
        language: Some(view.language.clone()),
        naming_policy_id: view.naming_policy_id.clone().or(query.naming_policy_id.clone()),
        ..query
    };
    project(conn, &merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    /// 造一个案件 + 若干文件。`case_no` 空 = 未归属。
    fn seed_case(conn: &rusqlite::Connection, id: &str, case_no: Option<&str>) {
        seed_case_full(conn, id, case_no, "请求方甲", None);
    }

    /// 完整版：请求方与专利申请号是"关联案件簇"的两个判定列，必须能分别造。
    #[allow(clippy::too_many_arguments)]
    fn seed_case_full(
        conn: &rusqlite::Connection,
        id: &str,
        case_no: Option<&str>,
        client_name: &str,
        patent_app_no: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO cases (id, case_name, case_no, client_name, patent_app_no, patent_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                format!("案件{id}"),
                case_no,
                client_name,
                patent_app_no,
                patent_app_no.map(|_| "某专利")
            ],
        )
        .unwrap();
    }

    fn seed_file(
        conn: &rusqlite::Connection,
        id: &str,
        case_id: Option<&str>,
        name: &str,
        category: &str,
        size: i64,
    ) {
        conn.execute(
            "INSERT INTO case_files
               (id, case_id, file_name, file_path, file_size, category, deleted_at, relative_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7)",
            params![id, case_id, name, format!("/tmp/{name}"), size, category, name],
        )
        .unwrap();
    }

    fn seed_stage(conn: &rusqlite::Connection, file_id: &str, stage: &str) {
        conn.execute(
            "INSERT INTO dossier_field_observations
               (id, file_id, field, normalized_value, source_type, status)
             VALUES (?1, ?2, 'stage', ?3, 'user', 'current')",
            params![db::new_id(), file_id, stage],
        )
        .unwrap();
    }

    #[test]
    fn by_case_groups_by_case_and_nests_stage() {
        let conn = conn();
        seed_case(&conn, "c1", Some("（2026）苏05民初404号"));
        seed_file(&conn, "f1", Some("c1"), "起诉状.pdf", "submitted", 10);
        seed_file(&conn, "f2", Some("c1"), "受理通知书.pdf", "summons", 20);
        seed_file(&conn, "f3", None, "无主文件.pdf", "other", 5);

        let out = project(&conn, &DossierProjectionQuery::default()).unwrap();
        assert_eq!(out.projection, "by_case");
        assert_eq!(out.total_items, 3);
        assert_eq!(out.distinct_blobs, 0, "合成数据没有 blob，不许编造");

        let case = out.groups.iter().find(|g| g.key == "c1").expect("应有案件分组");
        assert_eq!(case.label, "（2026）苏05民初404号");
        assert_eq!(case.items.len(), 2);
        assert_eq!(case.total_bytes, 30);
        // 组内第二层按阶段分，且用的是 case_files.category 口径。
        let stages: Vec<&str> = case.children.iter().map(|g| g.key.as_str()).collect();
        assert!(stages.contains(&"submitted"), "{stages:?}");
        assert!(stages.contains(&"summons"), "{stages:?}");

        let orphan = out.groups.iter().find(|g| g.group_kind == "unassigned").expect("未归属分组必须在");
        assert_eq!(orphan.items.len(), 1);
        assert_eq!(out.unassigned_count, 1);
    }

    #[test]
    fn by_stage_puts_linked_cases_in_the_same_view() {
        let conn = conn();
        // 同专利两个请求方：两个案件、两个请求方，by_stage 下进同一个阶段分组。
        seed_case_full(&conn, "c1", Some("404号"), "请求方甲", Some("202410000001.9"));
        seed_case_full(&conn, "c2", Some("405号"), "请求方乙", Some("202410000001.9"));
        seed_file(&conn, "f1", Some("c1"), "甲意见陈述.pdf", "submitted", 10);
        seed_file(&conn, "f2", Some("c2"), "乙意见陈述.pdf", "submitted", 10);
        seed_file(&conn, "f3", Some("c1"), "甲受理通知.pdf", "summons", 10);

        let out = project(
            &conn,
            &DossierProjectionQuery {
                projection: Some("by_stage".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let submitted = out
            .groups
            .iter()
            .find(|g| g.key == "submitted")
            .expect("submitted 阶段分组必须在");
        // 两个案件的材料在同一个分组里——这就是"出现在同一视图"。
        assert_eq!(submitted.items.len(), 2);
        assert_eq!(submitted.cases.len(), 2);
        let case_ids: Vec<&str> = submitted.cases.iter().map(|c| c.id.as_str()).collect();
        assert!(case_ids.contains(&"c1") && case_ids.contains(&"c2"), "{case_ids:?}");
        // 但案件没有被合并：汇总里仍是两条独立的案件记录。
        assert_eq!(submitted.cases.iter().filter(|c| c.id == "c1").count(), 1);
        assert_eq!(submitted.cases.iter().filter(|c| c.id == "c2").count(), 1);

        // 关联案件簇：同专利、不同请求方，一次说清。
        let cluster = submitted
            .linked_patent_groups
            .iter()
            .find(|g| g.patent_app_no == "202410000001.9")
            .expect("同专利不同请求方必须成簇");
        let clients: Vec<&str> = cluster.cases.iter().filter_map(|c| c.client_name.as_deref()).collect();
        assert!(clients.contains(&"请求方甲") && clients.contains(&"请求方乙"), "{clients:?}");
    }

    #[test]
    fn same_patent_same_client_is_not_a_linked_cluster() {
        let conn = conn();
        // 同专利同请求方：库里本该是一条案件。真出现两条也不在这里被悄悄合并。
        seed_case_full(&conn, "c1", Some("404号"), "请求方甲", Some("202410000001.9"));
        seed_file(&conn, "f1", Some("c1"), "甲意见陈述.pdf", "submitted", 10);

        let out = project(
            &conn,
            &DossierProjectionQuery {
                projection: Some("by_stage".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let submitted = out.groups.iter().find(|g| g.key == "submitted").unwrap();
        assert!(
            submitted.linked_patent_groups.is_empty(),
            "只有一个案件时不构成关联簇：{:?}",
            submitted.linked_patent_groups
        );
    }

    #[test]
    fn observed_stage_wins_over_category_and_is_marked_as_observed() {
        let conn = conn();
        seed_case(&conn, "c1", Some("404号"));
        seed_file(&conn, "f1", Some("c1"), "某文件.pdf", "other", 1);
        seed_stage(&conn, "f1", "口头审理");

        let out = project(
            &conn,
            &DossierProjectionQuery {
                projection: Some("by_stage".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let group = out.groups.iter().find(|g| g.key == "口头审理").expect("观察到的阶段必须赢");
        assert_eq!(group.items[0].stage_basis, "observed");
    }

    #[test]
    fn by_evidence_scopes_the_label_by_case_and_party() {
        let conn = conn();
        seed_case(&conn, "c1", Some("404号"));
        seed_case(&conn, "c2", Some("405号"));
        seed_file(&conn, "f1", Some("c1"), "证据3.pdf", "evidence", 1);
        seed_file(&conn, "f2", Some("c2"), "证据3.pdf", "evidence", 1);
        conn.execute(
            "INSERT INTO dossier_evidence_assignments (id, case_id, file_id, party_role, evidence_label)
             VALUES ('e1', 'c1', 'f1', 'petitioner', '证据3')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_evidence_assignments (id, case_id, file_id, party_role, evidence_label)
             VALUES ('e2', 'c2', 'f2', 'patentee', '证据3')",
            [],
        )
        .unwrap();

        let out = project(
            &conn,
            &DossierProjectionQuery {
                projection: Some("by_evidence".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        // 同一个"证据3"在两个案件里是两个分组：编号只在案件+提交方作用域内有意义。
        let keys: Vec<&str> = out.groups.iter().map(|g| g.key.as_str()).collect();
        assert!(keys.contains(&"404号｜petitioner｜证据3"), "{keys:?}");
        assert!(keys.contains(&"405号｜patentee｜证据3"), "{keys:?}");
        assert_eq!(out.unassigned_count, 0);
    }

    #[test]
    fn by_batch_reports_unregistered_instead_of_guessing_a_batch() {
        let conn = conn();
        seed_case(&conn, "c1", Some("404号"));
        seed_file(&conn, "f1", Some("c1"), "a.pdf", "submitted", 1);
        seed_file(&conn, "f2", Some("c1"), "b.pdf", "submitted", 1);

        let out = project(
            &conn,
            &DossierProjectionQuery {
                projection: Some("by_batch".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(out.groups.len(), 1);
        assert_eq!(out.groups[0].group_kind, "unassigned");
        assert_eq!(out.groups[0].items.len(), 2, "材料不能因为没批次就消失");
    }

    #[test]
    fn projection_is_a_query_no_file_is_created_or_moved() {
        let conn = conn();
        seed_case(&conn, "c1", Some("404号"));
        seed_file(&conn, "f1", Some("c1"), "a.pdf", "submitted", 1);
        let before: Vec<(String, Option<String>)> = conn
            .prepare("SELECT id, relative_path FROM case_files ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();

        for projection in PROJECTIONS {
            let out = project(
                &conn,
                &DossierProjectionQuery {
                    projection: Some(projection.to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(out.total_items, 1, "{projection} 不该改变材料数");
        }

        let after: Vec<(String, Option<String>)> = conn
            .prepare("SELECT id, relative_path FROM case_files ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(before, after, "投影不得改任何路径");
    }

    #[test]
    fn unknown_projection_and_language_are_rejected() {
        let conn = conn();
        assert!(project(
            &conn,
            &DossierProjectionQuery {
                projection: Some("by_magic".to_string()),
                ..Default::default()
            }
        )
        .is_err());
        assert!(project(
            &conn,
            &DossierProjectionQuery {
                language: Some("fr".to_string()),
                ..Default::default()
            }
        )
        .is_err());
    }

    #[test]
    fn saved_views_round_trip_and_overwrite_by_name() {
        let conn = conn();
        let query = DossierProjectionQuery {
            projection: Some("by_stage".to_string()),
            language: Some("en".to_string()),
            case_id: Some("c1".to_string()),
            ..Default::default()
        };
        let created = save_saved_view(&conn, None, "无效汇总", &query, true).unwrap();
        assert_eq!(created.projection, "by_stage");
        assert_eq!(created.language, "en");
        assert!(created.exportable);

        // 同名再存 = 覆盖，不是新增一份。
        let again = save_saved_view(&conn, None, "无效汇总", &query, false).unwrap();
        assert_eq!(again.id, created.id);
        assert!(!again.exportable);
        assert_eq!(list_saved_views(&conn).unwrap().len(), 1);

        let projected = project_saved_view(&conn, &created.id).unwrap();
        assert_eq!(projected.projection, "by_stage");
        assert_eq!(projected.language, "en");

        delete_saved_view(&conn, &created.id).unwrap();
        assert!(list_saved_views(&conn).unwrap().is_empty());
    }

    #[test]
    fn saved_view_rejects_empty_name_and_unknown_projection() {
        let conn = conn();
        assert!(save_saved_view(&conn, None, "  ", &DossierProjectionQuery::default(), false).is_err());
        assert!(save_saved_view(
            &conn,
            None,
            "坏视图",
            &DossierProjectionQuery {
                projection: Some("by_nonsense".to_string()),
                ..Default::default()
            },
            false
        )
        .is_err());
    }
}
