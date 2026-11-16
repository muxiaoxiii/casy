//! dossier 插件的 IPC 入口。
//!
//! 设计依据：设计文档 §13 IPC 与工具边界；实施计划 §13 执行纪律。
//!
//! 命名空间隔离：本文件只新增 `pub mod dossier;` 到 `commands/mod.rs`，
//! 不改任何既有命令。M0 只暴露只读命令 + 根登记；写入口统一走 Rust，
//! 且 `protected` 根与 `readonly` 策略一律拒绝（见 `dossier::roots::ensure_root_writable`）。

use crate::dossier::{
    collections, diffing, disclosure, export, intake, inventory, locking, naming, retention,
    revisions, roots, skeleton, snapshot, sync, views,
};
use crate::dossier::folder_triage;
use crate::dossier::transport;
use crate::db;
use rusqlite::{params, OptionalExtension};
use std::path::{Path, PathBuf};

use collections::{DossierCollectionLinkInput, DossierCollectionViews};
use disclosure::{DossierDisclosureEvent, DossierDisclosureQuery};
use intake::{DossierIntakeItem, DossierTriageReport};
use inventory::{DossierImportReport, DossierScanMode, DossierScanOptions, DossierScanReport};
use naming::{DossierGlossaryTerm, DossierNamePreview, DossierNamingPolicy};
use locking::{DossierAcquireLockInput, DossierLock, DossierLockPolicy, DossierLockQuery, DossierLockStatus};
use retention::{
    DossierRetentionHold, DossierRetentionPin, DossierRetentionPolicy, DossierRetentionPolicyInput,
    DestructionPlan, DestructionRunReport,
};
use revisions::{
    DossierCheckInInput, DossierInPlaceSaveInput, DossierMetadataPatch, DossierRevision,
    DossierRevisionChain, DossierRevisionQuery, DossierRevertInput,
};
use roots::{DossierRoot, DossierRootWriteAccess};
use snapshot::{ArchiveCopy, ArchiveCopyReport, SnapshotDiff, SnapshotEntry, StructureSnapshot};
use sync::{DossierSyncJob, DossierSyncPlan, DossierSyncRunReport, ObserveOptions, SyncRecoveryReport};
use views::{DossierProjection, DossierProjectionQuery, DossierSavedView};

/// 登记或更新一个存储根。
///
/// 探测能力但**不写 NAS**：不创建目录、不写探针文件、不试 `rename`。
/// 根离线（未挂载）时照样登记，`online_state='unmounted'` —— 离线不是删除。
#[tauri::command]
pub async fn register_dossier_root(
    uri: String,
    kind: String,
    protection_policy: String,
) -> Result<DossierRoot, String> {
    super::run_blocking(move || {
        db::with_conn(|conn| roots::register_root(conn, &uri, &kind, &protection_policy))
    })
    .await
}

/// 列出全部根（只读）。
#[tauri::command]
pub async fn list_dossier_roots() -> Result<Vec<DossierRoot>, String> {
    super::run_blocking(move || db::with_conn(roots::list_roots)).await
}

/// 更新根的在线状态（只改状态，不把该根下文件标记为失踪）。
#[tauri::command]
pub async fn set_dossier_root_online_state(
    root_id: String,
    online_state: String,
) -> Result<DossierRoot, String> {
    super::run_blocking(move || {
        db::with_conn(|conn| roots::set_online_state(conn, &root_id, &online_state))
    })
    .await
}

/// 写许可检查。M0 没有任何根级写命令，这个命令给 M0.6 界面提供
/// 「全程无写命令可用」的判断依据；对 `protected` / `readonly` 根返回明确错误。
#[tauri::command]
pub async fn check_dossier_root_writable(
    root_id: String,
) -> Result<DossierRootWriteAccess, String> {
    super::run_blocking(move || {
        db::with_conn(|conn| match roots::ensure_root_writable(conn, &root_id) {
            Ok(root) => Ok(DossierRootWriteAccess { root_id: root.id, allowed: true, reason: None }),
            Err(error) => Ok(DossierRootWriteAccess {
                root_id,
                allowed: false,
                reason: Some(error.to_string()),
            }),
        })
    })
    .await
}

/// M0.3：导入 `.卷宗控制/manifest.jsonl`。
///
/// Perforce `p4 flush` 模式：只更新元数据，不复制、不移动、不读取文件内容
/// （唯一例外是按比例抽检，抽检也只读少量字节）。
#[tauri::command]
pub async fn import_dossier_manifest(
    root_id: String,
    jsonl_path: String,
    after_relative_path: Option<String>,
) -> Result<DossierImportReport, String> {
    super::run_blocking(move || {
        db::with_conn(|conn| {
            inventory::import_manifest(conn, &root_id, &jsonl_path, after_relative_path)
        })
    })
    .await
}

/// M0.4：扫描一个根。`quick` 用 size+mtime+inode，`full` 重算 SHA-256。
/// 两者都不写 NAS。
#[tauri::command]
pub async fn scan_dossier_root(
    root_id: String,
    options: DossierScanOptions,
) -> Result<DossierScanReport, String> {
    super::run_blocking(move || db::with_conn(|conn| inventory::scan_root(conn, &root_id, &options)))
        .await
}

/// M0.5：待归类列表（默认视图）。`resolution` 省略时返回「尚未裁决 + 已判未归类」。
#[tauri::command]
pub async fn list_dossier_intake(
    resolution: Option<String>,
    limit: Option<i64>,
) -> Result<Vec<DossierIntakeItem>, String> {
    super::run_blocking(move || db::with_conn(|conn| intake::list_intake(conn, resolution, limit)))
        .await
}

/// M0.5：对尚未裁决的条目跑确定性规则（不调用 AI）。
#[tauri::command]
pub async fn triage_dossier_intake(
    root_id: Option<String>,
    limit: Option<i64>,
) -> Result<DossierTriageReport, String> {
    super::run_blocking(move || db::with_conn(|conn| intake::triage_intake(conn, root_id, limit)))
        .await
}

/// M0.5：用户裁决。只改逻辑归属记录，不移动文件、不改物理路径。
#[tauri::command]
pub async fn resolve_dossier_intake(
    intake_id: String,
    resolution: String,
    resolved_by: Option<String>,
    candidate_index: Option<usize>,
) -> Result<DossierIntakeItem, String> {
    super::run_blocking(move || {
        db::with_conn(|conn| {
            intake::resolve_intake(conn, &intake_id, &resolution, resolved_by, candidate_index)
        })
    })
    .await
}

/// M0.5：「先放着」。显式置回 `unclassified`，不设期限。
#[tauri::command]
pub async fn defer_dossier_intake(intake_id: String) -> Result<DossierIntakeItem, String> {
    super::run_blocking(move || db::with_conn(|conn| intake::defer_intake(conn, &intake_id))).await
}

/// M0.6：资料库内置视图的条目集合（只读）。
///
/// 五个 M0 视图：待归类 / 未登记 / 哈希不一致 / 根离线 / 待恢复操作。
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierLibraryView {
    pub key: String,
    pub label: String,
    pub description: String,
    pub items: Vec<serde_json::Value>,
    pub total: i64,
}

/// M0.6：资料库首页所需的只读概览。
#[tauri::command]
pub async fn get_dossier_library() -> Result<Vec<DossierLibraryView>, String> {
    super::run_blocking(move || db::with_conn(build_library_views)).await
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap_or(0)
}

