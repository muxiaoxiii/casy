//! M1.7 集合级内置视图（设计文档 §12.1 的四个视图 + 四条硬规则）。
//!
//! 设计依据：设计文档 §5.4 / §12.1；实施计划 §6 M1.7。
//!
//! 为什么要有集合级视图：案卷里的冗余绝大多数发生在**集合层**——客户邮件目录整体就是
//! 工作目录的一个分发快照，日期快照目录覆盖了 98% 的工作目录，一个"汇总"目录其实是
//! 把各阶段目录抽页拼起来的。只按单文件看，这些会表现成几千条互相独立的"同字节副本"，
//! 用户既看不出结构，也不敢删（§12.1 原话）。
//!
//! 四条硬规则，逐条落到字段上：
//! 1. **高覆盖率只是候选，不等于可删除**。每行都带 `only_in_a` / `only_in_b` 的文件数与
//!    路径样例，并且**没有任何删除入口**（`deletable` 恒为 false）。
//! 2. **保护优先于覆盖**。`protected` 集合即使被 100% 覆盖也只显示为候选；
//!    任一侧受保护时 `protected` 为 true，界面据此不给删除入口。
//! 3. **同哈希实例变化与集合增减分别显示**。`only_in_a` / `only_in_b` 是集合增减
//!    （成员集变化），`content_changed_at_same_path` 是同路径换内容（成员指向的 blob 变了）。
//!    两者分成不同列，不合成一个"变化量"。
//! 4. **节选谱系要能反查原卷页**。`page_map` 直接给；映射未确认时该列显示"页码未确认"，
//!    而不是把整行藏起来。
//!
//! 成员集定义（§5.4「目录成员关系是历史事实，虚拟视图则是当前查询」）：
//! 这四个视图是**当前查询**，所以成员集按 `case_files` 的当前相对路径前缀现算，
//! 不用 `dossier_collection_items`（那是导入时的历史成员记录，且只记直接父目录）。
//! `dossier_collections` 按 `source_path` 而非根寻址（M0 既有约定），因此成员集天然是
//! "任意根下该相对路径的并集"——这与集合模型的既有语义一致。

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::db;

// ── 常量 ─────────────────────────────────────────────────────────────────────

/// 四个集合级视图的键。界面据此渲染标签，不在前端硬编码。
pub const COLLECTION_VIEWS: [&str; 4] = [
    "mirror_candidates",
    "snapshot_relations",
    "distribution_sets",
    "excerpt_lineage",
];

/// 集合间关系类型（`dossier_collection_links.type`）。
pub const COLLECTION_LINK_TYPES: [&str; 5] = ["mirror", "snapshot", "distribution", "unpacked", "summary"];

/// 集合间关系的人工裁决状态。
pub const COLLECTION_LINK_STATUSES: [&str; 3] = ["candidate", "confirmed", "rejected"];

/// 镜像候选的默认双向覆盖率阈值。
///
/// **这是一个占位默认值，不是产品结论。** 设计稿 §12.1 只说"覆盖率超阈值即入列"，
/// 没有给数字；调研报告里出现的唯一参照是"日期快照目录覆盖了 98% 的工作目录"。
/// 这个数字只决定"哪些行出现在候选列表里"，**不决定任何删除动作**（规则 1：
/// 高覆盖率永远只是候选）。真实阈值要人定，已登记在 `DOSSIER_ISSUES.md` C-12。
pub const DEFAULT_MIRROR_THRESHOLD: f64 = 0.9;

/// 单个视图最多返回多少行。集合对数是 O(n²)，不设上限会把整个界面拖死
/// （M0.6 `list_intake` 上限 5000 的同款教训）。
pub const MAX_ROWS_PER_VIEW: usize = 200;

/// 路径样例最多带几个。"仅 A 有"可能上千个，全列出来等于没列。
pub const MAX_PATH_SAMPLES: usize = 5;

// ── DTO ─────────────────────────────────────────────────────────────────────

/// 一个集合的成员快照（当前查询结果，不持久化）。
#[derive(Debug, Clone)]
struct CollectionMembers {
    id: String,
    source_path: Option<String>,
    kind: String,
    protection_policy: String,
    captured_at: Option<String>,
    /// 去重 blob 集合
    blobs: BTreeSet<String>,
    /// 相对路径 → 该路径当前指向的 blob（没有哈希就是 None）
    by_path: BTreeMap<String, Option<String>>,
}

/// 四个集合级视图的一次查询结果。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierCollectionViews {
    pub mirror_candidates: Vec<DossierMirrorCandidate>,
    pub snapshot_relations: Vec<DossierSnapshotRelation>,
    pub distribution_sets: Vec<DossierDistributionSet>,
    pub excerpt_lineage: Vec<DossierExcerptLineage>,
    /// 节选谱系为空时说明为什么（未知留空，但要说明白，不能让人以为"没有节选"）。
    pub excerpt_lineage_note: Option<String>,
    /// 本次实际使用的阈值（界面要显示"当前阈值 90%"，不能让人猜）
    pub mirror_threshold: f64,
    /// 本次实际参与比较的集合数、被上限截掉的集合数
    pub collections_considered: i64,
    pub collections_truncated: i64,
    pub notes: Vec<String>,
}

/// 集合镜像候选行（§12.1 表第一行）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierMirrorCandidate {
    pub source_collection_id: String,
    pub source_path: Option<String>,
    pub target_collection_id: String,
    pub target_path: Option<String>,
    /// 共同 blob 数
    pub common_blob_count: i64,
    /// A→B 覆盖率：共同 / |A|
    pub source_coverage: f64,
    /// B→A 覆盖率：共同 / |B|
    pub target_coverage: f64,
    /// 相对路径一致率：共同 blob 中两侧相对路径相同的比例
    pub path_consistency: f64,
    /// 名称变化率：共同 blob 中两侧文件名不同的比例
    pub name_change_rate: f64,
    /// 集合增减：仅 A 有的 blob 数 / 仅 B 有的 blob 数（规则 3 的左列）
    pub only_in_source_count: i64,
    pub only_in_target_count: i64,
    /// 同路径换内容：两侧都有同一相对路径但指向不同 blob（规则 3 的右列）
    pub content_changed_at_same_path: i64,
    /// 路径样例，让人看得出这一组到底是什么（不能只给一个计数让人猜）
    pub only_in_source_samples: Vec<String>,
    pub only_in_target_samples: Vec<String>,
    /// 任一侧受保护时为 true（规则 2）
    pub protected: bool,
    pub source_protection_policy: String,
    pub target_protection_policy: String,
    /// 恒为 false：高覆盖率只是候选，界面不得据此给删除入口（规则 1）
    pub deletable: bool,
    /// 人工裁决状态，从 `dossier_collection_links` 读；没有记录就是 candidate
    pub status: String,
}

/// 快照关系行（§12.1 表第二行）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierSnapshotRelation {
    /// 快照方（内容被包含、时间更早的那一侧）
    pub snapshot_collection_id: String,
    pub snapshot_path: Option<String>,
    /// 被覆盖方
    pub covered_collection_id: String,
    pub covered_path: Option<String>,
    /// 快照方的 `captured_at`
    pub captured_at: Option<String>,
    /// 快照方内容占被覆盖方的比例。判据要求快照方 ⊆ 被覆盖方，所以这个数
    /// 就是调研报告里"日期快照目录覆盖了 98% 的工作目录"的那个 98%——
    /// 它衡量的是"被覆盖方有多大一部分被快照说全了"，不是"快照有多全"
    /// （那个恒为 100%，说了等于没说）。
    pub coverage: f64,
    /// 被覆盖方在快照之后新增的文件（集合增减，规则 3 左列）
    pub added_in_covered: i64,
    /// 被覆盖方里同路径换了内容的文件（规则 3 右列）
    pub content_changed_at_same_path: i64,
    pub added_samples: Vec<String>,
    pub protected: bool,
    pub deletable: bool,
    pub status: String,
}

/// 分发集合行（§12.1 表第三行）：一个目录与一次外发批次的交集。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierDistributionSet {
    pub collection_id: String,
    pub collection_path: Option<String>,
    pub protection_policy: String,
    /// 外发批次（披露事件）
    pub event_id: String,
    pub event_type: String,
    pub recipient: Option<String>,
    pub recipient_kind: Option<String>,
    pub occurred_at: Option<String>,
    pub export_id: Option<String>,
    /// 批次内文件数、与该目录的交集数、交集占批次的比例
    pub event_item_count: i64,
    pub intersection_count: i64,
    pub intersection_ratio: f64,
    /// 该目录独有的部分（交集之外）——"发出去的和目录不完全一样"要说出来
    pub only_in_collection_count: i64,
    pub only_in_event_count: i64,
    pub samples: Vec<String>,
    /// 恒为 false：分发集合默认保护（§5.4），界面不得给删除入口
    pub deletable: bool,
}

/// 节选谱系行（§12.1 表第四行）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierExcerptLineage {
    pub derivation_id: String,
    pub kind: String,
    pub source_representation_id: Option<String>,
    pub derived_representation_id: Option<String>,
    /// `mapping_json` 里的 `pageMap`：派生页 → 原卷页。没有就是 None。
    pub page_map: Option<serde_json::Value>,
    /// 页码映射是否已确认。未确认时界面显示"页码未确认"，不隐藏整行（规则 4）。
    pub page_map_confirmed: bool,
    pub status: String,
    pub evidence: Option<serde_json::Value>,
}

/// 集合间关系的查询/写入参数。
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierCollectionLinkInput {
    pub source_collection_id: String,
    pub target_collection_id: String,
    #[serde(rename = "type")]
    pub link_type: String,
    pub status: String,
    /// 人写的一句话理由。留空即不接受——"确认"总要有个说法。
    pub reason: String,
}

// ── 查询 ────────────────────────────────────────────────────────────────────

/// 四个集合级视图。**纯查询**：不写库、不碰文件系统。
pub fn collection_views(
    conn: &rusqlite::Connection,
    mirror_threshold: Option<f64>,
) -> anyhow::Result<DossierCollectionViews> {
    let threshold = mirror_threshold.unwrap_or(DEFAULT_MIRROR_THRESHOLD).clamp(0.0, 1.0);
    let mut notes = Vec::new();

    let all = load_collection_members(conn)?;
    let dirs: Vec<&CollectionMembers> = all
        .iter()
        .filter(|collection| collection.kind == "directory" && !collection.blobs.is_empty())
        .collect();
    let considered = dirs.len();
    // 按成员数倒序取前 N 个：被截掉的是最小的那些集合，
    // 而"大目录被小目录镜像"才是用户真正要看的结构。
    let mut ordered: Vec<&CollectionMembers> = dirs.to_vec();
    ordered.sort_by(|a, b| b.blobs.len().cmp(&a.blobs.len()).then(a.id.cmp(&b.id)));
    let truncated = considered.saturating_sub(MAX_ROWS_PER_VIEW);
    let considered_dirs: Vec<&CollectionMembers> =
        ordered.into_iter().take(MAX_ROWS_PER_VIEW).collect();
    if truncated > 0 {
        notes.push(format!(
            "目录集合超过 {MAX_ROWS_PER_VIEW} 个，本次只比较成员数最多的 {MAX_ROWS_PER_VIEW} 个；\
             另有 {truncated} 个未参与。要看完请按根或按案件缩小范围。"
        ));
    }

    let mirror_candidates = mirror_candidates(conn, &considered_dirs, threshold);
    let snapshot_relations = snapshot_relations(conn, &considered_dirs);
    let distribution_sets = distribution_sets(conn, &considered_dirs);
    let (excerpt_lineage, excerpt_lineage_note) = excerpt_lineage(conn)?;

    Ok(DossierCollectionViews {
        mirror_candidates,
        snapshot_relations,
        distribution_sets,
        excerpt_lineage,
        excerpt_lineage_note,
        mirror_threshold: threshold,
        collections_considered: considered as i64,
        collections_truncated: truncated as i64,
        notes,
    })
}