fn build_library_views(conn: &rusqlite::Connection) -> anyhow::Result<Vec<DossierLibraryView>> {
    let intake_items = intake::list_intake(conn, None, Some(200))?;
    let mut views = Vec::new();

    views.push(DossierLibraryView {
        key: "intake".to_string(),
        label: "待归类".to_string(),
        description: "新发现、尚未裁决归属的文件。默认且永远合法，不设期限。".to_string(),
        total: count(
            conn,
            "SELECT COUNT(*) FROM dossier_intake i JOIN case_files f ON f.id = i.file_id
             WHERE f.deleted_at IS NULL AND (i.resolution IS NULL OR i.resolution = 'unclassified')",
        ),
        items: intake_items
            .into_iter()
            .map(|item| serde_json::to_value(item).unwrap_or(serde_json::Value::Null))
            .collect(),
    });

    // 未登记：在磁盘上被观察到但还没有 blob 指针（尚未算过哈希）。
    let unregistered: Vec<serde_json::Value> = conn
        .prepare(
            "SELECT id, file_name, relative_path, root_id, path_state, file_size
             FROM case_files WHERE deleted_at IS NULL AND blob_sha256 IS NULL
             ORDER BY created_at DESC LIMIT 200",
        )?
        .query_map([], |row| {
            Ok(serde_json::json!({
                "fileId": row.get::<_, String>(0)?,
                "fileName": row.get::<_, String>(1)?,
                "relativePath": row.get::<_, Option<String>>(2)?,
                "rootId": row.get::<_, Option<String>>(3)?,
                "pathState": row.get::<_, String>(4)?,
                "fileSize": row.get::<_, Option<i64>>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    views.push(DossierLibraryView {
        key: "unregistered".to_string(),
        label: "未登记".to_string(),
        description: "已观察到但还没有内容身份（未算哈希）的文件实例。".to_string(),
        total: count(
            conn,
            "SELECT COUNT(*) FROM case_files WHERE deleted_at IS NULL AND blob_sha256 IS NULL",
        ),
        items: unregistered,
    });

    // 哈希不一致：抽检或全量扫描发现 manifest/库内哈希与实测不符。
    let mismatched: Vec<serde_json::Value> = conn
        .prepare(
            "SELECT id, file_name, relative_path, root_id, blob_sha256, scan_checked_at
             FROM case_files WHERE deleted_at IS NULL AND path_state = 'hash_mismatch'
             ORDER BY scan_checked_at DESC LIMIT 200",
        )?
        .query_map([], |row| {
            Ok(serde_json::json!({
                "fileId": row.get::<_, String>(0)?,
                "fileName": row.get::<_, String>(1)?,
                "relativePath": row.get::<_, Option<String>>(2)?,
                "rootId": row.get::<_, Option<String>>(3)?,
                "blobSha256": row.get::<_, Option<String>>(4)?,
                "checkedAt": row.get::<_, Option<String>>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    views.push(DossierLibraryView {
        key: "hash_mismatch".to_string(),
        label: "哈希不一致".to_string(),
        description: "实测哈希与既有记录不符。保留双方证据，不静默采用任何一方。".to_string(),
        total: count(
            conn,
            "SELECT COUNT(*) FROM case_files WHERE deleted_at IS NULL AND path_state = 'hash_mismatch'",
        ),
        items: mismatched,
    });

    // 根离线：根记录本身不可达，其下文件仍可只读检索。
    let offline_roots: Vec<serde_json::Value> = conn
        .prepare(
            "SELECT id, uri, kind, online_state, last_seen_at FROM dossier_roots
             WHERE online_state IN ('offline','unmounted','degraded')
             ORDER BY updated_at DESC",
        )?
        .query_map([], |row| {
            Ok(serde_json::json!({
                "rootId": row.get::<_, String>(0)?,
                "uri": row.get::<_, String>(1)?,
                "kind": row.get::<_, String>(2)?,
                "onlineState": row.get::<_, String>(3)?,
                "lastSeenAt": row.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    views.push(DossierLibraryView {
        key: "roots_offline".to_string(),
        label: "根离线".to_string(),
        description: "根当前不可达。离线不是删除：索引仍可用于只读检索。".to_string(),
        total: offline_roots.len() as i64,
        items: offline_roots,
    });

    // 待恢复操作：内容变化与移动候选提案。
    let pending: Vec<serde_json::Value> = conn
        .prepare(
            "SELECT id, kind, target_id, payload_json, created_at FROM dossier_proposals
             WHERE status = 'pending' ORDER BY created_at DESC LIMIT 200",
        )?
        .query_map([], |row| {
            Ok(serde_json::json!({
                "proposalId": row.get::<_, String>(0)?,
                "kind": row.get::<_, String>(1)?,
                "targetId": row.get::<_, Option<String>>(2)?,
                "payload": row.get::<_, Option<String>>(3)?
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok()),
                "createdAt": row.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    views.push(DossierLibraryView {
        key: "pending_recovery".to_string(),
        label: "待恢复操作".to_string(),
        description: "待处理的提案：内容变化、移动候选。M0 只生成候选，不自动执行。".to_string(),
        total: count(conn, "SELECT COUNT(*) FROM dossier_proposals WHERE status = 'pending'"),
        items: pending,
    });

    Ok(views)
}

/// M0.6：材料详情 —— 全部位置、同字节实例、字段观察。
#[tauri::command]
pub async fn get_dossier_file_detail(file_id: String) -> Result<serde_json::Value, String> {
    super::run_blocking(move || db::with_conn(|conn| build_file_detail(conn, &file_id))).await
}

fn build_file_detail(conn: &rusqlite::Connection, file_id: &str) -> anyhow::Result<serde_json::Value> {
    let file = conn
        .query_row(
            "SELECT id, file_name, file_path, file_size, file_type, root_id, relative_path,
               blob_sha256, original_name, original_path, path_state, management_mode,
               scan_size, scan_mtime_ms, scan_inode, scan_checked_at, created_at
             FROM case_files WHERE id = ?1 AND deleted_at IS NULL",
            params![file_id],
            |row| {
                Ok(serde_json::json!({
                    "fileId": row.get::<_, String>(0)?,
                    "fileName": row.get::<_, String>(1)?,
                    "filePath": row.get::<_, String>(2)?,
                    "fileSize": row.get::<_, Option<i64>>(3)?,
                    "fileType": row.get::<_, Option<String>>(4)?,
                    "rootId": row.get::<_, Option<String>>(5)?,
                    "relativePath": row.get::<_, Option<String>>(6)?,
                    "blobSha256": row.get::<_, Option<String>>(7)?,
                    "originalName": row.get::<_, Option<String>>(8)?,
                    "originalPath": row.get::<_, Option<String>>(9)?,
                    "pathState": row.get::<_, String>(10)?,
                    "managementMode": row.get::<_, Option<String>>(11)?,
                    "scan": {
                        "size": row.get::<_, Option<i64>>(12)?,
                        "mtimeMs": row.get::<_, Option<i64>>(13)?,
                        "inode": row.get::<_, Option<i64>>(14)?,
                        "checkedAt": row.get::<_, Option<String>>(15)?,
                    },
                    "createdAt": row.get::<_, Option<String>>(16)?,
                }))
            },
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("文件实例不存在或已删除: {file_id}"))?;

    // 同字节实例：SHA-256 只证明字节相同，不证明同一材料或可删除。
    let same_blob = conn
        .query_row(
            "SELECT blob_sha256 FROM case_files WHERE id = ?1",
            params![file_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    let instances: Vec<serde_json::Value> = match same_blob.as_deref() {
        Some(blob) => conn
            .prepare(
                "SELECT id, root_id, relative_path, file_path, path_state FROM case_files
                 WHERE blob_sha256 = ?1 AND deleted_at IS NULL ORDER BY relative_path",
            )?
            .query_map(params![blob], |row| {
                Ok(serde_json::json!({
                    "fileId": row.get::<_, String>(0)?,
                    "rootId": row.get::<_, Option<String>>(1)?,
                    "relativePath": row.get::<_, Option<String>>(2)?,
                    "filePath": row.get::<_, String>(3)?,
                    "pathState": row.get::<_, String>(4)?,
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        None => Vec::new(),
    };

    // 字段观察：含冲突。三项冲突都保留并显示，不合并成一个"事实"。
    let observations: Vec<serde_json::Value> = conn
        .prepare(
            "SELECT id, field, raw_value, normalized_value, source_type, source_locator,
               extractor, status, created_at
             FROM dossier_field_observations WHERE file_id = ?1
             ORDER BY field ASC, created_at ASC",
        )?
        .query_map(params![file_id], |row| {
            Ok(serde_json::json!({
                "observationId": row.get::<_, String>(0)?,
                "field": row.get::<_, String>(1)?,
                "rawValue": row.get::<_, Option<String>>(2)?,
                "normalizedValue": row.get::<_, Option<String>>(3)?,
                "sourceType": row.get::<_, String>(4)?,
                "sourceLocator": row.get::<_, Option<String>>(5)?,
                "extractor": row.get::<_, Option<String>>(6)?,
                "status": row.get::<_, String>(7)?,
                "createdAt": row.get::<_, Option<String>>(8)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // 证据编号分配：编号是分配关系，不是文件固有属性。
    let evidence: Vec<serde_json::Value> = conn
        .prepare(
            "SELECT id, case_id, party_role, evidence_label, document_id, created_at
             FROM dossier_evidence_assignments WHERE file_id = ?1 ORDER BY created_at",
        )?
        .query_map(params![file_id], |row| {
            Ok(serde_json::json!({
                "assignmentId": row.get::<_, String>(0)?,
                "caseId": row.get::<_, Option<String>>(1)?,
                "partyRole": row.get::<_, Option<String>>(2)?,
                "evidenceLabel": row.get::<_, Option<String>>(3)?,
                "documentId": row.get::<_, Option<String>>(4)?,
                "createdAt": row.get::<_, Option<String>>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let collections: Vec<serde_json::Value> = conn
        .prepare(
            "SELECT c.id, c.kind, c.source_path, i.entry_path, i.role
             FROM dossier_collection_items i
             JOIN dossier_collections c ON c.id = i.collection_id
             WHERE i.file_id = ?1 ORDER BY c.source_path",
        )?
        .query_map(params![file_id], |row| {
            Ok(serde_json::json!({
                "collectionId": row.get::<_, String>(0)?,
                "kind": row.get::<_, String>(1)?,
                "sourcePath": row.get::<_, Option<String>>(2)?,
                "entryPath": row.get::<_, Option<String>>(3)?,
                "role": row.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(serde_json::json!({
        "file": file,
        "instances": instances,
        "observations": observations,
        "evidenceAssignments": evidence,
        "collections": collections,
    }))
}

/// M0.6：集合视图 —— 按 `dossier_collections` 展示，含 blob 集合指纹与覆盖率基础数据。
#[tauri::command]
pub async fn list_dossier_collections() -> Result<Vec<serde_json::Value>, String> {
    super::run_blocking(move || db::with_conn(list_collections)).await
}

fn list_collections(conn: &rusqlite::Connection) -> anyhow::Result<Vec<serde_json::Value>> {
    let mut statement = conn.prepare(
        "SELECT c.id, c.kind, c.source_path, c.parent_id, c.protection_policy,
           c.view_spec_json, c.captured_at,
           (SELECT COUNT(*) FROM dossier_collection_items i WHERE i.collection_id = c.id) AS members,
           (SELECT COUNT(DISTINCT i.blob_sha256) FROM dossier_collection_items i
             WHERE i.collection_id = c.id AND i.blob_sha256 IS NOT NULL) AS distinct_blobs
         FROM dossier_collections c ORDER BY c.source_path, c.id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(serde_json::json!({
            "collectionId": row.get::<_, String>(0)?,
            "kind": row.get::<_, String>(1)?,
            "sourcePath": row.get::<_, Option<String>>(2)?,
            "parentId": row.get::<_, Option<String>>(3)?,
            "protectionPolicy": row.get::<_, String>(4)?,
            "viewSpec": row.get::<_, Option<String>>(5)?
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok()),
            "capturedAt": row.get::<_, Option<String>>(6)?,
            "memberCount": row.get::<_, i64>(7)?,
            "distinctBlobCount": row.get::<_, i64>(8)?,
        }))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// M0.6：集合间关系候选（mirror/snapshot/distribution/unpacked/summary）。
/// 高覆盖率只是候选，不等于可删除（§5.4）。
#[tauri::command]
pub async fn list_dossier_collection_links() -> Result<Vec<serde_json::Value>, String> {
    super::run_blocking(move || db::with_conn(list_collection_links)).await
}

fn list_collection_links(conn: &rusqlite::Connection) -> anyhow::Result<Vec<serde_json::Value>> {
    let mut statement = conn.prepare(
        "SELECT l.source_collection_id, s.source_path, l.target_collection_id, t.source_path,
           l.type, l.coverage_json, l.evidence_json, l.status
         FROM dossier_collection_links l
         JOIN dossier_collections s ON s.id = l.source_collection_id
         JOIN dossier_collections t ON t.id = l.target_collection_id
         ORDER BY l.type, s.source_path",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(serde_json::json!({
            "sourceCollectionId": row.get::<_, String>(0)?,
            "sourcePath": row.get::<_, Option<String>>(1)?,
            "targetCollectionId": row.get::<_, String>(2)?,
            "targetPath": row.get::<_, Option<String>>(3)?,
            "type": row.get::<_, String>(4)?,
            "coverage": row.get::<_, Option<String>>(5)?
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok()),
            "evidence": row.get::<_, Option<String>>(6)?
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok()),
            "status": row.get::<_, String>(7)?,
        }))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 扫描模式枚举的可用取值（前端下拉用，避免硬编码字符串漂移）。
#[tauri::command]
pub async fn list_dossier_scan_modes() -> Result<Vec<String>, String> {
    Ok(vec![
        serde_json::to_value(DossierScanMode::Quick)
            .ok()
            .and_then(|value| value.as_str().map(String::from))
            .unwrap_or_else(|| "quick".to_string()),
        serde_json::to_value(DossierScanMode::Full)
            .ok()
            .and_then(|value| value.as_str().map(String::from))
            .unwrap_or_else(|| "full".to_string()),
    ])
}

// ── M1.2 命名策略与术语表 ────────────────────────────────────────────────────
//
// 这一组命令只做三件事：读策略、读/写术语表、渲染预览。
// **没有任何一条改文件名、移动文件或写文件系统**——渲染结果只是提案，
// 物理执行要走 M1.4 的 `dossier_operations` 状态机（铁律 2 写入口唯一）。

/// 全部命名策略（内置在前）。
#[tauri::command]
pub async fn list_dossier_naming_policies() -> Result<Vec<DossierNamingPolicy>, String> {
    super::run_blocking(move || db::with_conn(naming::list_naming_policies)).await
}

/// 术语表。`unconfirmed_only` 为 true 时只列未核定条目。
#[tauri::command]
pub async fn list_dossier_glossary(
    policy_id: String,
    unconfirmed_only: Option<bool>,
) -> Result<Vec<DossierGlossaryTerm>, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| naming::list_glossary(conn, &policy_id, unconfirmed_only.unwrap_or(false)))
    })
    .await
}

/// 新增或更新一条术语（不触碰核定状态）。
#[tauri::command]
pub async fn upsert_dossier_glossary_term(
    policy_id: String,
    source_term: String,
    target_term: String,
    domain: Option<String>,
    notes: Option<String>,
) -> Result<String, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            naming::upsert_glossary_term(
                conn,
                &policy_id,
                &source_term,
                &target_term,
                domain.as_deref(),
                notes.as_deref(),
            )
        })
    })
    .await
}

/// 人工核定一条术语。核定即升 `glossary_version`。
#[tauri::command]
pub async fn confirm_dossier_glossary_term(
    term_id: String,
    confirmed_by: String,
) -> Result<DossierGlossaryTerm, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| naming::confirm_glossary_term(conn, &term_id, &confirmed_by))
    })
    .await
}

/// 取消核定（重新提名）。
#[tauri::command]
pub async fn unconfirm_dossier_glossary_term(term_id: String) -> Result<(), String> {
    super::run_blocking(move || db::with_conn(move |conn| naming::unconfirm_glossary_term(conn, &term_id)))
        .await
}

/// 命名预览：按策略渲染一批文件的新名，并带回全部警告。
///
/// **只读**。不改名、不移动、不写库；渲染用的字段全部来自库内已有证据，
/// 没有证据的 token 一律省略（M1.2 不接 AI，不抽取）。
#[tauri::command]
pub async fn preview_dossier_names(
    policy_id: String,
    file_ids: Vec<String>,
) -> Result<Vec<DossierNamePreview>, String> {
    super::run_blocking(move || db::with_conn(move |conn| naming::preview_names(conn, &policy_id, &file_ids)))
        .await
}

// ── M1.3 视图规格与投影 ──────────────────────────────────────────────────────

/// 跑一次投影。**纯查询**：不写库、不碰文件系统、不生成第二套物理目录树。
#[tauri::command]
pub async fn project_dossier(
    query: DossierProjectionQuery,
) -> Result<DossierProjection, String> {
    super::run_blocking(move || db::with_conn(move |conn| views::project(conn, &query))).await
}

/// 保存的视图列表。
#[tauri::command]
pub async fn list_dossier_saved_views() -> Result<Vec<DossierSavedView>, String> {
    super::run_blocking(move || db::with_conn(views::list_saved_views)).await
}

/// 保存（新建或按 id 更新）一个视图。同名即覆盖，不产生第二份。
#[tauri::command]
pub async fn save_dossier_saved_view(
    view_id: Option<String>,
    name: String,
    query: DossierProjectionQuery,
    exportable: bool,
) -> Result<DossierSavedView, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| views::save_saved_view(conn, view_id.as_deref(), &name, &query, exportable))
    })
    .await
}

/// 删除一个保存的视图。
#[tauri::command]
pub async fn delete_dossier_saved_view(view_id: String) -> Result<(), String> {
    super::run_blocking(move || db::with_conn(move |conn| views::delete_saved_view(conn, &view_id))).await
}

/// 用一个保存的视图跑投影。
#[tauri::command]
pub async fn project_dossier_saved_view(view_id: String) -> Result<DossierProjection, String> {
    super::run_blocking(move || db::with_conn(move |conn| views::project_saved_view(conn, &view_id))).await
}

// ── M1.4 导出引擎 ────────────────────────────────────────────────────────────

/// 导出维度清单：输出格式、附加生成物、排除规则、状态机。
/// 界面据此渲染，不在前端硬编码中文标签。
#[tauri::command]
pub async fn list_dossier_export_dimensions() -> Result<serde_json::Value, String> {
    Ok(export::export_dimensions())
}

/// 导出规格列表。
#[tauri::command]
pub async fn list_dossier_export_specs() -> Result<Vec<export::DossierExportSpec>, String> {
    super::run_blocking(move || db::with_conn(export::list_export_specs)).await
}

/// 保存导出规格。**校验全过才落库**：未支持的输出格式、非 `fail` 的冲突策略、
/// 空目标位置都会在这里被拒，不会等到写了一半文件才炸。
#[tauri::command]
pub async fn save_dossier_export_spec(
    spec_id: Option<String>,
    input: export::DossierExportSpecInput,
) -> Result<export::DossierExportSpec, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| export::save_export_spec(conn, spec_id.as_deref(), &input))
    })
    .await
}

/// 删除导出规格。已有导出批次的规格不许删——manifest 是披露历史凭据。
#[tauri::command]
pub async fn delete_dossier_export_spec(spec_id: String) -> Result<(), String> {
    super::run_blocking(move || db::with_conn(move |conn| export::delete_export_spec(conn, &spec_id))).await
}

/// 计划一次导出：解析选择集、渲染目标路径、算 blob 集合指纹。
/// 只写库，不碰文件系统。
#[tauri::command]
pub async fn plan_dossier_export(
    spec_id: String,
    actor: Option<String>,
) -> Result<export::DossierExportPlan, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| export::plan_export(conn, &spec_id, actor.as_deref()))
    })
    .await
}

/// 驱动一次导出，走完 §11 状态机。中途中断后重跑会从当前阶段接着走。
#[tauri::command]
pub async fn run_dossier_export(export_id: String) -> Result<export::DossierExportRun, String> {
    super::run_blocking(move || db::with_conn(move |conn| export::run_export(conn, &export_id))).await
}

/// 导出批次列表。
#[tauri::command]
pub async fn list_dossier_exports(spec_id: Option<String>) -> Result<Vec<export::DossierExport>, String> {
    super::run_blocking(move || db::with_conn(move |conn| export::list_exports(conn, spec_id.as_deref()))).await
}

/// 覆盖证明（只读回写入那一刻的事实，不重算）。
#[tauri::command]
pub async fn get_dossier_export_coverage(export_id: String) -> Result<export::DossierExportCoverage, String> {
    super::run_blocking(move || db::with_conn(move |conn| export::export_coverage(conn, &export_id))).await
}

/// 恢复协议：对所有未完成批次决定续跑还是回滚。
///
/// **不自动调用**。前端在启动时展示"有 N 个导出未完成"，由人决定跑不跑。
#[tauri::command]
pub async fn recover_dossier_exports() -> Result<Vec<export::DossierExportRecovery>, String> {
    super::run_blocking(move || db::with_conn(export::recover_pending_exports)).await
}

/// 回滚一次导出：只删本批自己写的文件与本批建出来的空目录。
#[tauri::command]
pub async fn rollback_dossier_export(export_id: String) -> Result<usize, String> {
    super::run_blocking(move || db::with_conn(move |conn| export::rollback_export(conn, &export_id))).await
}

// ── M1.5 披露事件（导出即披露） ──────────────────────────────────────────────

/// 披露历史：什么时间把哪些文件的哪些版本发给了谁。
///
/// **纯查询**：不写库、不碰文件系统。manifest 永久保留（v56 触发器保证），
/// 所以这条历史在任何保留策略下都查得到。
#[tauri::command]
pub async fn list_dossier_disclosure_events(
    query: DossierDisclosureQuery,
) -> Result<Vec<DossierDisclosureEvent>, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| disclosure::list_disclosure_events(conn, &query))
    })
    .await
}

/// 一条披露事件的详情（含逐项：哪个文件的哪个版本，在导出物里的哪个位置）。
#[tauri::command]
pub async fn get_dossier_disclosure_event(event_id: String) -> Result<DossierDisclosureEvent, String> {
    super::run_blocking(move || db::with_conn(move |conn| disclosure::load_disclosure_event(conn, &event_id)))
        .await
}

/// 某个文件实例发出过哪些版本、发给过谁。
#[tauri::command]
pub async fn list_dossier_disclosures_for_file(
    file_id: String,
) -> Result<Vec<DossierDisclosureEvent>, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| disclosure::list_disclosures_for_file(conn, &file_id))
    })
    .await
}

/// 披露事件类型与收件方种类的可用取值（界面下拉用，不硬编码字符串）。
#[tauri::command]
pub async fn list_dossier_disclosure_dimensions() -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "eventTypes": disclosure::PROCESS_EVENT_TYPES,
        "recipientKinds": disclosure::RECIPIENT_KINDS,
    }))
}

// ── M1.7 集合级内置视图（设计文档 §12.1 的四个视图） ──────────────────────────

/// 四个集合级视图：集合镜像候选 / 快照关系 / 分发集合 / 节选谱系。
///
/// **纯查询**。四条硬规则全部落在返回字段上：高覆盖率只是候选（`deletable` 恒 false）、
/// 保护优先于覆盖（`protected`）、集合增减与同路径换内容分列、页码未确认不隐藏整行。
#[tauri::command]
pub async fn get_dossier_collection_views(
    mirror_threshold: Option<f64>,
) -> Result<DossierCollectionViews, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| collections::collection_views(conn, mirror_threshold))
    })
    .await
}