/// 载入全部目录集合的当前成员快照。
///
/// 用 `case_files.relative_path` 前缀匹配而不是 `dossier_collection_items`：
/// 后者只记**直接父目录**且只在 manifest 导入时写，扫过的根根本没有行；
/// 而 §5.4 说成员关系是历史事实、这四个视图是当前查询——当前查询就该看当前状态。
fn load_collection_members(conn: &rusqlite::Connection) -> anyhow::Result<Vec<CollectionMembers>> {
    let mut collections = Vec::new();
    let mut statement = conn.prepare(
        "SELECT id, kind, source_path, protection_policy, captured_at
         FROM dossier_collections WHERE kind = 'directory' ORDER BY source_path, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(CollectionMembers {
            id: row.get("id")?,
            source_path: row.get("source_path")?,
            kind: row.get("kind")?,
            protection_policy: row.get("protection_policy")?,
            captured_at: row.get("captured_at")?,
            blobs: BTreeSet::new(),
            by_path: BTreeMap::new(),
        })
    })?;
    for row in rows {
        collections.push(row?);
    }

    // 一次性把文件按"所属目录集合"归位。目录集合按 source_path 寻址，
    // 所以一个文件属于它每一级祖先目录对应的集合（递归成员）。
    let mut path_statement = conn.prepare(
        "SELECT relative_path, blob_sha256 FROM case_files
         WHERE deleted_at IS NULL AND relative_path IS NOT NULL AND relative_path <> ''",
    )?;
    let files = path_statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>("relative_path")?,
                row.get::<_, Option<String>>("blob_sha256")?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // source_path → 集合下标。同 source_path 理论上只有一行（M0 约定），
    // 真有重复就都算上，不猜哪个是"真的"。
    let mut index: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (position, collection) in collections.iter().enumerate() {
        if let Some(path) = &collection.source_path {
            index.entry(path.clone()).or_default().push(position);
        }
    }
    for (relative, blob) in files {
        let mut current = relative.as_str();
        loop {
            if let Some(positions) = index.get(current) {
                // 集合内相对路径 = 去掉集合自身的前缀。**必须剥掉**：
                // "相对路径一致率"与"同路径换内容"比的是两个不同目录里的同名条目，
                // 拿全路径（`甲案/a.pdf` vs `乙案/a.pdf`）比永远不相等，
                // 于是这两列会恒为 0——那正是 §12.1 明令不要的那种假数字。
                let inner = if current.len() == relative.len() {
                    String::new()
                } else {
                    relative[current.len() + 1..].to_string()
                };
                for position in positions {
                    let collection = &mut collections[*position];
                    if let Some(blob) = &blob {
                        collection.blobs.insert(blob.clone());
                    }
                    collection.by_path.insert(inner.clone(), blob.clone());
                }
            }
            match current.rfind('/') {
                Some(cut) => current = &current[..cut],
                None => break,
            }
        }
    }
    Ok(collections)
}

/// 规则 1/2/3 的落点：镜像候选。
///
/// 候选对用 **blob 倒排索引**生成，而不是 O(n²) 全配：只有真的共享 blob 的两个集合
/// 才值得比较。11,385 项的库也不会炸。
fn mirror_candidates(
    conn: &rusqlite::Connection,
    collections: &[&CollectionMembers],
    threshold: f64,
) -> Vec<DossierMirrorCandidate> {
    let mut inverted: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (position, collection) in collections.iter().enumerate() {
        for blob in &collection.blobs {
            inverted.entry(blob.as_str()).or_default().push(position);
        }
    }
    let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    for positions in inverted.values() {
        for (i, left) in positions.iter().enumerate() {
            for right in &positions[i + 1..] {
                pairs.insert(((*left).min(*right), (*left).max(*right)));
            }
        }
    }

    let mut rows = Vec::new();
    for (left_index, right_index) in pairs {
        let a = collections[left_index];
        let b = collections[right_index];
        let common: Vec<&String> = a.blobs.intersection(&b.blobs).collect();
        if common.is_empty() {
            continue;
        }
        let source_coverage = common.len() as f64 / a.blobs.len() as f64;
        let target_coverage = common.len() as f64 / b.blobs.len() as f64;
        // 双向都过阈值才算候选：单向高覆盖率往往只是"大目录里有几份一样的"。
        if source_coverage < threshold || target_coverage < threshold {
            continue;
        }
        // 相对路径一致率 / 名称变化率按**共同 blob** 算：拿只有一侧有的文件算路径一致率没有意义。
        let mut same_path = 0usize;
        let mut same_name = 0usize;
        for blob in &common {
            let a_path = path_of_blob(a, blob);
            let b_path = path_of_blob(b, blob);
            if a_path.is_some() && a_path == b_path {
                same_path += 1;
            }
            if file_name(a_path) == file_name(b_path) {
                same_name += 1;
            }
        }
        let only_in_source: Vec<&String> = a.blobs.difference(&b.blobs).collect();
        let only_in_target: Vec<&String> = b.blobs.difference(&a.blobs).collect();
        // 同路径换内容：两侧都有这个相对路径，但指向的 blob 不同（规则 3 右列）。
        let content_changed = a
            .by_path
            .iter()
            .filter(|(path, blob)| {
                b.by_path.get(path.as_str()).map(|other| other != *blob).unwrap_or(false)
            })
            .count() as i64;
        let protected = a.protection_policy != "inherit" || b.protection_policy != "inherit";
        rows.push(DossierMirrorCandidate {
            source_collection_id: a.id.clone(),
            source_path: a.source_path.clone(),
            target_collection_id: b.id.clone(),
            target_path: b.source_path.clone(),
            common_blob_count: common.len() as i64,
            source_coverage,
            target_coverage,
            path_consistency: same_path as f64 / common.len() as f64,
            name_change_rate: 1.0 - same_name as f64 / common.len() as f64,
            only_in_source_count: only_in_source.len() as i64,
            only_in_target_count: only_in_target.len() as i64,
            content_changed_at_same_path: content_changed,
            only_in_source_samples: sample_paths(a, &only_in_source),
            only_in_target_samples: sample_paths(b, &only_in_target),
            protected,
            source_protection_policy: a.protection_policy.clone(),
            target_protection_policy: b.protection_policy.clone(),
            // 恒 false。规则 1：高覆盖率只是候选，界面不得据此给删除入口。
            deletable: false,
            status: link_status(conn, &a.id, &b.id, "mirror"),
        });
    }
    // 共同 blob 多的排前面：那才是"整体镜像"，而不是"碰巧有两份一样"。
    rows.sort_by(|left, right| {
        right
            .common_blob_count
            .cmp(&left.common_blob_count)
            .then(left.source_path.cmp(&right.source_path))
    });
    rows.truncate(MAX_ROWS_PER_VIEW);
    rows
}

/// 快照关系：一方的内容 ⊆ 另一方，且时间更早。
///
/// "时间更早"用的是 `dossier_collections.captured_at`——那是扫描/导入时记录的观察时刻，
/// 不是文书日期。没有 `captured_at` 就不判快照关系：**没有时间证据就说不准谁覆盖谁**。
fn snapshot_relations(
    conn: &rusqlite::Connection,
    collections: &[&CollectionMembers],
) -> Vec<DossierSnapshotRelation> {
    let mut rows = Vec::new();
    for (i, a) in collections.iter().enumerate() {
        for b in &collections[i + 1..] {
            let (snapshot, covered) = match earlier_of(a, b) {
                Some(pair) => pair,
                None => continue,
            };
            if !covered.blobs.is_superset(&snapshot.blobs) {
                continue;
            }
            let added_in_covered: Vec<&String> = covered.blobs.difference(&snapshot.blobs).collect();
            let content_changed = snapshot
                .by_path
                .iter()
                .filter(|(path, blob)| {
                    covered
                        .by_path
                        .get(path.as_str())
                        .map(|other| other != *blob)
                        .unwrap_or(false)
                })
                .count() as i64;
            let protected = snapshot.protection_policy != "inherit" || covered.protection_policy != "inherit";
            rows.push(DossierSnapshotRelation {
                snapshot_collection_id: snapshot.id.clone(),
                snapshot_path: snapshot.source_path.clone(),
                covered_collection_id: covered.id.clone(),
                covered_path: covered.source_path.clone(),
                captured_at: snapshot.captured_at.clone(),
                coverage: snapshot.blobs.len() as f64 / covered.blobs.len() as f64,
                added_in_covered: added_in_covered.len() as i64,
                content_changed_at_same_path: content_changed,
                added_samples: sample_paths(covered, &added_in_covered),
                protected,
                deletable: false,
                status: link_status(conn, &snapshot.id, &covered.id, "snapshot"),
            });
        }
    }
    rows.sort_by(|left, right| {
        right
            .added_in_covered
            .cmp(&left.added_in_covered)
            .then(left.snapshot_path.cmp(&right.snapshot_path))
    });
    rows.truncate(MAX_ROWS_PER_VIEW);
    rows
}

/// 分发集合：由披露事件反查它覆盖了哪些目录（§12.1「由 §12.4 提交批次反查」）。
///
/// 只认**已登记收件方**的事件：`recipient_kind` 为空的事件没说是发给谁的，
/// 拿它算分发集合就是编一个受众出来。
fn distribution_sets(
    conn: &rusqlite::Connection,
    collections: &[&CollectionMembers],
) -> Vec<DossierDistributionSet> {
    let mut statement = match conn.prepare(
        "SELECT e.id, e.type, e.recipient, e.recipient_kind, e.occurred_at, e.export_id
         FROM dossier_process_events e
         WHERE e.recipient_kind IS NOT NULL AND e.export_id IS NOT NULL
         ORDER BY COALESCE(e.occurred_at, e.created_at) DESC LIMIT 50",
    ) {
        Ok(statement) => statement,
        Err(_) => return Vec::new(),
    };
    let events = match statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<String>>(5)?,
        ))
    }) {
        Ok(rows) => rows.collect::<rusqlite::Result<Vec<_>>>().unwrap_or_default(),
        Err(_) => return Vec::new(),
    };

    let mut rows = Vec::new();
    for (event_id, event_type, recipient, recipient_kind, occurred_at, export_id) in events {
        let event_blobs: BTreeSet<String> = conn
            .prepare(
                "SELECT DISTINCT blob_sha256 FROM dossier_process_event_items
                 WHERE event_id = ?1 AND blob_sha256 IS NOT NULL",
            )
            .map(|mut statement| {
                statement
                    .query_map(params![event_id], |row| row.get::<_, String>(0))
                    .map(|rows| rows.collect::<rusqlite::Result<BTreeSet<_>>>().unwrap_or_default())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let event_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_process_event_items WHERE event_id = ?1",
                params![event_id],
                |row| row.get(0),
            )
            .unwrap_or(0);
        if event_blobs.is_empty() {
            continue;
        }
        for collection in collections {
            let intersection: Vec<&String> = collection.blobs.intersection(&event_blobs).collect();
            if intersection.is_empty() {
                continue;
            }
            let only_in_collection: Vec<&String> = collection.blobs.difference(&event_blobs).collect();
            let only_in_event: Vec<&String> = event_blobs.difference(&collection.blobs).collect();
            rows.push(DossierDistributionSet {
                collection_id: collection.id.clone(),
                collection_path: collection.source_path.clone(),
                protection_policy: collection.protection_policy.clone(),
                event_id: event_id.clone(),
                event_type: event_type.clone(),
                recipient: recipient.clone(),
                recipient_kind: recipient_kind.clone(),
                occurred_at: occurred_at.clone(),
                export_id: export_id.clone(),
                event_item_count: event_count,
                intersection_count: intersection.len() as i64,
                intersection_ratio: intersection.len() as f64 / event_blobs.len() as f64,
                only_in_collection_count: only_in_collection.len() as i64,
                only_in_event_count: only_in_event.len() as i64,
                samples: sample_paths(collection, &intersection),
                // 恒 false：分发集合默认保护（§5.4）。
                deletable: false,
            });
        }
    }
    rows.sort_by(|left, right| {
        right
            .intersection_count
            .cmp(&left.intersection_count)
            .then(left.collection_path.cmp(&right.collection_path))
    });
    rows.truncate(MAX_ROWS_PER_VIEW);
    rows
}