/// 记录人对一条集合关系的裁决（candidate → confirmed / rejected）。
///
/// **不提供删除入口**：高覆盖率只是候选，删不删要过 §7.2 的去重动作分级（M2）。
/// 这里只记"这个人看过之后认为是/不是这种关系"，以及他的理由。
#[tauri::command]
pub async fn set_dossier_collection_link_status(
    input: DossierCollectionLinkInput,
    actor: Option<String>,
) -> Result<(), String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| collections::set_collection_link_status(conn, &input, actor.as_deref()))
    })
    .await
}

// ── M2.2 / M2.3 版本与定稿保护 ───────────────────────────────────────────────

/// 版本链查询。默认只给当前链（不含被取代的旧版）。
///
/// **纯查询**：不写库、不碰文件系统，也不给任何删除入口。
#[tauri::command]
pub async fn list_dossier_revisions(
    query: DossierRevisionQuery,
) -> Result<Vec<DossierRevision>, String> {
    super::run_blocking(move || db::with_conn(move |conn| revisions::list_revisions(conn, &query)))
        .await
}

/// 一条版本的详情。
#[tauri::command]
pub async fn get_dossier_revision(revision_id: String) -> Result<DossierRevision, String> {
    super::run_blocking(move || db::with_conn(move |conn| revisions::load_revision(conn, &revision_id)))
        .await
}