/// 节选谱系：`dossier_derivations.kind = 'excerpt'` 的 pageMap。
///
/// **当前必然为空，而且要说清为什么。** `dossier_representations` 不在任何已建表清单内，
/// 所以 `source_representation_id` / `derived_representation_id` 全是 NULL——没有 representation
/// 对，就没有"派生页 → 原卷页"的两端。这里返回空列表 + 一条 note，
/// 而不是返回一堆空行让人以为"查过没有节选"。
fn excerpt_lineage(conn: &rusqlite::Connection) -> anyhow::Result<(Vec<DossierExcerptLineage>, Option<String>)> {
    let mut statement = conn.prepare(
        "SELECT id, kind, source_representation_id, derived_representation_id, mapping_json,
                status, evidence_json
         FROM dossier_derivations WHERE kind = 'excerpt' ORDER BY created_at DESC LIMIT 200",
    )?;
    let rows = statement
        .query_map([], |row| {
            let mapping: Option<String> = row.get("mapping_json")?;
            let parsed = mapping.and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
            let page_map = parsed.as_ref().and_then(|value| value.get("pageMap").cloned());
            Ok(DossierExcerptLineage {
                derivation_id: row.get("id")?,
                kind: row.get("kind")?,
                source_representation_id: row.get("source_representation_id")?,
                derived_representation_id: row.get("derived_representation_id")?,
                page_map,
                // 两端 representation 齐备且 pageMap 存在才算已确认；缺一端就是"页码未确认"。
                page_map_confirmed: false,
                status: row.get("status")?,
                evidence: row
                    .get::<_, Option<String>>("evidence_json")?
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok()),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let note = if rows.is_empty() {
        Some(
            "没有任何 kind='excerpt' 的派生记录，且 `dossier_representations` 尚未建表：\
             节选的两端（派生件 / 原卷）都还没有可寻址的表示，因此本条视图暂时没有事实源。\
             这是\"未实现\"，不是\"查无节选\"。已登记在 DOSSIER_ISSUES.md C-13。"
                .to_string(),
        )
    } else {
        None
    };
    Ok((rows, note))
}

// ── 写入：集合间关系的人工裁决 ──────────────────────────────────────────────

/// 记录人对一条集合关系的裁决（candidate → confirmed / rejected）。
///
/// 只改 `dossier_collection_links.status`，**不动文件、不动集合本身**。
/// 高覆盖率只是候选，删不删要过 §7.2 的去重动作分级——这里连"删除"都不提供，
/// 只提供"这个人看过之后认为是/不是这种关系"。
pub fn set_collection_link_status(
    conn: &rusqlite::Connection,
    input: &DossierCollectionLinkInput,
    actor: Option<&str>,
) -> anyhow::Result<()> {
    if !COLLECTION_LINK_TYPES.contains(&input.link_type.as_str()) {
        anyhow::bail!(
            "未知集合关系类型 {}；仅支持 {}",
            input.link_type,
            COLLECTION_LINK_TYPES.join(" / ")
        );
    }
    if !COLLECTION_LINK_STATUSES.contains(&input.status.as_str()) {
        anyhow::bail!(
            "未知裁决状态 {}；仅支持 {}",
            input.status,
            COLLECTION_LINK_STATUSES.join(" / ")
        );
    }
    if input.reason.trim().is_empty() {
        anyhow::bail!("请写一句话理由：确认或否决一条集合关系总要有个说法");
    }
    for id in [&input.source_collection_id, &input.target_collection_id] {
        let exists: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_collections WHERE id = ?1",
                params![id],
                |row| row.get::<_, i64>(0),
            )?
            > 0;
        if !exists {
            anyhow::bail!("集合不存在: {id}");
        }
    }
    if input.source_collection_id == input.target_collection_id {
        anyhow::bail!("集合不能与自身建立关系");
    }
    let coverage = serde_json::json!({
        "decidedBy": actor,
        "decidedAt": db::now_local(),
        "reason": input.reason.trim(),
    });
    conn.execute(
        "INSERT INTO dossier_collection_links
           (source_collection_id, target_collection_id, type, coverage_json, evidence_json, status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(source_collection_id, target_collection_id, type) DO UPDATE SET
           status = excluded.status,
           evidence_json = excluded.evidence_json",
        params![
            input.source_collection_id,
            input.target_collection_id,
            input.link_type,
            coverage.to_string(),
            coverage.to_string(),
            input.status,
        ],
    )?;
    Ok(())
}

// ── 小工具 ──────────────────────────────────────────────────────────────────

/// 某个 blob 在这个集合里的相对路径（取字典序第一个：同一 blob 在集合里出现多次时
/// 选哪条都只是"样例"，但必须确定，否则两次查询给的样例不一样）。
fn path_of_blob<'a>(collection: &'a CollectionMembers, blob: &str) -> Option<&'a String> {
    collection
        .by_path
        .iter()
        .find(|(_, value)| value.as_deref() == Some(blob))
        .map(|(path, _)| path)
}

fn file_name(path: Option<&String>) -> Option<&str> {
    path.and_then(|path| path.rsplit('/').next())
}

fn sample_paths(collection: &CollectionMembers, blobs: &[&String]) -> Vec<String> {
    blobs
        .iter()
        .take(MAX_PATH_SAMPLES)
        .map(|blob| path_of_blob(collection, blob).cloned().unwrap_or_else(|| (**blob).clone()))
        .collect()
}

/// 两个集合里 `captured_at` 更早的那个是快照方。任一侧没有时间就不判——没有时间证据
/// 就说不准谁覆盖谁，硬判就是猜。
fn earlier_of<'a>(
    a: &'a CollectionMembers,
    b: &'a CollectionMembers,
) -> Option<(&'a CollectionMembers, &'a CollectionMembers)> {
    match (a.captured_at.as_deref(), b.captured_at.as_deref()) {
        (Some(left), Some(right)) if left < right => Some((a, b)),
        (Some(left), Some(right)) if right < left => Some((b, a)),
        _ => None,
    }
}

/// 读一对集合已有人工裁决；没有记录就是 `candidate`（§12.1「status 从 candidate 起」）。
fn link_status(conn: &rusqlite::Connection, source_id: &str, target_id: &str, link_type: &str) -> String {
    let forward: Option<String> = conn
        .query_row(
            "SELECT status FROM dossier_collection_links
             WHERE source_collection_id = ?1 AND target_collection_id = ?2 AND type = ?3",
            params![source_id, target_id, link_type],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let backward: Option<String> = conn
        .query_row(
            "SELECT status FROM dossier_collection_links
             WHERE source_collection_id = ?1 AND target_collection_id = ?2 AND type = ?3",
            params![target_id, source_id, link_type],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    forward.or(backward).unwrap_or_else(|| "candidate".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("casy-collections-test-{tag}-{}", db::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_root(conn: &rusqlite::Connection, id: &str, dir: &Path) {
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind, protection_policy) VALUES (?1, ?2, 'registered', 'readonly')",
            params![id, dir.display().to_string()],
        )
        .unwrap();
    }

    fn seed_file(
        conn: &rusqlite::Connection,
        root_id: &str,
        id: &str,
        relative: &str,
        bytes: &[u8],
    ) -> String {
        let dir = temp_dir("seed");
        let path = dir.join(relative.replace('/', "\u{1f}"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let (hash, size) = crate::dossier::export::sha256_of_file(&path).unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO dossier_blobs (sha256, size) VALUES (?1, ?2)",
            params![hash, size],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_files
               (id, file_name, file_path, file_size, category, root_id, relative_path,
                blob_sha256, deleted_at)
             VALUES (?1, ?2, ?3, ?4, 'other', ?5, ?6, ?7, NULL)",
            params![
                id,
                relative.rsplit('/').next().unwrap_or(relative),
                path.display().to_string(),
                size,
                root_id,
                relative,
                hash
            ],
        )
        .unwrap();
        hash
    }

    fn seed_collection(
        conn: &rusqlite::Connection,
        id: &str,
        source_path: &str,
        captured_at: Option<&str>,
        protection: &str,
    ) {
        conn.execute(
            "INSERT INTO dossier_collections
               (id, kind, source_path, captured_at, protection_policy, created_at)
             VALUES (?1, 'directory', ?2, ?3, ?4, datetime('now','localtime'))",
            params![id, source_path, captured_at, protection],
        )
        .unwrap();
    }

    /// 镜像候选：A ⊂ B 且双向都过阈值 → 入列，且带"仅 B 有"的计数与样例。
    #[test]
    fn a_directory_fully_covered_by_another_shows_up_as_a_mirror_candidate() {
        let conn = conn();
        let root = temp_dir("mirror-root");
        seed_root(&conn, "r-1", &root);
        // 甲案 有 3 个文件；甲案/邮件快照 有其中 2 个 + 自己 1 个。
        seed_file(&conn, "r-1", "f1", "甲案/a.pdf", b"a");
        seed_file(&conn, "r-1", "f2", "甲案/b.pdf", b"b");
        seed_file(&conn, "r-1", "f3", "甲案/c.pdf", b"c");
        seed_file(&conn, "r-1", "f4", "甲案/邮件快照/a.pdf", b"a");
        seed_file(&conn, "r-1", "f5", "甲案/邮件快照/b.pdf", b"b");
        seed_collection(&conn, "col-work", "甲案", Some("2026-01-01 10:00:00"), "inherit");
        seed_collection(&conn, "col-mail", "甲案/邮件快照", Some("2026-02-01 10:00:00"), "inherit");

        let views = collection_views(&conn, Some(0.5)).unwrap();
        let row = views
            .mirror_candidates
            .iter()
            .find(|row| row.target_collection_id == "col-mail" || row.source_collection_id == "col-mail")
            .unwrap_or_else(|| panic!("应有镜像候选行：{:?}", views.mirror_candidates));
        // 共同 blob = a、b 两个。
        assert_eq!(row.common_blob_count, 2);
        // 邮件快照是工作目录的子目录，所以递归成员集上它被 100% 覆盖；
        // 反向（工作目录 → 邮件快照）只有 2/3。
        assert_eq!(row.target_collection_id, "col-mail");
        assert_eq!(row.source_coverage, 2.0 / 3.0);
        assert_eq!(row.target_coverage, 1.0, "邮件快照的每个 blob 都在工作目录里");
        // 规则 1：永远只是候选。
        assert!(!row.deletable, "高覆盖率只是候选，界面不得给删除入口");
        // 规则 3：集合增减要单独给计数与样例——"仅工作目录有"是 c.pdf。
        assert_eq!(row.only_in_source_count, 1);
        assert_eq!(row.only_in_target_count, 0);
        assert!(
            row.only_in_source_samples.iter().any(|p| p.contains("c.pdf")),
            "路径样例要能让人看出这一组是什么：{:?}",
            row.only_in_source_samples
        );
        assert_eq!(row.status, "candidate", "没有人工裁决时从 candidate 起");
    }

    /// 保护优先于覆盖：任一侧受保护 → `protected = true`，且仍然不可删。
    #[test]
    fn protection_beats_coverage() {
        let conn = conn();
        let root = temp_dir("protect-root");
        seed_root(&conn, "r-1", &root);
        seed_file(&conn, "r-1", "f1", "包/a.pdf", b"a");
        seed_file(&conn, "r-1", "f2", "包/b.pdf", b"b");
        seed_file(&conn, "r-1", "f3", "工作/a.pdf", b"a");
        seed_file(&conn, "r-1", "f4", "工作/b.pdf", b"b");
        seed_collection(&conn, "col-pkg", "包", None, "readonly");
        seed_collection(&conn, "col-work", "工作", None, "inherit");
        let views = collection_views(&conn, Some(0.5)).unwrap();
        let row = views
            .mirror_candidates
            .iter()
            .find(|row| row.source_collection_id == "col-pkg" || row.target_collection_id == "col-pkg")
            .expect("应有候选行");
        assert!(row.protected, "原始提交包默认保护（§5.4）");
        assert!(!row.deletable, "受保护集合即使 100% 覆盖也不给删除入口");
    }

    /// 快照关系：一方内容 ⊆ 另一方且时间更早。
    /// 没有 `captured_at` 时不判——没有时间证据就说不准谁覆盖谁。
    #[test]
    fn an_earlier_subset_is_a_snapshot_relation_and_a_dateless_one_is_not() {
        let conn = conn();
        let root = temp_dir("snap-root");
        seed_root(&conn, "r-1", &root);
        seed_file(&conn, "r-1", "f1", "2026-01/a.pdf", b"a");
        seed_file(&conn, "r-1", "f2", "2026-01/b.pdf", b"b");
        seed_file(&conn, "r-1", "f3", "2026-02/a.pdf", b"a");
        seed_file(&conn, "r-1", "f4", "2026-02/b.pdf", b"b");
        seed_file(&conn, "r-1", "f5", "2026-02/c.pdf", b"c");
        seed_collection(&conn, "col-jan", "2026-01", Some("2026-01-31 23:00:00"), "inherit");
        seed_collection(&conn, "col-feb", "2026-02", Some("2026-02-28 23:00:00"), "inherit");

        let views = collection_views(&conn, None).unwrap();
        let row = views
            .snapshot_relations
            .iter()
            .find(|row| row.snapshot_collection_id == "col-jan")
            .unwrap_or_else(|| panic!("应有快照关系：{:?}", views.snapshot_relations));
        assert_eq!(row.covered_collection_id, "col-feb");
        assert_eq!(row.captured_at.as_deref(), Some("2026-01-31 23:00:00"));
        // 快照方 2 个 blob，被覆盖方 3 个 → 覆盖了对方的 2/3。
        // （这个数衡量"被覆盖方有多大一部分被快照说全了"，不是"快照有多全"。）
        assert_eq!(row.coverage, 2.0 / 3.0);
        assert_eq!(row.added_in_covered, 1, "2 月多了一个 c.pdf");
        assert!(!row.deletable);

        // 把快照方的 captured_at 抹掉，这条关系就不该再出现——不许猜时间。
        conn.execute(
            "UPDATE dossier_collections SET captured_at = NULL WHERE id = 'col-jan'",
            [],
        )
        .unwrap();
        let again = collection_views(&conn, None).unwrap();
        assert!(
            !again
                .snapshot_relations
                .iter()
                .any(|row| row.snapshot_collection_id == "col-jan"),
            "没有 captured_at 就不判快照关系：{:?}",
            again.snapshot_relations
        );
    }

    /// 同路径换内容与集合增减分成两列，不合成一个"变化量"（规则 3）。
    #[test]
    fn content_change_and_membership_change_are_separate_columns() {
        let conn = conn();
        let root = temp_dir("diff-root");
        seed_root(&conn, "r-1", &root);
        seed_file(&conn, "r-1", "f1", "旧/a.pdf", b"a-v1");
        seed_file(&conn, "r-1", "f2", "旧/b.pdf", b"b");
        seed_file(&conn, "r-1", "f3", "新/a.pdf", b"a-v1");
        seed_file(&conn, "r-1", "f4", "新/b.pdf", b"b-v2"); // 同路径换了内容
        seed_file(&conn, "r-1", "f5", "新/c.pdf", b"c"); // 纯新增
        seed_file(&conn, "r-1", "f6", "新/归档/b.pdf", b"b"); // 旧内容仍在，旧集合才是真子集
        seed_collection(&conn, "col-old", "旧", Some("2026-01-01 00:00:00"), "inherit");
        seed_collection(&conn, "col-new", "新", Some("2026-02-01 00:00:00"), "inherit");

        let views = collection_views(&conn, None).unwrap();
        let row = views
            .snapshot_relations
            .iter()
            .find(|row| row.snapshot_collection_id == "col-old")
            .expect("应有快照关系：旧集合内容全在新集合里");
        // 规则 3：两件事分开报，不合成一个"变化量"。
        assert_eq!(row.content_changed_at_same_path, 1, "b.pdf 换了内容（成员指向的 blob 变了）");
        // 新增/修改的 blob：换了内容的 b-v2 与纯新增的 c 各算一个（成员集视角）；
        // 它与上一行是两种口径，故意不合并。
        assert_eq!(row.added_in_covered, 2, "b-v2 与 c 都是被覆盖方多出来的 blob");
    }

    /// 分发集合由披露事件反查：收件方、时间、交集都要有。
    #[test]
    fn a_distribution_set_is_derived_from_the_disclosure_event() {
        let conn = conn();
        let root = temp_dir("dist-root");
        seed_root(&conn, "r-1", &root);
        let a = seed_file(&conn, "r-1", "f1", "工作/a.pdf", b"a");
        seed_file(&conn, "r-1", "f2", "工作/b.pdf", b"b");
        seed_collection(&conn, "col-work", "工作", None, "inherit");
        conn.execute(
            "INSERT INTO dossier_export_specs (id, name, target_path_template, disclosure_json)
             VALUES ('s-1', '中文卷', '/tmp/out', '{\"recipientKind\":\"client\"}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_exports (id, spec_id, state, manifest_json)
             VALUES ('e-1', 's-1', 'completed', '{}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_process_events
               (id, type, export_id, recipient, recipient_kind, occurred_at)
             VALUES ('p-1', 'export_client', 'e-1', '请求方甲', 'client', '2026-03-01 09:00:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_process_event_items (event_id, file_id, blob_sha256, destination)
             VALUES ('p-1', 'f1', ?1, '工作/a.pdf')",
            params![a],
        )
        .unwrap();

        let views = collection_views(&conn, None).unwrap();
        let row = views
            .distribution_sets
            .iter()
            .find(|row| row.collection_id == "col-work")
            .unwrap_or_else(|| panic!("应有分发集合行：{:?}", views.distribution_sets));
        assert_eq!(row.recipient.as_deref(), Some("请求方甲"));
        assert_eq!(row.occurred_at.as_deref(), Some("2026-03-01 09:00:00"));
        assert_eq!(row.intersection_count, 1);
        assert_eq!(row.only_in_collection_count, 1, "b.pdf 没发出去，要说出来");
        assert!(!row.deletable, "分发集合默认保护（§5.4）");
    }

    /// 没声明收件方的事件不进分发集合——不许编一个受众出来。
    #[test]
    fn an_event_without_a_recipient_kind_is_not_a_distribution_set() {
        let conn = conn();
        let root = temp_dir("dist-silent");
        seed_root(&conn, "r-1", &root);
        seed_file(&conn, "r-1", "f1", "工作/a.pdf", b"a");
        seed_collection(&conn, "col-work", "工作", None, "inherit");
        conn.execute(
            "INSERT INTO dossier_process_events (id, type, occurred_at)
             VALUES ('p-1', 'note', '2026-03-01 09:00:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dossier_process_event_items (event_id, file_id, blob_sha256, destination)
             VALUES ('p-1', 'f1', (SELECT blob_sha256 FROM case_files WHERE id = 'f1'), 'a.pdf')",
            [],
        )
        .unwrap();
        let views = collection_views(&conn, None).unwrap();
        assert!(
            views.distribution_sets.is_empty(),
            "没有收件方种类就不算分发集合：{:?}",
            views.distribution_sets
        );
    }

    /// 节选谱系暂时没有事实源，而且要**说明为什么**——不能让人以为"查无节选"。
    #[test]
    fn excerpt_lineage_is_empty_and_says_why() {
        let conn = conn();
        let views = collection_views(&conn, None).unwrap();
        assert!(views.excerpt_lineage.is_empty());
        let note = views.excerpt_lineage_note.expect("必须说明为什么空");
        assert!(note.contains("dossier_representations"), "{note}");
        assert!(note.contains("不是"), "{note}");
    }

    /// 集合关系裁决：空理由一律拒；确认/否决都落库且能读回来。
    #[test]
    fn a_collection_link_decision_needs_a_reason_and_round_trips() {
        let conn = conn();
        let root = temp_dir("link-root");
        seed_root(&conn, "r-1", &root);
        seed_collection(&conn, "col-a", "甲", None, "inherit");
        seed_collection(&conn, "col-b", "乙", None, "inherit");

        let silent = DossierCollectionLinkInput {
            source_collection_id: "col-a".to_string(),
            target_collection_id: "col-b".to_string(),
            link_type: "mirror".to_string(),
            status: "confirmed".to_string(),
            reason: "   ".to_string(),
        };
        let error = set_collection_link_status(&conn, &silent, Some("测试")).unwrap_err();
        assert!(error.to_string().contains("理由"), "{error}");

        let decided = DossierCollectionLinkInput {
            source_collection_id: "col-a".to_string(),
            target_collection_id: "col-b".to_string(),
            link_type: "mirror".to_string(),
            status: "rejected".to_string(),
            reason: "乙是另一案件的副本，不是甲的分发快照".to_string(),
        };
        set_collection_link_status(&conn, &decided, Some("测试")).unwrap();
        assert_eq!(link_status(&conn, "col-a", "col-b", "mirror"), "rejected");
        // 反方向也读得到（镜像对没有方向语义）。
        assert_eq!(link_status(&conn, "col-b", "col-a", "mirror"), "rejected");

        let bogus_type = DossierCollectionLinkInput {
            link_type: "sibling".to_string(),
            ..decided.clone()
        };
        assert!(set_collection_link_status(&conn, &bogus_type, None).is_err());
        let bogus_status = DossierCollectionLinkInput {
            status: "deleted".to_string(),
            ..decided.clone()
        };
        assert!(set_collection_link_status(&conn, &bogus_status, None).is_err());
        let self_link = DossierCollectionLinkInput {
            target_collection_id: "col-a".to_string(),
            ..decided.clone()
        };
        assert!(set_collection_link_status(&conn, &self_link, None).is_err());
    }

    /// 成员集是**当前查询**：文件改名/换内容后，视图跟着变，不留旧账。
    #[test]
    fn membership_is_the_current_query_not_a_stored_snapshot() {
        let conn = conn();
        let root = temp_dir("current-root");
        seed_root(&conn, "r-1", &root);
        seed_file(&conn, "r-1", "f1", "甲/a.pdf", b"a");
        seed_file(&conn, "r-1", "f2", "乙/a.pdf", b"a");
        seed_collection(&conn, "col-a", "甲", None, "inherit");
        seed_collection(&conn, "col-b", "乙", None, "inherit");
        // 两个集合各含同一个 blob，互为镜像。
        let views = collection_views(&conn, Some(0.5)).unwrap();
        assert_eq!(views.mirror_candidates.len(), 1);
        assert_eq!(views.mirror_candidates[0].common_blob_count, 1);
        // 把乙的那个文件删掉（deleted_at），镜像关系立刻消失。
        conn.execute("UPDATE case_files SET deleted_at = datetime('now','localtime') WHERE id = 'f2'", [])
            .unwrap();
        let again = collection_views(&conn, Some(0.5)).unwrap();
        assert!(
            again.mirror_candidates.is_empty(),
            "删掉的文件不该继续参与集合比较：{:?}",
            again.mirror_candidates
        );
    }
}