/// 某个文件实例的当前版本。NULL = 还没有任何版本。
#[tauri::command]
pub async fn get_dossier_head_revision(file_id: String) -> Result<Option<DossierRevision>, String> {
    super::run_blocking(move || db::with_conn(move |conn| revisions::head_revision(conn, &file_id)))
        .await
}

/// 某个文件实例的全部回滚事件。**这个列表不会因为再次回滚而变小。**
#[tauri::command]
pub async fn list_dossier_reverts(file_id: String) -> Result<Vec<DossierRevision>, String> {
    super::run_blocking(move || db::with_conn(move |conn| revisions::list_reverts(conn, &file_id))).await
}

/// 版本链完整性报告。`dangling_pointers` / `cyclic_pointers` 都必须为空。
#[tauri::command]
pub async fn get_dossier_revision_chain(file_id: String) -> Result<DossierRevisionChain, String> {
    super::run_blocking(move || db::with_conn(move |conn| revisions::chain_report(conn, &file_id))).await
}

/// check-in：显式「存为新版本」。**major/minor 由调用方给**，系统不补默认值。
#[tauri::command]
pub async fn check_in_dossier_revision(
    input: DossierCheckInInput,
    actor: Option<String>,
) -> Result<DossierRevision, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let mut input = input;
            if input.author.is_none() {
                input.author = actor;
            }
            revisions::check_in(conn, &input)
        })
    })
    .await
}

/// 原地保存。**不产生新 revision，不升文件版本号**（NetDocuments 模式）。
#[tauri::command]
pub async fn save_dossier_revision_in_place(
    input: DossierInPlaceSaveInput,
    actor: Option<String>,
) -> Result<DossierRevision, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let mut input = input;
            if input.author.is_none() {
                input.author = actor;
            }
            revisions::save_in_place(conn, &input)
        })
    })
    .await
}

/// 只改元数据：`metadata_version` 递增，文件版本号不变，也不产生新 revision。
#[tauri::command]
pub async fn patch_dossier_revision_metadata(
    revision_id: String,
    patch: DossierMetadataPatch,
    actor: Option<String>,
) -> Result<DossierRevision, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let mut patch = patch;
            if patch.author.is_none() {
                patch.author = actor;
            }
            revisions::patch_metadata(conn, &revision_id, &patch)
        })
    })
    .await
}

/// 回滚：产生**新 revision**，`supersedes_id` 指向被回滚到的版本，
/// `reverted_from_id` 记下回滚前的那一版。回滚动作本身不可被再次回滚抹掉。
#[tauri::command]
pub async fn revert_dossier_revision(
    input: DossierRevertInput,
    actor: Option<String>,
) -> Result<DossierRevision, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let mut input = input;
            if input.author.is_none() {
                input.author = actor;
            }
            revisions::revert_to(conn, &input)
        })
    })
    .await
}

/// 改保护档位。`none → final → regulatory` 是收紧；反向必须显式且带说明，
/// 而 `regulatory` 连自己的档位都不许改（不可篡改开关）。
#[tauri::command]
pub async fn set_dossier_revision_protection(
    revision_id: String,
    protection: String,
    reason: String,
    actor: Option<String>,
) -> Result<DossierRevision, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            revisions::set_protection(conn, &revision_id, &protection, actor.as_deref(), &reason)
        })
    })
    .await
}

/// 删除一条版本。定稿两档被拒（Rust 层给人话，DB 层触发器兜底）。
#[tauri::command]
pub async fn delete_dossier_revision(revision_id: String) -> Result<(), String> {
    super::run_blocking(move || db::with_conn(move |conn| revisions::delete_revision(conn, &revision_id)))
        .await
}

/// 文件能否改名。`regulatory` 版本**连改名都被拒**（M2.3 完成判据）。
/// 这条命令只回答"能不能"，不改任何东西。
#[tauri::command]
pub async fn check_dossier_file_renamable(file_id: String) -> Result<(), String> {
    super::run_blocking(move || db::with_conn(move |conn| revisions::assert_file_renamable(conn, &file_id)))
        .await
}

/// 版本与保护的枚举值。界面据此渲染下拉，不硬编码。
#[tauri::command]
pub async fn list_dossier_revision_dimensions() -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "sources": revisions::REVISION_SOURCES,
        "protections": revisions::PROTECTION_LEVELS,
        "orderBases": revisions::ORDER_BASES,
        "metadataStatuses": ["unknown", "partial", "complete", "conflicted"],
    }))
}

// ── M2.4 锁 ─────────────────────────────────────────────────────────────────

/// 列出锁。"谁在改什么"就靠这个（全局可见）。
#[tauri::command]
pub async fn list_dossier_locks(query: DossierLockQuery) -> Result<Vec<DossierLock>, String> {
    super::run_blocking(move || db::with_conn(move |conn| locking::list_locks(conn, &query))).await
}

/// 一个文件的锁状态。**这句话是给第二个人的。**
#[tauri::command]
pub async fn get_dossier_lock_status(file_id: String) -> Result<DossierLockStatus, String> {
    super::run_blocking(move || db::with_conn(move |conn| locking::lock_status(conn, &file_id))).await
}

/// 按扩展名的默认锁策略（界面在"取锁"之前显示）。
#[tauri::command]
pub async fn get_dossier_lock_policy(file_id: String) -> Result<DossierLockPolicy, String> {
    super::run_blocking(move || db::with_conn(move |conn| locking::lock_policy(conn, &file_id))).await
}

/// 取锁。**绝不做无超时的锁**——TTL 有上下限，超期自动释放。
#[tauri::command]
pub async fn acquire_dossier_lock(input: DossierAcquireLockInput) -> Result<DossierLock, String> {
    super::run_blocking(move || db::with_conn(move |conn| locking::acquire_lock(conn, &input))).await
}

/// 自己解自己的锁。持有人对不上就拒。
#[tauri::command]
pub async fn release_dossier_lock(lock_id: String, holder: String) -> Result<DossierLock, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| locking::release_lock(conn, &lock_id, &holder))
    })
    .await
}

/// 强制解锁一把锁。要理由、要一条**当事人不是持锁人**的操作批次。
#[tauri::command]
pub async fn force_release_dossier_lock(
    lock_id: String,
    actor: String,
    reason: String,
    operation_id: String,
) -> Result<DossierLock, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            locking::force_release_lock(conn, &lock_id, &actor, &reason, &operation_id)
        })
    })
    .await
}

/// 按持有者批量强制解锁（`p4 unlock -x`：这个人离职了/休假了）。
#[tauri::command]
pub async fn force_release_dossier_locks_by_holder(
    holder: String,
    actor: String,
    reason: String,
    operation_id: String,
) -> Result<locking::DossierForceUnlockReport, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            locking::force_release_by_holder(conn, &holder, &actor, &reason, &operation_id)
        })
    })
    .await
}

/// 按根批量强制解锁（`p4 unlock -r`：整台设备搬走/整个项目暂停）。
#[tauri::command]
pub async fn force_release_dossier_locks_by_root(
    root_id: String,
    actor: String,
    reason: String,
    operation_id: String,
) -> Result<locking::DossierForceUnlockReport, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            locking::force_release_by_root(conn, &root_id, &actor, &reason, &operation_id)
        })
    })
    .await
}

/// 还有 N 秒内就要过期的锁。界面用来提示"该续期了"。
#[tauri::command]
pub async fn list_dossier_expiring_locks(
    within_seconds: i64,
) -> Result<Vec<DossierLock>, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| locking::expiring_locks(conn, within_seconds))
    })
    .await
}

// ── M2.5 保留 ───────────────────────────────────────────────────────────────

/// 列出保留策略。
#[tauri::command]
pub async fn list_dossier_retention_policies() -> Result<Vec<DossierRetentionPolicy>, String> {
    super::run_blocking(move || db::with_conn(retention::list_policies)).await
}

/// 建或改一条保留策略。
#[tauri::command]
pub async fn save_dossier_retention_policy(
    policy_id: Option<String>,
    input: DossierRetentionPolicyInput,
    actor: String,
) -> Result<DossierRetentionPolicy, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            retention::save_policy(conn, policy_id.as_deref(), &input, &actor)
        })
    })
    .await
}

/// 列出 pin。
#[tauri::command]
pub async fn list_dossier_retention_pins(
    target_type: Option<String>,
    include_released: bool,
) -> Result<Vec<DossierRetentionPin>, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            retention::list_pins(conn, target_type.as_deref(), include_released)
        })
    })
    .await
}

/// pin 一个对象。**任何清理策略都不得触碰。**
#[tauri::command]
pub async fn pin_dossier_object(
    target_type: String,
    target_id: String,
    reason: String,
    actor: String,
) -> Result<DossierRetentionPin, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| retention::pin_object(conn, &target_type, &target_id, &reason, &actor))
    })
    .await
}

/// 释放 pin。也要理由——"什么时候不 pin 了"同样是要回答的问题。
#[tauri::command]
pub async fn release_dossier_pin(
    pin_id: String,
    reason: String,
    actor: String,
) -> Result<DossierRetentionPin, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| retention::release_pin(conn, &pin_id, &reason, &actor))
    })
    .await
}

/// 列出 hold（覆盖层）。
#[tauri::command]
pub async fn list_dossier_retention_holds(
    include_released: bool,
) -> Result<Vec<DossierRetentionHold>, String> {
    super::run_blocking(move || db::with_conn(move |conn| retention::list_holds(conn, include_released)))
        .await
}

/// 建一条 hold。生效期间，到期任务照常生成、照常可审批，但不执行。
#[tauri::command]
pub async fn create_dossier_retention_hold(
    name: String,
    scope_query_json: Option<String>,
    reason: String,
    actor: String,
) -> Result<DossierRetentionHold, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            retention::create_hold(conn, &name, scope_query_json.as_deref(), &reason, &actor)
        })
    })
    .await
}

/// 释放 hold。释放之后，之前被挡住的到期任务要能继续跑。
#[tauri::command]
pub async fn release_dossier_retention_hold(
    hold_id: String,
    actor: String,
) -> Result<DossierRetentionHold, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| retention::release_hold(conn, &hold_id, &actor))
    })
    .await
}

/// 跑一条策略，出候选清单。**不删任何东西。**
#[tauri::command]
pub async fn preview_dossier_destruction(policy_id: String) -> Result<DestructionPlan, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let policy = retention::get_policy(conn, &policy_id)?
                .ok_or_else(|| anyhow::anyhow!("策略 {policy_id} 不存在"))?;
            retention::destruction_candidates(conn, &policy)
        })
    })
    .await
}

/// 把候选清单落成一个操作批次（NetDocuments 模式：策略只标记候选）。
#[tauri::command]
pub async fn generate_dossier_destruction_operation(
    policy_id: String,
    actor: String,
) -> Result<DestructionPlan, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| retention::generate_destruction_operation(conn, &policy_id, &actor))
    })
    .await
}

/// 读回一个批次（含候选与阻挡清单）。
#[tauri::command]
pub async fn load_dossier_destruction_plan(
    operation_id: String,
) -> Result<DestructionPlan, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| retention::load_destruction_plan(conn, &operation_id))
    })
    .await
}

/// 审批一个销毁批次。**审批人不能是提出人。**
#[tauri::command]
pub async fn approve_dossier_destruction_operation(
    operation_id: String,
    approver: String,
) -> Result<DestructionPlan, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            retention::approve_destruction_operation(conn, &operation_id, &approver)
        })
    })
    .await
}

/// 执行一个已审批的批次。**逻辑执行，不做物理删除。**
#[tauri::command]
pub async fn run_dossier_destruction_operation(
    operation_id: String,
    actor: String,
) -> Result<DestructionRunReport, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| retention::run_destruction_operation(conn, &operation_id, &actor))
    })
    .await
}

/// 物理回收一个已归档内容。**权限更高的独立路径**：要审批过的批次、
/// 执行者不能是批次提出人、没有生效 pin、根没挂 append_only。
///
/// 这个函数只跑边界并留痕，**不执行 unlink**——真正的删除属于文件操作里程碑。
#[tauri::command]
pub async fn purge_dossier_archived_blob(
    blob_sha256: String,
    root_id: String,
    actor: String,
    operation_id: String,
) -> Result<String, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            retention::purge_archived_blob(conn, &blob_sha256, &root_id, &actor, &operation_id)
        })
    })
    .await
}

/// 保留域的枚举值。界面据此渲染下拉，不硬编码。
#[tauri::command]
pub async fn list_dossier_retention_dimensions() -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "actions": retention::RETENTION_ACTIONS,
        "pinTargetTypes": retention::PIN_TARGET_TYPES,
        "lockKinds": locking::LOCK_KINDS,
        "minTtlSeconds": locking::MIN_TTL_SECONDS,
        "maxTtlSeconds": locking::MAX_TTL_SECONDS,
        "defaultTtlSeconds": locking::DEFAULT_TTL_SECONDS,
        "diffModes": diffing::DIFF_MODES,
    }))
}

// ── M3.1–M3.3 远程同步 ──────────────────────────────────────────────────────

/// 给一个本地根登记远程根。**配对是显式的**，不按 kind 猜。
#[tauri::command]
pub async fn pair_dossier_remote_root(
    root_id: String,
    remote_root_id: String,
) -> Result<(), String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| sync::pair_remote_root(conn, &root_id, &remote_root_id))
    })
    .await
}

/// 刷新一个根的远程状态缓存。
///
/// **按路径增量，绝不全量重扫内容**：size+mtime 没变的路径直接复用库里那份
/// 哈希，一个字节都不读。根离线时整体空操作——离线不是删除（不变量 9）。
#[tauri::command]
pub async fn refresh_dossier_remote_state(
    root_id: String,
    options: ObserveOptions,
) -> Result<sync::RemoteRefreshReport, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let root = roots::load_root_row(conn, &root_id)?;
            let remote_path = sync::remote_root_row(conn, &root_id)?.1;
            let _ = root;
            sync::refresh_remote_state(conn, &root_id, &remote_path, &options)
        })
    })
    .await
}

/// 列出一个根当前已知的远程状态（含隔离区）。
#[tauri::command]
pub async fn list_dossier_remote_state(
    root_id: String,
    state: Option<String>,
) -> Result<Vec<sync::DossierRemoteStateRow>, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let mut statement = conn.prepare(
                "SELECT path, state, blob_sha256, size, remote_mtime_ms, remote_owner,
                        observed_at, missing_since, miss_count, quarantined_at,
                        quarantine_reason, restored_at
                 FROM dossier_remote_state
                 WHERE root_id = ?1 AND (?2 IS NULL OR state = ?2)
                 ORDER BY path",
            )?;
            let rows = statement
                .query_map(params![root_id, state], |row| {
                    Ok(sync::DossierRemoteStateRow {
                        path: row.get(0)?,
                        state: row.get(1)?,
                        blob_sha256: row.get(2)?,
                        size: row.get(3)?,
                        mtime_ms: row.get(4)?,
                        owner: row.get(5)?,
                        observed_at: row.get(6)?,
                        missing_since: row.get(7)?,
                        miss_count: row.get(8)?,
                        quarantined_at: row.get(9)?,
                        quarantine_reason: row.get(10)?,
                        restored_at: row.get(11)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
    })
    .await
}

/// 建一个同步批次：差分 + 落 operation / job / items。
///
/// **同步 = 集合差分 + 传输 + 日志，不做冲突解决**（不变量 15）。
/// 不存在"本地赢"或"远程赢"——同路径不同哈希两侧各记一条，谁也不覆盖谁。
#[tauri::command]
pub async fn plan_dossier_sync(
    root_id: String,
    actor: String,
    direction: String,
) -> Result<DossierSyncPlan, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| sync::plan_sync(conn, &root_id, &actor, &direction))
    })
    .await
}

/// 执行一个已计划的批次。**只处理 phase='planned' 的项**，所以中断后重跑是续传。
#[tauri::command]
pub async fn run_dossier_sync(
    job_id: String,
    actor: String,
) -> Result<DossierSyncRunReport, String> {
    super::run_blocking(move || db::with_conn(move |conn| sync::run_sync(conn, &job_id, &actor)))
        .await
}

/// 列出某个根的同步批次。
#[tauri::command]
pub async fn list_dossier_sync_jobs(root_id: String) -> Result<Vec<DossierSyncJob>, String> {
    super::run_blocking(move || db::with_conn(move |conn| sync::list_jobs(conn, &root_id))).await
}

/// 隔离区列表：判定为远程删除、但记录还留着、可恢复的路径。
#[tauri::command]
pub async fn list_dossier_quarantine(root_id: String) -> Result<Vec<sync::QuarantinedRemote>, String> {
    super::run_blocking(move || db::with_conn(move |conn| sync::quarantine_list(conn, &root_id)))
        .await
}

/// 从隔离区恢复一条记录。必须记 `restored_at`（数据库层的触发器盯着这件事）。
#[tauri::command]
pub async fn restore_dossier_quarantined(
    root_id: String,
    path: String,
    actor: String,
) -> Result<sync::QuarantinedRemote, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| sync::restore_from_quarantine(conn, &root_id, &path, &actor))
    })
    .await
}

/// 回收隔离区记录。**权限更高的独立路径**：要审批过的批次、执行者不能是
/// 批次提出人、没有生效 pin、两侧根都没挂 append_only。
#[tauri::command]
pub async fn reclaim_dossier_quarantined(
    root_id: String,
    paths: Vec<String>,
    actor: String,
    operation_id: String,
) -> Result<usize, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            sync::reclaim_quarantined(conn, &root_id, &paths, &actor, &operation_id)
        })
    })
    .await
}

/// 崩溃恢复：找出被 `kill -9` 打断的批次，核验已 `moved` 的项，清孤儿临时文件。
#[tauri::command]
pub async fn recover_dossier_sync(root_id: String) -> Result<SyncRecoveryReport, String> {
    super::run_blocking(move || db::with_conn(move |conn| sync::recover_sync(conn, &root_id))).await
}

/// 读一个根的自动同步开关。
#[tauri::command]
pub async fn get_dossier_auto_sync(root_id: String) -> Result<sync::AutoSyncState, String> {
    super::run_blocking(move || db::with_conn(move |conn| sync::auto_sync_state(conn, &root_id)))
        .await
}

/// 暂停一个根的**自动**同步。显式的人发起的同步不受影响。
#[tauri::command]
pub async fn pause_dossier_auto_sync(root_id: String, reason: String) -> Result<sync::AutoSyncState, String> {
    super::run_blocking(move || db::with_conn(move |conn| sync::pause_auto_sync(conn, &root_id, &reason)))
        .await
}

/// 恢复自动同步。也要理由——"为什么不暂停了"一样是要回答的问题。
#[tauri::command]
pub async fn resume_dossier_auto_sync(root_id: String, reason: String) -> Result<sync::AutoSyncState, String> {
    super::run_blocking(move || db::with_conn(move |conn| sync::resume_auto_sync(conn, &root_id, &reason)))
        .await
}

/// 同步域的枚举值。界面据此渲染下拉，不硬编码。
#[tauri::command]
pub async fn list_dossier_sync_dimensions() -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "kinds": sync::SYNC_KINDS,
        "directions": sync::SYNC_DIRECTIONS,
        "remoteStates": sync::REMOTE_STATES,
        "attributions": sync::SYNC_ATTRIBUTIONS,
        "remoteMissConfirmations": sync::REMOTE_MISS_CONFIRMATIONS,
        "transferChunkBytes": sync::TRANSFER_CHUNK_BYTES,
        "foreignSyncMarkers": sync::FOREIGN_SYNC_MARKERS
            .iter()
            .map(|(marker, meaning)| serde_json::json!({ "marker": marker, "meaning": meaning }))
            .collect::<Vec<_>>(),
    }))
}

// ── M3.4 结构快照与归档副本 ─────────────────────────────────────────────────

/// 拍一版结构快照：目录结构 + 元数据，可 diff、可回放。
///
/// **与归档副本是两件事**：这个是 git 式的，轻、频繁，回答「这次整理改了什么」；
/// 归档副本是 append-only 式的，重、按策略，回答「这个内容还能不能找回来」。
/// 界面必须分开呈现（M3.4 自查第 4 条）。
///
/// 只读 NAS：拍快照走 `tree::observe_tree`，size+mtime 没变就复用库里那份哈希。
#[tauri::command]
pub async fn capture_dossier_structure_snapshot(
    root_id: String,
    actor: String,
    note: Option<String>,
) -> Result<StructureSnapshot, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let root = roots::load_root_row(conn, &root_id)?;
            let path = crate::dossier::normalize_root_uri(&root.uri)?;
            snapshot::capture_structure_snapshot(
                conn,
                &root_id,
                &path,
                &actor,
                note.as_deref(),
            )
        })
    })
    .await
}

/// 列出一个根的结构快照（新→旧）。
#[tauri::command]
pub async fn list_dossier_structure_snapshots(
    root_id: String,
) -> Result<Vec<StructureSnapshot>, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| snapshot::list_structure_snapshots(conn, &root_id))
    })
    .await
}

/// 读一版快照的全部条目。
#[tauri::command]
pub async fn load_dossier_snapshot_entries(snapshot_id: String) -> Result<Vec<SnapshotEntry>, String> {
    super::run_blocking(move || db::with_conn(move |conn| snapshot::load_snapshot_entries(conn, &snapshot_id)))
        .await
}

/// 对比两版快照，回答「这次整理改了什么」。
///
/// `from_snapshot_id` 留空 = 与「空」比，所有条目都是 added（第一版回放）。
#[tauri::command]
pub async fn diff_dossier_structure_snapshots(
    from_snapshot_id: Option<String>,
    to_snapshot_id: String,
) -> Result<SnapshotDiff, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            snapshot::diff_structure_snapshots(conn, from_snapshot_id.as_deref(), &to_snapshot_id)
        })
    })
    .await
}

/// 列出归档副本。**字节的防销毁副本，与同步是两件事。**
#[tauri::command]
pub async fn list_dossier_archive_copies(root_id: String) -> Result<Vec<ArchiveCopy>, String> {
    super::run_blocking(move || db::with_conn(move |conn| snapshot::list_archive_copies(conn, &root_id)))
        .await
}

/// 建归档副本：把内容地址（blob）复制到归档位置。
///
/// 已经有一份且复核实测哈希一致的 → 跳过，不重传；已有副本但哈希不符 →
/// 覆盖重做（坏副本不能留着当备份）。
#[tauri::command]
pub async fn create_dossier_archive_copies(
    root_id: String,
    archive_root: String,
    sources: Vec<(String, String)>,
    actor: String,
) -> Result<ArchiveCopyReport, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let archive_path = crate::dossier::normalize_root_uri(&archive_root)?;
            let pairs: Vec<(String, PathBuf)> = sources
                .into_iter()
                .map(|(blob, local)| (blob, PathBuf::from(local)))
                .collect();
            snapshot::create_archive_copies(
                conn,
                &root_id,
                &archive_path,
                &pairs,
                &actor,
                &transport::RetryPolicy::default(),
            )
        })
    })
    .await
}

/// 逻辑删除一份归档副本：**记录标记为删，物理文件仍在**（自查第 3 条）。
#[tauri::command]
pub async fn logically_delete_dossier_archive_copy(
    root_id: String,
    location: String,
    actor: String,
    reason: String,
) -> Result<(), String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            snapshot::logically_delete_archive_copy(conn, &root_id, &location, &actor, &reason)
        })
    })
    .await
}

/// 物理回收一份归档副本。**权限更高的独立路径**：没有生效 pin、根不是 append_only。
#[tauri::command]
pub async fn reclaim_dossier_archive_copy(
    root_id: String,
    location: String,
    actor: String,
    operation_id: String,
) -> Result<String, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            snapshot::reclaim_archive_copy(conn, &root_id, &location, &actor, &operation_id)
        })
    })
    .await
}

/// 快照 / 归档域的枚举值。界面据此渲染下拉，不硬编码。
///
/// 同时把「同步是持续镜像、备份是时间点可恢复」这句话本身交给界面显示——
/// 用户分不清这两件事，恰恰是这个功能最容易被误用的地方。
#[tauri::command]
pub async fn list_dossier_snapshot_dimensions() -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "snapshotChanges": snapshot::SNAPSHOT_CHANGES,
        "snapshotKinds": snapshot::SNAPSHOT_KINDS,
        "archiveTransports": snapshot::ARCHIVE_TRANSPORTS,
        "transferChunkBytes": transport::CHUNK_BYTES,
        "syncIsMirror":
            "同步是持续镜像：对端被删，这边看到的也是「没有了」。镜像不等于备份。",
        "backupIsPointInTime":
            "备份是时间点可恢复：删了能从归档副本找回来，不会跟着对端一起没。"
    }))
}

// ── M2.6 变更摘要 ───────────────────────────────────────────────────────────

/// 对比两份文件，产出变更结果。
///
/// 扫描件 / 不支持的类型 / 文件不在，都变成**明确的降级说明**——
/// 不是一份看起来正常的空差异列表。
#[tauri::command]
pub async fn diff_dossier_files(
    mode: String,
    baseline_path: String,
    target_path: String,
) -> Result<diffing::DiffResult, String> {
    let baseline = PathBuf::from(&baseline_path);
    let target = PathBuf::from(&target_path);
    let baseline_layer = resolve_text_layer(baseline).await;
    let target_layer = resolve_text_layer(target).await;
    let baseline_label = diffing::path_label(Path::new(&baseline_path));
    let target_label = diffing::path_label(Path::new(&target_path));
    match (baseline_layer, target_layer) {
        (Ok(baseline), Ok(target)) => Ok(diffing::diff_texts(
            &mode,
            &baseline_label,
            &target_label,
            baseline,
            target,
        )),
        (Err(baseline_error), Ok(_)) => Ok(diffing::degraded_result(
            &mode,
            &baseline_label,
            &target_label,
            diffing::TextSource::Plain,
            diffing::TextSource::Plain,
            &format!("基准文档抽不出文本层：{baseline_error}"),
        )),
        (Ok(_), Err(target_error)) => Ok(diffing::degraded_result(
            &mode,
            &baseline_label,
            &target_label,
            diffing::TextSource::Plain,
            diffing::TextSource::Plain,
            &format!("对比文档抽不出文本层：{target_error}"),
        )),
        (Err(baseline_error), Err(target_error)) => Ok(diffing::degraded_result(
            &mode,
            &baseline_label,
            &target_label,
            diffing::TextSource::Plain,
            diffing::TextSource::Plain,
            &format!("两侧都抽不出文本层。基准：{baseline_error}；对比：{target_error}"),
        )),
    }
}

/// 抽一侧的文本层。PDF 走异步抽取器；抽不出内容时**明确降级**
/// （扫描型 PDF 就是这个下场，此时说"没有差异"是彻头彻尾的谎）。
async fn resolve_text_layer(path: PathBuf) -> anyhow::Result<diffing::TextLayer> {
    if !diffing::is_pdf(&path) {
        return diffing::extract_text_layer_sync(&path);
    }
    match crate::parse::pdf_extractor::extract_pdf_to_markdown(&path).await {
        Ok(markdown) => Ok(diffing::pdf_text_layer(markdown, None)),
        Err(error) => Ok(diffing::pdf_text_layer(
            String::new(),
            Some(format!("PDF 文本层抽取失败：{error}")),
        )),
    }
}

// ── 任务 09：文件夹拖入预整理与标准案卷核心骨架 ──────────────────────────────

/// 只读扫描一棵拖入的文件夹树，产出三级归属与精简分组。
///
/// **不写任何东西**：不复制、不移动、不建目录。这一步存在的意义就是让人
/// 在按下「执行」之前看清会出什么。扫描结果不进库——它是预览，不是事实。
#[tauri::command]
pub async fn scan_dossier_dropped_tree(
    source_root: String,
    excluded_dirs: Vec<String>,
) -> Result<skeleton::SkeletonPlanPreview, String> {
    let options = folder_triage::ScanOptions {
        excluded_dirs: excluded_dirs.clone(),
    };
    let root = PathBuf::from(&source_root);
    super::run_blocking(move || {
        let scan = folder_triage::scan_dropped_tree(&root, &options)
            ?;
        let attributions = folder_triage::attribute_entries(&scan.entries);
        let input = skeleton::SkeletonPlanInput {
            source_root,
            // 只读扫描还没有骨架根。空串在这里是**有意的**：预览只展示
            // 分组与警告，不展示落点，所以拿一个假路径只会误导人。
            skeleton_root: String::new(),
            actor: String::new(),
            excluded_dirs,
        };
        // 复用 build_plan 的产出，但**不落库、不算哈希**。
        let plan = skeleton::plan_from_scan(&scan, &attributions, &input)
            ?;
        Ok(skeleton::preview_of(&plan))
    })
    .await
}

/// 算一份阶段一执行计划。**纯读**：不建目录、不复制、不写库。
///
/// 与 `scan_dossier_dropped_tree` 的分工：那个只回答「这些东西该怎么分」，
/// 这个还回答「会落到哪里、会撞什么、会警告什么」——也就是按下执行前
/// 必须看到的全部信息。
#[tauri::command]
pub async fn plan_dossier_skeleton(
    source_root: String,
    skeleton_root: String,
    actor: String,
    excluded_dirs: Vec<String>,
) -> Result<skeleton::SkeletonPlanPreview, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let plan = skeleton::plan_skeleton(
                conn,
                &skeleton::SkeletonPlanInput {
                    source_root,
                    skeleton_root,
                    actor,
                    excluded_dirs,
                },
            )?;
            Ok(skeleton::preview_of(&plan))
        })
    })
    .await
}

/// 建一条构建批次（`dossier_operations` 状态机，state=planned）。
/// 计划先行，**一个字节都不写**。
#[tauri::command]
pub async fn create_dossier_skeleton_build(
    source_root: String,
    skeleton_root: String,
    actor: String,
    excluded_dirs: Vec<String>,
) -> Result<skeleton::SkeletonBuildReport, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            let plan = skeleton::plan_skeleton(
                conn,
                &skeleton::SkeletonPlanInput {
                    source_root,
                    skeleton_root,
                    actor,
                    excluded_dirs,
                },
            )?;
            let actor = plan.actor.clone();
            let build_id = skeleton::create_skeleton_build(conn, &plan, &actor)?;
            skeleton::run_skeleton(conn, &build_id)
        })
    })
    .await
}

/// 执行一条批次。**唯一的物理写入口**。
///
/// 中断后可以重入：中间态从下一个未完成阶段接着走，已写过的文件跳过拷贝、
/// 只重算哈希。已失败的批次拒绝重跑（先回滚或新建批次）。
#[tauri::command]
pub async fn run_dossier_skeleton_build(build_id: String) -> Result<skeleton::SkeletonBuildReport, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| skeleton::run_skeleton(conn, &build_id))
    })
    .await
}

/// 全部构建批次，新的在前。
#[tauri::command]
pub async fn list_dossier_skeleton_builds() -> Result<Vec<skeleton::SkeletonBuild>, String> {
    super::run_blocking(move || {
        db::with_conn(skeleton::list_skeleton_builds)
    })
    .await
}

/// 一条批次的计划预览（含骨架四部分的落点与信息保留警告清单）。
#[tauri::command]
pub async fn load_dossier_skeleton_build(build_id: String) -> Result<Option<skeleton::SkeletonBuild>, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| skeleton::load_skeleton_build(conn, &build_id))
    })
    .await
}

/// 从磁盘读回 `.dossier-skeleton.json`。阶段二的一切派生都以它为唯一数据源。
#[tauri::command]
pub async fn read_dossier_skeleton_manifest(
    skeleton_root: String,
) -> Result<skeleton::SkeletonManifest, String> {
    super::run_blocking(move || {
        skeleton::read_skeleton_manifest(Path::new(&skeleton_root))
    })
    .await
}

/// 一个虚拟投影。**只算不写**：界面内即时切换，不生成第二套物理目录树。
#[tauri::command]
pub async fn project_dossier_skeleton(
    skeleton_root: String,
    projection: String,
) -> Result<skeleton::SkeletonProjection, String> {
    super::run_blocking(move || {
        let manifest = skeleton::read_skeleton_manifest(Path::new(&skeleton_root))
            ?;
        Ok(skeleton::project_skeleton(&manifest, &projection))
    })
    .await
}

/// 把一个虚拟投影落成实体目录。
///
/// 追加规格 §5 阶段二硬约束：目标必须在**骨架根与所有已登记根之外**，
/// 并在 `dossier_derivations` / `dossier_process_events` 留痕。
/// 目标已存在即报错，不覆盖、不改名。
#[tauri::command]
pub async fn materialize_dossier_derivation(
    build_id: String,
    projection: String,
    target_root: String,
    actor: String,
) -> Result<skeleton::DerivationResult, String> {
    super::run_blocking(move || {
        db::with_conn(move |conn| {
            skeleton::materialize_derivation(conn, &build_id, &projection, &target_root, &actor)
                
        })
    })
    .await
}

/// 判定一次批量采纳动作落在哪一档（轻档 / 重档）。
///
/// 单独一个命令而不是塞进执行命令里，是因为**界面要在用户按下按钮之前**
/// 就告诉他这个按钮走哪档——事后弹窗已经是防疲劳设计失败的那一刻。
#[tauri::command]
pub async fn dossier_adoption_guardrail(
    levels: Vec<String>,
    case_count: usize,
    has_information_preservation_warning: bool,
) -> Result<skeleton::GuardrailDecision, String> {
    Ok(skeleton::guardrail_for_adoption(
        &levels,
        case_count,
        has_information_preservation_warning,
    ))
}

/// 第三类条目的 AI 初筛（追加规格 §4.3 路径 2）。
///
/// 铁律一样不少：
/// - **只取首页/关键片段**，不整篇送（`SCREEN_EXCERPT_CHARS`）。
/// - 结果连同原文依据写 `dossier_field_observations`（`source_type='ai'`）。
/// - **不落盘到骨架**：这个命令里没有任何一条 UPDATE `dossier_skeleton_items`
///   的语句。落盘要人工确认，那是另一个动作。
/// - AI 没配、抽不出文本层 → 明确降级并说清原因，不猜一个归属顶上。
#[tauri::command]
pub async fn screen_dossier_doubtful(
    input: skeleton::DoubtfulScreenRequest,
) -> Result<skeleton::DoubtfulScreenResult, String> {
    use skeleton::Excerpt;

    let build_id = input.build_id.clone();
    let file_id = input.file_id.clone();

    // 条目信息走阻塞池读库；后面 AI 调用是 async，不能在同一把连接上跨 await。
    let item = super::run_blocking({
        let build_id = build_id.clone();
        let file_id = file_id.clone();
        move || {
            db::with_conn(move |conn| {
                conn.query_row(
                    "SELECT si.original_name, si.original_path, si.container_path, si.inner_path,
                            b.source_root
                       FROM dossier_skeleton_items si
                       JOIN dossier_skeleton_builds b ON b.id = si.build_id
                      WHERE si.build_id = ?1 AND si.file_id = ?2",
                    rusqlite::params![build_id, file_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()
                .map_err(anyhow::Error::from)
            })
        }
    })
    .await?;

    let Some((original_name, _original_path, container_path, inner_path, source_root)) = item
    else {
        return Err(format!(
            "批次 {build_id} 里没有 file_id 为 {file_id} 的条目——它可能不属于这一批"
        ));
    };

    let source_path = PathBuf::from(&source_root).join(&original_name);
    let excerpt = skeleton::excerpt_for_item(
        &source_path,
        container_path.as_deref(),
        inner_path.as_deref(),
    )
    .await;

    let (excerpt_text, excerpt_chars, degraded) = match excerpt {
        Excerpt::Text { text, .. } => (text.clone(), text.chars().count(), None),
        Excerpt::NoTextLayer { reason } => (
            String::new(),
            0,
            Some(format!("取不到原文：{reason}。没有原文就没有初筛——不猜。")),
        ),
    };

    // 取不到原文也照样把「取不到」这件事写进观察记录：一次失败的初筛
    // 也是证据，它告诉下一个人这份材料为什么还是第三类。
    let mut result = skeleton::DoubtfulScreenResult {
        build_id: build_id.clone(),
        file_id: file_id.clone(),
        original_name,
        suggestion: "unknown".to_string(),
        doc_type: "unknown".to_string(),
        rationale: String::new(),
        excerpt: excerpt_text,
        excerpt_chars,
        observation_id: None,
        needs_human_confirmation: true,
        degraded: degraded.clone(),
    };

    if degraded.is_none() {
        let system = "你是专利案卷整理助手。只根据给出的片段判断这份材料属于哪一类案件分类，\
                      并判断文书类型。**只依据片段里看得见的内容**，片段里没有的信息不要推断。\
                      无法判断就答 unknown。用简体中文回答。";
        let user = format!(
            "候选案件分类：{}\n\n片段：\n{}",
            folder_triage::CASE_CATEGORIES.join(" / "),
            result.excerpt
        );
        match crate::ai::call_llm_json(system, &user).await {
            Ok(value) => {
                let suggestion = value
                    .get("case_category")
                    .or_else(|| value.get("category"))
                    .and_then(|value| value.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                // 只接受六个既有分类之一。AI 随口编一个第七类，我们不能接着编。
                let suggestion = if folder_triage::CASE_CATEGORIES.contains(&suggestion.as_str()) {
                    suggestion
                } else {
                    "unknown".to_string()
                };
                result.suggestion = suggestion;
                result.doc_type = value
                    .get("doc_type")
                    .or_else(|| value.get("document_type"))
                    .and_then(|value| value.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                result.rationale = value
                    .get("rationale")
                    .or_else(|| value.get("reason"))
                    .and_then(|value| value.as_str())
                    .unwrap_or("（AI 未给依据）")
                    .to_string();
                if result.suggestion == "unknown" {
                    result.degraded = Some("AI 依据片段无法判断归属——保持第三类，交人工。".to_string());
                }
            }
            Err(error) => {
                result.degraded = Some(format!("AI 初筛不可用：{error}"));
            }
        }
    }

    let observation = super::run_blocking({
        let request = input.clone();
        let result = result.clone();
        move || db::with_conn(move |conn| skeleton::record_doubtful_screen(conn, &request, &result))
    })
    .await;
    result.observation_id = observation.ok();
    Ok(result)
}

/// 重档六种情形的说明矩阵。界面逐项展示，测试逐项点名。
#[tauri::command]
pub async fn list_dossier_guardrail_matrix() -> Result<Vec<skeleton::GuardrailDecision>, String> {
    Ok(skeleton::guardrail_matrix())
}

/// 骨架域的枚举值。界面据此渲染下拉，不硬编码。
#[tauri::command]
pub async fn list_dossier_skeleton_dimensions() -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "caseCategories": folder_triage::CASE_CATEGORIES,
        "timeTypes": folder_triage::TIME_TYPES,
        "attributionLevels": ["confirmed", "inferred_likely", "doubtful"],
        "projections": skeleton::PROJECTIONS,
        "skeletonVersion": skeleton::SKELETON_VERSION,
        "skeletonParts": skeleton::SKELETON_PARTS,
        "heavyGuardCases": skeleton::HEAVY_GUARD_CASES,
        "unsupportedContainers": folder_triage::UNSUPPORTED_CONTAINER_EXTENSIONS,
        "unsupportedContainerNotice":
            "该格式暂不支持透视，仅按包名登记。包内文件未清点。",
        "unknownPeriod": skeleton::UNKNOWN_PERIOD,
    }))
}
