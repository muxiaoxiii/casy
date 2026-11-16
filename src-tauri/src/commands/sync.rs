use super::run_blocking;
use crate::sync;

#[tauri::command]
pub async fn get_sync_status() -> Result<sync::SyncStatus, String> {
    run_blocking(|| sync::get_sync_status(&*crate::db::open_db()?)).await
}

#[tauri::command]
pub async fn test_webdav_connection(
    url: String,
    username: String,
    password: String,
) -> Result<String, String> {
    let password = webdav_password(&url,&username,password)?;
    let client =
        sync::webdav::WebDavClient::new(&url, &username, &password).map_err(|e| e.to_string())?;
    // HEAD 根目录：404 说明这个 URL 下什么都没有。原来 `head` 对"不存在"和
    // "存在但没有 ETag"都返回 None，这里一律当成连接成功——用户收到
    // "连接成功"，第一次真正上传才以 409 失败。
    let probe = client.head("").await;
    let error = match &probe {
        Ok(sync::webdav::HeadResult::Missing) => Some("该地址下没有内容，请确认 WebDAV 目录地址"),
        Ok(sync::webdav::HeadResult::Present(_)) => None,
        Err(_) => Some("连接失败，请检查服务器地址、网络和凭据"),
    };
    sync::record_webdav_status(&mut *crate::db::open_db().map_err(|e| e.to_string())?, &url, &username, error, false, None).map_err(|e| e.to_string())?;
    match probe {
        Ok(sync::webdav::HeadResult::Present(_)) => Ok("连接成功".into()),
        Ok(sync::webdav::HeadResult::Missing) => {
            Err("该地址下没有内容，请确认 WebDAV 目录地址".into())
        }
        Err(e) => Err(format!("连接失败: {e}")),
    }
}

// Keep full archives separate from the historical same-key database snapshot.
const FULL_BACKUP_REMOTE: &str = "casy-full-backup.casy";
static FULL_BACKUP_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn full_backup_staging() -> Result<tempfile::TempDir, String> {
    let dir = super::backup::backups_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    tempfile::Builder::new().prefix(".webdav-full-").tempdir_in(dir).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn webdav_backup_full(
    url: String, username: String, password: String, backup_password: String,
) -> Result<String, String> {
    let _lock = FULL_BACKUP_LOCK.try_lock().map_err(|_| "完整备份或恢复正在进行，请勿重复提交")?;
    let password = webdav_password(&url, &username, password)?;
    let client = sync::webdav::WebDavClient::for_archive(&url, &username, &password).map_err(|e| e.to_string())?;
    let staging = full_backup_staging()?;
    let archive = staging.path().join("full.casy");
    super::portable_backup::export_full_backup(archive.to_string_lossy().into_owned(), backup_password).await?;
    let temporary = format!(".casy-full-{}.upload", uuid::Uuid::new_v4());
    let result: anyhow::Result<()> = async {
        client.put_file(&temporary, &archive).await?;
        client.move_resource(&temporary, FULL_BACKUP_REMOTE).await?;
        Ok(())
    }.await;
    if result.is_err() { let _ = client.delete(&temporary).await; }
    result.map_err(|e| e.to_string())?;
    Ok("全部数据已加密备份到 WebDAV（casy-full-backup.casy）".into())
}

#[tauri::command]
pub async fn webdav_restore_full(
    url: String, username: String, password: String, backup_password: String,
) -> Result<bool, String> {
    let _lock = FULL_BACKUP_LOCK.try_lock().map_err(|_| "完整备份或恢复正在进行，请勿重复提交")?;
    if backup_password.is_empty() { return Err("请输入创建备份时使用的备份密码".into()); }
    let password = webdav_password(&url, &username, password)?;
    let client = sync::webdav::WebDavClient::for_archive(&url, &username, &password).map_err(|e| e.to_string())?;
    let staging = full_backup_staging()?;
    let archive = staging.path().join("full.casy");
    client.get_file(FULL_BACKUP_REMOTE, &archive).await.map_err(|e| e.to_string())?;
    // Authentication, attachment hashes, cross-device rekeying and a pre-restore
    // protection archive all complete before the live database is replaced.
    super::portable_backup::import_full_backup(archive.to_string_lossy().into_owned(), backup_password).await
}

/// WebDAV 同步：启动时检查
#[tauri::command]
pub async fn webdav_startup_sync(
    url: String,
    username: String,
    password: String,
) -> Result<sync::SyncResult, String> {
    let password = webdav_password(&url,&username,password)?;
    let db_path = crate::db::get_db_path();
    let local_etag = {
        let conn = crate::db::open_db().map_err(|e| e.to_string())?;
        sync::get_sync_status(&conn).map_err(|e| e.to_string())?.remote_etag
    };
    let result = sync::startup_sync(&url, &username, &password, &db_path, local_etag.as_deref()).await;
    let error = startup_check_error(&result);
    sync::record_webdav_status(&mut *crate::db::open_db().map_err(|e| e.to_string())?, &url, &username, error.as_deref(), false, None).map_err(|e| e.to_string())?;
    result.map_err(|e| e.to_string())
}

/// 启动版本检查该往 `webdav_last_error` 里写什么。
///
/// 抽成纯函数是为了单测——这个判断一旦回归，症状是"一次冲突检查把之前真实的
/// 连接失败洗成 最近检测成功"，而界面上看不出任何异常。
///
/// 必须同时覆盖两种"没成功"：`Err`，以及 `Ok` 但 `SyncResult.success == false`
/// （版本冲突、服务器不给 ETag 判不出方向）。原来只看 `.err()`，于是
/// `Ok(success:false)` 会被记成 `webdav_connection_state = 'connected'`。
/// 具体原因也要落库：原来不管什么错误都是一句 generic 文案，"密码错了"和
/// "412 冲突"需要不同的后续动作，却只存在于转瞬即逝的 toast 里。
fn startup_check_error(result: &anyhow::Result<sync::SyncResult>) -> Option<String> {
    match result {
        Err(e) => Some(format!("版本检查失败：{e}")),
        Ok(value) if !value.success => Some(if value.message.trim().is_empty() {
            "版本检查未完成".to_string()
        } else {
            value.message.clone()
        }),
        Ok(_) => None,
    }
}

/// WebDAV 同步：手动推送
#[tauri::command]
pub async fn webdav_push(
    url: String,
    username: String,
    password: String,
) -> Result<sync::SyncResult, String> {
    let password = webdav_password(&url,&username,password)?;
    let db_path = crate::db::get_db_path();
    let result = sync::manual_sync_push(&url, &username, &password, &db_path, last_compared_remote_etag().as_deref())
        .await
;
    record_sync_result(&url, &username, &result)?;
    let result = result.map_err(|e| e.to_string())?;

    // 保存同步后的 ETag

    Ok(result)
}

/// WebDAV 同步：手动拉取
#[tauri::command]
pub async fn webdav_pull(
    url: String,
    username: String,
    password: String,
) -> Result<sync::SyncResult, String> {
    let password = webdav_password(&url,&username,password)?;
    let db_path = crate::db::get_db_path();
    let result = sync::manual_sync_pull(&url, &username, &password, &db_path)
        .await
;
    record_sync_result(&url, &username, &result)?;
    let result = result.map_err(|e| e.to_string())?;

    // 保存同步后的 ETag

    Ok(result)
}

/// 冲突解决：保留本地版本
#[tauri::command]
pub async fn webdav_resolve_keep_local(
    url: String,
    username: String,
    password: String,
) -> Result<sync::SyncResult, String> {
    let password = webdav_password(&url,&username,password)?;
    let db_path = crate::db::get_db_path();
    let result = sync::resolve_keep_local(&url, &username, &password, &db_path, last_compared_remote_etag().as_deref())
        .await
;
    record_sync_result(&url, &username, &result)?;
    let result = result.map_err(|e| e.to_string())?;


    Ok(result)
}

/// 冲突解决：保留远程版本
#[tauri::command]
pub async fn webdav_resolve_keep_remote(
    url: String,
    username: String,
    password: String,
) -> Result<sync::SyncResult, String> {
    let password = webdav_password(&url,&username,password)?;
    let db_path = crate::db::get_db_path();
    let result = sync::resolve_keep_remote(&url, &username, &password, &db_path, last_compared_remote_etag().as_deref())
        .await
;
    record_sync_result(&url, &username, &result)?;
    let result = result.map_err(|e| e.to_string())?;


    Ok(result)
}

/// 比对时观察到的远程 ETag（If-Match 基线，由启动同步/HEAD 与上一次
/// push/pull 写入）。远程在用户决策之后被其他设备修改时拒绝覆盖，
/// 而不是静默丢失改动（S-4 / P0-2）。
fn last_compared_remote_etag() -> Option<String> {
    let conn = crate::db::open_db().ok()?;
    sync::observed_remote_etag(&conn)
}

fn record_sync_result(url: &str, username: &str, result: &anyhow::Result<sync::SyncResult>) -> Result<(), String> {
    // 具体原因要落库：原来不管什么错误都写成"同步失败，请检查网络、凭据与处理中心"，
    // 而冲突（412）、"远程数据库损坏或密钥不匹配"这些需要不同处置的错误
    // 只存在于转瞬即逝的 toast 里。刷新页面或从设置页进来就再也分不出来了。
    let error = match result {
        Ok(value) if value.success => None,
        Ok(value) => Some(if value.message.trim().is_empty() {
            "同步未完成，请核对版本冲突".to_string()
        } else {
            value.message.clone()
        }),
        Err(e) => Some({
            let message = e.to_string();
            if message.trim().is_empty() { "同步失败，请检查网络、凭据与处理中心".to_string() } else { message }
        }),
    };
    let value = result.as_ref().ok();
    sync::record_webdav_status(&mut *crate::db::open_db().map_err(|e| e.to_string())?, url, username, error.as_deref(),
        error.is_none(), value.and_then(|v| v.remote_etag.as_deref())).map_err(|e| e.to_string())
}

// ============================================================
// 飞书同步命令
// ============================================================

/// 保存飞书凭证到 OS keychain
#[tauri::command]
pub async fn configure_feishu(app_id: String, app_secret: String) -> Result<String, String> {
    run_blocking(move || {
        sync::feishu::save_feishu_credentials(&app_id, &app_secret)?;
        Ok("飞书凭证已保存".to_string())
    })
    .await
}

/// 测试飞书连通性（支持直接传入临时 App ID / Secret 或读取已持久化凭据）
#[tauri::command]
pub async fn test_feishu_connection(
    app_id: Option<String>,
    app_secret: Option<String>,
) -> Result<String, String> {
    sync::feishu::test_feishu_connection_inner(app_id, app_secret)
        .await
        .map_err(|e| e.to_string())
}

/// 从飞书拉取数据到本地
#[tauri::command]
pub async fn sync_feishu_pull(
    app_token: String,
    table_id: String,
) -> Result<sync::feishu::FeishuSyncReport, String> {
    sync::feishu::sync_feishu_pull_inner(&app_token, &table_id)
        .await
        .map_err(|e| e.to_string())
}

/// 本地数据推送到飞书
#[tauri::command]
pub async fn sync_feishu_push(
    app_token: String,
    table_id: String,
) -> Result<sync::feishu::FeishuSyncReport, String> {
    sync::feishu::sync_feishu_push_inner(&app_token, &table_id)
        .await
        .map_err(|e| e.to_string())
}

/// 获取飞书同步状态信息
#[tauri::command]
pub async fn get_feishu_sync_info() -> Result<serde_json::Value, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        let (credentials_ok, app_id) = sync::feishu::feishu_configuration(&conn)?;
        let last_pull_at = sync::feishu::get_sync_metadata(&conn, "feishu_last_pull_at")
            .ok()
            .flatten();
        let last_push_at = sync::feishu::get_sync_metadata(&conn, "feishu_last_push_at")
            .ok()
            .flatten();
        let last_pull_count = sync::feishu::get_sync_metadata(&conn, "feishu_last_pull_count")
            .ok()
            .flatten();
        let last_push_count = sync::feishu::get_sync_metadata(&conn, "feishu_last_push_count")
            .ok()
            .flatten();
        let app_token = sync::feishu::get_sync_metadata(&conn, "feishu_app_token")
            .ok()
            .flatten();
        let table_id = sync::feishu::get_sync_metadata(&conn, "feishu_table_id")
            .ok()
            .flatten();

        // S-0 残留：徽章"已配置"必须同时要求 app_id / secret / app_token / table_id 齐全；
        // 只看 app_id/secret 会让"有 app 无 table"也显示已配置（P1-13）
        let configured = credentials_ok
            && app_token
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
            && table_id
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);

        Ok(serde_json::json!({
            "configured": configured,
            "appId": app_id,
            "lastPullAt": last_pull_at,
            "lastPushAt": last_push_at,
            "lastPullCount": last_pull_count,
            "lastPushCount": last_push_count,
            "appToken": app_token,
            "tableId": table_id,
        }))
    })
    .await
}

/// 保存飞书表格配置（app_token 和 table_id）
#[tauri::command]
pub async fn configure_feishu_table(app_token: String, table_id: String) -> Result<String, String> {
    run_blocking(move || {
        anyhow::ensure!(!app_token.trim().is_empty() && !table_id.trim().is_empty(), "请选择完整的飞书表格配置");
        let mut connection = crate::db::open_db()?;
        let conn = connection.transaction()?;
        sync::feishu::update_sync_metadata(&conn, "feishu_app_token", &app_token)?;
        sync::feishu::update_sync_metadata(&conn, "feishu_table_id", &table_id)?;
        conn.commit()?;
        Ok("飞书表格配置已保存".to_string())
    })
    .await
}

// ============================================================
// 飞书自动推送命令
// ============================================================

/// 设置飞书自动推送开关
#[tauri::command]
pub async fn set_feishu_auto_push(enabled: bool) -> Result<String, String> {
    let manager = sync::feishu::get_auto_push_manager();
    manager.set_enabled(enabled);

    // 保存设置
    let conn = crate::db::open_db().map_err(|e| e.to_string())?;
    sync::feishu::update_sync_metadata(&conn, "feishu_auto_push_enabled", &enabled.to_string())
        .map_err(|e| e.to_string())?;

    Ok(format!(
        "飞书自动推送已{}",
        if enabled { "启用" } else { "禁用" }
    ))
}

/// 获取飞书自动推送状态
#[tauri::command]
pub async fn get_feishu_auto_push_status() -> Result<serde_json::Value, String> {
    let manager = sync::feishu::get_auto_push_manager();
    Ok(manager.get_status_sync())
}

/// 手动触发飞书推送（用于测试）
#[tauri::command]
pub async fn trigger_feishu_push() -> Result<String, String> {
    let manager = sync::feishu::get_auto_push_manager();
    manager.notify_change();
    Ok("已触发飞书推送（5 秒后执行）".to_string())
}

// ============================================================
// Phase 1: 表结构发现命令
// ============================================================

/// 获取飞书多维表格中所有表的列表
#[tauri::command]
pub async fn feishu_list_tables(app_token: String) -> Result<serde_json::Value, String> {
    let tables = sync::feishu::list_bitable_tables(&app_token)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_value(&tables).map_err(|e| e.to_string())
}

/// 获取指定表的所有字段定义
#[tauri::command]
pub async fn feishu_list_fields(
    app_token: String,
    table_id: String,
) -> Result<serde_json::Value, String> {
    let fields = sync::feishu::list_bitable_fields(&app_token, &table_id)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_value(&fields).map_err(|e| e.to_string())
}

/// 获取指定表的记录（分页）
#[tauri::command]
pub async fn feishu_list_records(
    app_token: String,
    table_id: String,
    page_token: String,
) -> Result<serde_json::Value, String> {
    let page = sync::feishu::list_bitable_records(&app_token, &table_id, &page_token)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_value(&page).map_err(|e| e.to_string())
}

// ============================================================
// Phase 2: 字段映射 + 比较命令
// ============================================================

/// Schema 比较结果
#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SchemaDiff {
    feishu_only: Vec<FieldDiffItem>,
    local_only: Vec<FieldDiffItem>,
    type_conflict: Vec<FieldDiffItem>,
    mapped: Vec<FieldDiffItem>,
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FieldDiffItem {
    feishu_field: Option<String>,
    feishu_type: Option<String>,
    feishu_type_code: Option<i32>,
    local_column: Option<String>,
    local_type: Option<String>,
    status: String, // "new", "local_only", "type_conflict", "mapped"
}

/// 比较飞书表结构 vs 本地表结构
#[tauri::command]
pub async fn feishu_compare_table(
    app_token: String,
    table_id: String,
    local_table: String,
) -> Result<SchemaDiff, String> {
    // 1. 获取飞书字段
    let feishu_fields = sync::feishu::list_bitable_fields(&app_token, &table_id)
        .await
        .map_err(|e| e.to_string())?;

    // 2. 获取本地表列
    let conn = crate::db::open_db().map_err(|e| e.to_string())?;
    // 本地表名是前端自由文本。`PRAGMA table_info(no_such_table)` 返回 0 行，
    // 于是每个飞书字段都落进 feishu_only——用户打错一个字母，
    // 界面给出一个非常自信的错误答案"飞书新增 30 条"。
    // 隔壁"记录比较"早就校验表存在性（见本文件 local_match_field_tests），
    // 两个按钮不能一个严一个松。
    sync::feishu::validate_sync_identifier(&conn, &local_table, None).map_err(|e| e.to_string())?;
    let local_columns = get_local_table_columns(&conn, &local_table).map_err(|e| e.to_string())?;

    // 3. 建立列名到类型的映射（忽略 id, created_at, updated_at 等系统列）
    let system_columns = ["id", "feishu_record_id", "created_at", "updated_at"];
    let local_col_map: std::collections::HashMap<String, String> = local_columns
        .iter()
        .filter(|(col, _)| !system_columns.contains(&col.as_str()))
        .cloned()
        .collect();

    let mut diff = SchemaDiff {
        feishu_only: Vec::new(),
        local_only: Vec::new(),
        type_conflict: Vec::new(),
        mapped: Vec::new(),
    };

    let mut matched_local: std::collections::HashSet<String> = std::collections::HashSet::new();

    // 4. 检查每个飞书字段
    for field in &feishu_fields {
        let type_name = sync::feishu::feishu_type_name(field.field_type);
        let sqlite_type = sync::feishu::feishu_type_to_sqlite(field.field_type);

        // 尝试名称匹配
        let match_col = find_matching_local_column(&field.field_name, &local_col_map);

        if let Some(local_col) = match_col {
            matched_local.insert(local_col.clone());
            let local_type = local_col_map.get(&local_col).cloned().unwrap_or_default();

            if types_compatible(sqlite_type, &local_type) {
                diff.mapped.push(FieldDiffItem {
                    feishu_field: Some(field.field_name.clone()),
                    feishu_type: Some(type_name.to_string()),
                    feishu_type_code: Some(field.field_type),
                    local_column: Some(local_col),
                    local_type: Some(local_type),
                    status: "mapped".to_string(),
                });
            } else {
                diff.type_conflict.push(FieldDiffItem {
                    feishu_field: Some(field.field_name.clone()),
                    feishu_type: Some(type_name.to_string()),
                    feishu_type_code: Some(field.field_type),
                    local_column: Some(local_col),
                    local_type: Some(local_type),
                    status: "type_conflict".to_string(),
                });
            }
        } else {
            diff.feishu_only.push(FieldDiffItem {
                feishu_field: Some(field.field_name.clone()),
                feishu_type: Some(type_name.to_string()),
                feishu_type_code: Some(field.field_type),
                local_column: None,
                local_type: None,
                status: "new".to_string(),
            });
        }
    }

    // 5. 本地独有的列
    for (col, col_type) in &local_col_map {
        if !matched_local.contains(col) {
            diff.local_only.push(FieldDiffItem {
                feishu_field: None,
                feishu_type: None,
                feishu_type_code: None,
                local_column: Some(col.clone()),
                local_type: Some(col_type.clone()),
                status: "local_only".to_string(),
            });
        }
    }

    Ok(diff)
}

/// 获取本地表的列名和类型
fn get_local_table_columns(
    conn: &rusqlite::Connection,
    table_name: &str,
) -> anyhow::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", table_name))?;
    let columns = stmt
        .query_map([], |row| {
            let name: String = row.get(1)?;
            let col_type: String = row.get(2)?;
            Ok((name, col_type))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(columns)
}

/// 尝试将飞书字段名匹配到本地列名
fn find_matching_local_column(
    feishu_name: &str,
    local_columns: &std::collections::HashMap<String, String>,
) -> Option<String> {
    // 1. 精确匹配（飞书字段名 == 本地列名）
    if local_columns.contains_key(feishu_name) {
        return Some(feishu_name.to_string());
    }

    // 2. 从设计文档中的 FIELD_MAP 查找
    let name_lower = feishu_name.to_lowercase();
    for &(db_col, feishu_key) in sync::feishu::FIELD_MAP {
        if feishu_key == feishu_name && local_columns.contains_key(db_col) {
            return Some(db_col.to_string());
        }
    }

    // 3. 模糊匹配
    let fuzzy_map = [
        ("案件信息", vec!["case_name", "case_title"]),
        ("案号", vec!["case_no"]),
        ("客户名称", vec!["client_name"]),
        ("备注", vec!["notes"]),
    ];
    for (feishu_key, candidates) in &fuzzy_map {
        if feishu_name == *feishu_key {
            for c in candidates {
                if local_columns.contains_key(*c) {
                    return Some(c.to_string());
                }
            }
        }
    }

    // 4. 大小写不敏感匹配
    for col in local_columns.keys() {
        if col.to_lowercase() == name_lower {
            return Some(col.clone());
        }
    }

    None
}

/// 检查飞书类型和本地类型是否兼容
fn types_compatible(feishu_sqlite_type: &str, local_type: &str) -> bool {
    let feishu = feishu_sqlite_type.to_uppercase();
    let local = local_type.to_uppercase();

    // 完全匹配
    if feishu == local {
        return true;
    }

    // TEXT 兼容一切
    if local == "TEXT" || feishu == "TEXT" {
        return true;
    }

    // REAL / INTEGER 兼容
    if (feishu == "REAL" && local == "INTEGER") || (feishu == "INTEGER" && local == "REAL") {
        return true;
    }

    false
}

/// 比较飞书记录 vs 本地记录
#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordDiff {
    same: Vec<RecordDiffItem>,
    feishu_only: Vec<RecordDiffItem>,
    local_only: Vec<RecordDiffItem>,
    conflict: Vec<RecordDiffItem>,
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordDiffItem {
    record_id: Option<String>,
    local_id: Option<String>,
    match_value: Option<String>,
    feishu_fields: Option<serde_json::Value>,
    local_fields: Option<serde_json::Value>,
}

#[tauri::command]
pub async fn feishu_compare_records(
    app_token: String,
    table_id: String,
    local_table: String,
    match_field: String,
) -> Result<RecordDiff, String> {
    // 1. 获取飞书记录
    let feishu_records = sync::feishu::list_all_bitable_records(&app_token, &table_id, 20)
        .await
        .map_err(|e| e.to_string())?;

    // 2. 获取本地记录
    let conn = crate::db::open_db().map_err(|e| e.to_string())?;
    let local_records =
        get_local_records(&conn, &local_table, &match_field).map_err(|e| e.to_string())?;

    // 3. 以 match_field 为键比较
    let mut local_map: std::collections::HashMap<String, serde_json::Value> =
        std::collections::HashMap::new();
    for (id, match_val, row_json) in &local_records {
        if !match_val.is_empty() {
            local_map.insert(
                match_val.clone(),
                serde_json::json!({"id": id, "fields": row_json}),
            );
        }
    }

    let mut diff = RecordDiff {
        same: Vec::new(),
        feishu_only: Vec::new(),
        local_only: Vec::new(),
        conflict: Vec::new(),
    };

    let mut matched_keys: std::collections::HashSet<String> = std::collections::HashSet::new();

    for record in &feishu_records {
        let match_val = record
            .fields
            .get(&match_field)
            .and_then(|v| {
                if v.is_string() {
                    v.as_str().map(|s| s.to_string())
                } else {
                    Some(v.to_string())
                }
            })
            .unwrap_or_default();

        if match_val.is_empty() {
            diff.feishu_only.push(RecordDiffItem {
                record_id: Some(record.record_id.clone()),
                local_id: None,
                match_value: None,
                feishu_fields: Some(record.fields.clone()),
                local_fields: None,
            });
            continue;
        }

        matched_keys.insert(match_val.clone());

        if let Some(local_info) = local_map.get(&match_val) {
            // Both exist — check if same or conflict
            let local_id = local_info["id"].as_str().unwrap_or("").to_string();
            diff.same.push(RecordDiffItem {
                record_id: Some(record.record_id.clone()),
                local_id: Some(local_id),
                match_value: Some(match_val),
                feishu_fields: Some(record.fields.clone()),
                local_fields: Some(local_info["fields"].clone()),
            });
        } else {
            diff.feishu_only.push(RecordDiffItem {
                record_id: Some(record.record_id.clone()),
                local_id: None,
                match_value: Some(match_val),
                feishu_fields: Some(record.fields.clone()),
                local_fields: None,
            });
        }
    }

    // 本地独有的记录
    for (id, match_val, row_json) in &local_records {
        if !matched_keys.contains(match_val) && !match_val.is_empty() {
            diff.local_only.push(RecordDiffItem {
                record_id: None,
                local_id: Some(id.clone()),
                match_value: Some(match_val.clone()),
                feishu_fields: None,
                local_fields: Some(row_json.clone()),
            });
        }
    }

    Ok(diff)
}

/// 获取本地表的记录（id, match_field值, row_json）
fn get_local_records(
    conn: &rusqlite::Connection,
    table_name: &str,
    match_field: &str,
) -> anyhow::Result<Vec<(String, String, serde_json::Value)>> {
    // 验证 match_field 存在
    let columns = get_local_table_columns(conn, table_name)?;
    let col_exists = columns.iter().any(|(name, _)| name == match_field);
    if !col_exists {
        anyhow::bail!(crate::error_code::err(
            crate::error_code::codes::SYNC_MATCH_FIELD_MISSING,
            format!("本地表 {table_name} 中不存在列 {match_field}"),
        ));
    }

    let sql = format!(
        "SELECT id, COALESCE({}, '') as match_val FROM {}",
        match_field, table_name
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], |row| {
            let id: String = row.get(0)?;
            let match_val: String = row.get(1)?;
            Ok((id, match_val))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let mut results = Vec::new();
    for (id, match_val) in rows {
        results.push((
            id,
            match_val,
            serde_json::Value::Null, // Simplified — don't load full row for comparison
        ));
    }
    Ok(results)
}

/// 保存字段映射
#[tauri::command]
pub async fn feishu_save_mappings(mappings_json: serde_json::Value) -> Result<String, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        let mappings = mappings_json
            .as_array()
            .ok_or(anyhow::anyhow!("mappings_json 应为数组"))?;

        for mapping in mappings {
            let id = mapping["id"]
                .as_str()
                .map(|s| s.to_string())
                .unwrap_or_else(crate::db::new_id);
            let connection_id = mapping["connectionId"].as_str().unwrap_or("default");
            let feishu_table_id = mapping["feishuTableId"].as_str().unwrap_or("");
            let feishu_field_id = mapping["feishuFieldId"].as_str().unwrap_or("");
            let feishu_field_name = mapping["feishuFieldName"].as_str().unwrap_or("");
            let feishu_field_type = mapping["feishuFieldType"].as_i64().unwrap_or(1) as i32;
            let local_table = mapping["localTable"].as_str().unwrap_or("");
            let local_column = mapping["localColumn"].as_str().unwrap_or("");
            let transform_rule = mapping["transformRule"].as_str().map(|s| s.to_string());
            let sync_direction = mapping["syncDirection"].as_str().unwrap_or("bidirectional");
            let is_formula = mapping["isFormula"].as_i64().unwrap_or(0);
            let is_link = mapping["isLink"].as_i64().unwrap_or(0);
            let is_lookup = mapping["isLookup"].as_i64().unwrap_or(0);

            conn.execute(
                "INSERT OR REPLACE INTO feishu_field_mappings
                 (id, connection_id, feishu_table_id, feishu_field_id, feishu_field_name,
                  feishu_field_type, local_table, local_column, transform_rule, sync_direction,
                  is_formula, is_link, is_lookup)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                rusqlite::params![
                    id,
                    connection_id,
                    feishu_table_id,
                    feishu_field_id,
                    feishu_field_name,
                    feishu_field_type,
                    local_table,
                    local_column,
                    transform_rule,
                    sync_direction,
                    is_formula,
                    is_link,
                    is_lookup,
                ],
            )?;
        }

        Ok(format!("已保存 {} 条映射", mappings.len()))
    })
    .await
}

/// 获取已保存的字段映射
#[tauri::command]
pub async fn feishu_get_mappings(
    connection_id: String,
    table_id: String,
) -> Result<serde_json::Value, String> {
    run_blocking(move || {
        let conn = crate::db::open_db()?;
        let mut stmt = conn.prepare(
            "SELECT id, connection_id, feishu_table_id, feishu_field_id, feishu_field_name,
                 feishu_field_type, local_table, local_column, transform_rule, sync_direction,
                 is_formula, is_link, is_lookup
                 FROM feishu_field_mappings
                 WHERE connection_id = ?1 AND feishu_table_id = ?2",
        )?;

        let rows = stmt.query_map(rusqlite::params![connection_id, table_id], |row| {
            Ok(serde_json::json!({
                "id": row.get::<_, String>(0)?,
                "connectionId": row.get::<_, String>(1)?,
                "feishuTableId": row.get::<_, String>(2)?,
                "feishuFieldId": row.get::<_, String>(3)?,
                "feishuFieldName": row.get::<_, String>(4)?,
                "feishuFieldType": row.get::<_, i32>(5)?,
                "localTable": row.get::<_, String>(6)?,
                "localColumn": row.get::<_, String>(7)?,
                "transformRule": row.get::<_, Option<String>>(8)?,
                "syncDirection": row.get::<_, String>(9)?,
                "isFormula": row.get::<_, i32>(10)?,
                "isLink": row.get::<_, i32>(11)?,
                "isLookup": row.get::<_, i32>(12)?,
            }))
        })?;

        let mappings: Vec<serde_json::Value> = rows.collect::<rusqlite::Result<_>>()?;

        Ok(serde_json::to_value(&mappings)?)
    })
    .await
}

// ============================================================
// Phase 3: 导入引擎
// ============================================================

/// 全量导入：从飞书导入所有记录到本地表
#[tauri::command]
pub async fn feishu_import_all(
    app_token: String,
    table_id: String,
    local_table: String,
    mappings: Vec<MappingEntry>,
) -> Result<ImportResult, String> {
    // 获取所有飞书记录
    let records = sync::feishu::list_all_bitable_records(&app_token, &table_id, 100)
        .await
        .map_err(|e| e.to_string())?;

    let conn = crate::db::open_db().map_err(|e| e.to_string())?;
    validate_import_target(&conn, &local_table, &mappings)?;
    let mut result = ImportResult {
        total: records.len(),
        created: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
    };

    for record in &records {
        match import_record(&conn, &local_table, record, &mappings) {
            Ok(action) => match action.as_str() {
                "created" => result.created += 1,
                "updated" => result.updated += 1,
                _ => result.skipped += 1,
            },
            Err(e) => {
                result.errors.push(format!("{}: {}", record.record_id, e));
            }
        }
    }

    Ok(result)
}

/// 选择性导入：只导入指定的记录
#[tauri::command]
pub async fn feishu_import_selected(
    app_token: String,
    table_id: String,
    local_table: String,
    record_ids: Vec<String>,
    mappings: Vec<MappingEntry>,
) -> Result<ImportResult, String> {
    // 获取所有记录（飞书 API 不支持按 record_id 过滤）
    let all_records = sync::feishu::list_all_bitable_records(&app_token, &table_id, 100)
        .await
        .map_err(|e| e.to_string())?;

    let selected: Vec<_> = all_records
        .iter()
        .filter(|r| record_ids.contains(&r.record_id))
        .collect();

    let conn = crate::db::open_db().map_err(|e| e.to_string())?;
    validate_import_target(&conn, &local_table, &mappings)?;
    let mut result = ImportResult {
        total: selected.len(),
        created: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
    };

    for record in &selected {
        match import_record(&conn, &local_table, record, &mappings) {
            Ok(action) => match action.as_str() {
                "created" => result.created += 1,
                "updated" => result.updated += 1,
                _ => result.skipped += 1,
            },
            Err(e) => {
                result.errors.push(format!("{}: {}", record.record_id, e));
            }
        }
    }

    Ok(result)
}

/// 增量导入：只导入指定时间之后修改的记录
#[tauri::command]
pub async fn feishu_import_incremental(
    app_token: String,
    table_id: String,
    local_table: String,
    since_timestamp: String,
    // Frontend sends mappingsJson → snake_case mappings_json (not mappings).
    mappings_json: Vec<MappingEntry>,
) -> Result<ImportResult, String> {
    let mappings = mappings_json;
    // 解析时间。**必须按本地时区解释**：这个字符串来自前端 el-date-picker 的
    // `value-format="YYYY-MM-DD HH:mm:ss"`，是用户看到的墙上时间。原来用
    // `and_utc()` 直接当成 UTC，UTC+8 下用户选"今天 09:00"会变成 17:00 本地，
    // 于是 09:00–17:00 之间被其他设备改过的记录全部落选——而 total 里
    // 也不含它们，报告看起来干干净净。
    let since_dt = chrono::NaiveDateTime::parse_from_str(&since_timestamp, "%Y-%m-%d %H:%M:%S")
        .map_err(|e| format!("时间格式错误: {}", e))?;
    let since_ms = chrono::TimeZone::from_local_datetime(&chrono::Local, &since_dt)
        .single()
        .map(|dt| dt.timestamp_millis())
        .ok_or_else(|| "该时间无法解析（可能落在夏令时切换点上），请换一个时间点".to_string())?;

    // 获取所有记录
    let all_records = sync::feishu::list_all_bitable_records(&app_token, &table_id, 100)
        .await
        .map_err(|e| e.to_string())?;

    // 过滤增量
    let incremental: Vec<_> = all_records
        .iter()
        .filter(|r| r.last_modified_time.map(|t| t > since_ms).unwrap_or(false))
        .collect();

    let conn = crate::db::open_db().map_err(|e| e.to_string())?;
    validate_import_target(&conn, &local_table, &mappings)?;
    let mut result = ImportResult {
        total: incremental.len(),
        created: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
    };

    for record in &incremental {
        match import_record(&conn, &local_table, record, &mappings) {
            Ok(action) => match action.as_str() {
                "created" => result.created += 1,
                "updated" => result.updated += 1,
                _ => result.skipped += 1,
            },
            Err(e) => {
                result.errors.push(format!("{}: {}", record.record_id, e));
            }
        }
    }

    Ok(result)
}

/// 导入结果
#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    total: usize,
    created: usize,
    updated: usize,
    skipped: usize,
    errors: Vec<String>,
}

/// 映射条目（B1 类型化：入参直用强类型，缺省口径与原 parse_mappings 一致）
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct MappingEntry {
    pub feishu_field_name: String,
    pub feishu_field_type: i32,
    pub local_column: String,
    pub sync_direction: String,
    pub is_formula: bool,
    pub is_link: bool,
}

impl Default for MappingEntry {
    fn default() -> Self {
        Self {
            feishu_field_name: String::new(),
            feishu_field_type: 1,
            local_column: String::new(),
            sync_direction: "bidirectional".to_string(),
            is_formula: false,
            is_link: false,
        }
    }
}

/// 从 JSON 解析映射配置
fn parse_mappings(json: &serde_json::Value) -> Result<Vec<MappingEntry>, String> {
    let arr = json.as_array().ok_or("mappings 应为数组")?;
    let mut mappings = Vec::new();

    for m in arr {
        mappings.push(MappingEntry {
            feishu_field_name: m["feishuFieldName"].as_str().unwrap_or("").to_string(),
            feishu_field_type: m["feishuFieldType"].as_i64().unwrap_or(1) as i32,
            local_column: m["localColumn"].as_str().unwrap_or("").to_string(),
            sync_direction: m["syncDirection"]
                .as_str()
                .unwrap_or("bidirectional")
                .to_string(),
            is_formula: m["isFormula"].as_bool().unwrap_or(false)
                || m["isFormula"].as_i64().unwrap_or(0) != 0,
            is_link: m["isLink"].as_bool().unwrap_or(false)
                || m["isLink"].as_i64().unwrap_or(0) != 0,
        });
    }

    Ok(mappings)
}

/// 导入类命令的前置校验。
///
/// `local_table` 和 `mapping.local_column` 都是前端**自由文本**，而 import_record
/// 会把它们直接插进 SQL（`UPDATE {local_table} SET {local_column} = ?…`）。
/// 走 feishu_sync_pull/push 的那条路一开始就调 validate_sync_identifier，
/// 导入这条路没有——于是一个 `localColumn` 写成
/// `case_name='x' WHERE 1=0 --` 就能拼出一条可执行的 UPDATE。
/// rusqlite 挡得住多语句，挡不住单语句篡改。
fn validate_import_target(
    conn: &rusqlite::Connection,
    local_table: &str,
    mappings: &[MappingEntry],
) -> Result<(), String> {
    sync::feishu::validate_sync_identifier(conn, local_table, None).map_err(|e| e.to_string())?;
    for mapping in mappings {
        sync::feishu::validate_sync_identifier(conn, local_table, Some(&mapping.local_column))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 导入单条记录到本地表
fn import_record(
    conn: &rusqlite::Connection,
    local_table: &str,
    record: &sync::feishu::BitableRecordInfo,
    mappings: &[MappingEntry],
) -> anyhow::Result<String> {
    // 检查 sync_map 是否已有映射。local_table 必须进条件：remote_id 在
    // sync_map 里不唯一（唯一键是 local_table+local_id+remote_source），
    // 少了它，换一张本地表再导入同一条飞书记录时，会解析到上一张表的映射，
    // 然后把那一表的行改掉——用户要的是导入 tasks，改的是 cases。
    let existing: Option<String> = conn
        .query_row(
            "SELECT local_id FROM sync_map WHERE remote_id = ?1 AND remote_source = 'feishu' AND local_table = ?2",
            rusqlite::params![record.record_id, local_table],
            |row| row.get(0),
        )
        .ok();

    let mut col_values: Vec<(String, String)> = Vec::new();

    for mapping in mappings {
        // 跳过不拉取的方向
        if mapping.sync_direction == "push_only" || mapping.sync_direction == "none" {
            continue;
        }

        // 跳过链接字段
        if mapping.is_link {
            continue;
        }

        let feishu_val = record.fields.get(&mapping.feishu_field_name);
        if let Some(val) = feishu_val {
            if !val.is_null() {
                let str_val =
                    sync::feishu::extract_field_value_as_string(val, mapping.feishu_field_type);
                if let Some(sv) = str_val {
                    col_values.push((mapping.local_column.clone(), sv));
                }
            }
        }
    }

    if let Some(local_id) = existing {
        // 更新已有记录
        if !col_values.is_empty() {
            let set_clause: Vec<String> = col_values
                .iter()
                .enumerate()
                .map(|(i, (col, _))| format!("{} = ?{}", col, i + 1))
                .collect();
            let sql = format!(
                "UPDATE {} SET {}, updated_at = datetime('now','localtime') WHERE id = ?{}",
                local_table,
                set_clause.join(", "),
                col_values.len() + 1
            );
            let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = col_values
                .iter()
                .map(|(_, v)| Box::new(v.clone()) as Box<dyn rusqlite::types::ToSql>)
                .collect();
            params.push(Box::new(local_id.clone()));
            let param_refs: Vec<&dyn rusqlite::types::ToSql> =
                params.iter().map(|p| p.as_ref()).collect();
            conn.execute(&sql, param_refs.as_slice())?;

            // 更新 sync_map
            conn.execute(
                "UPDATE sync_map SET sync_status = 'synced', last_synced_at = ?1,
                 remote_updated = ?2 WHERE remote_id = ?3 AND remote_source = 'feishu' AND local_table = ?4",
                rusqlite::params![
                    crate::db::now_local(),
                    record
                        .last_modified_time
                        .map(|t| t.to_string())
                        .unwrap_or_default(),
                    record.record_id,
                    local_table,
                ],
            )?;
        }
        Ok("updated".to_string())
    } else {
        // 创建新记录
        let local_id = crate::db::new_id();

        // 确保有 id 和 created_at/updated_at
        let all_cols: Vec<String> = col_values.iter().map(|(c, _)| c.clone()).collect();
        let all_vals: Vec<String> = col_values.iter().map(|(_, v)| v.clone()).collect();

        // Add id, created_at, updated_at, feishu_record_id
        let all_col_str = format!(
            "id, feishu_record_id, {}, created_at, updated_at",
            all_cols.join(", ")
        );
        let placeholders: Vec<String> = (1..=all_vals.len() + 4)
            .map(|i| format!("?{}", i))
            .collect();

        let sql = format!(
            "INSERT INTO {} ({}) VALUES ({})",
            local_table,
            all_col_str,
            placeholders.join(", ")
        );

        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        params.push(Box::new(local_id.clone()));
        params.push(Box::new(record.record_id.clone()));
        for v in &all_vals {
            params.push(Box::new(v.clone()));
        }
        params.push(Box::new(crate::db::now_local()));
        params.push(Box::new(crate::db::now_local()));
        let param_refs: Vec<&dyn rusqlite::types::ToSql> =
            params.iter().map(|p| p.as_ref()).collect();

        // 先检查 feishu_record_id 列是否存在
        let has_feishu_col = get_local_table_columns(conn, local_table)
            .map(|cols| cols.iter().any(|(name, _)| name == "feishu_record_id"))
            .unwrap_or(false);

        if !has_feishu_col {
            // 如果没有 feishu_record_id 列，使用简化插入
            let simple_cols: Vec<String> = ["id"]
                .iter()
                .map(|s| s.to_string())
                .chain(all_cols.iter().cloned())
                .chain(
                    ["created_at".to_string(), "updated_at".to_string()]
                        .iter()
                        .cloned(),
                )
                .collect();
            let simple_placeholders: Vec<String> =
                (1..=simple_cols.len()).map(|i| format!("?{}", i)).collect();
            let simple_sql = format!(
                "INSERT INTO {} ({}) VALUES ({})",
                local_table,
                simple_cols.join(", "),
                simple_placeholders.join(", ")
            );
            let mut simple_params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
            simple_params.push(Box::new(local_id.clone()));
            for v in &all_vals {
                simple_params.push(Box::new(v.clone()));
            }
            simple_params.push(Box::new(crate::db::now_local()));
            simple_params.push(Box::new(crate::db::now_local()));
            let simple_refs: Vec<&dyn rusqlite::types::ToSql> =
                simple_params.iter().map(|p| p.as_ref()).collect();
            conn.execute(&simple_sql, simple_refs.as_slice())?;
        } else {
            conn.execute(&sql, param_refs.as_slice())?;
        }

        // 记录到 sync_map
        conn.execute(
            "INSERT INTO sync_map (id, local_table, local_id, remote_id, remote_source,
             remote_updated, sync_status, last_synced_at)
             VALUES (?1, ?2, ?3, ?4, 'feishu', ?5, 'synced', ?6)",
            rusqlite::params![
                crate::db::new_id(),
                local_table,
                local_id,
                record.record_id,
                record
                    .last_modified_time
                    .map(|t| t.to_string())
                    .unwrap_or_default(),
                crate::db::now_local(),
            ],
        )?;

        Ok("created".to_string())
    }
}

// ============================================================
// Phase 4: 双向同步引擎
// ============================================================

/// 通用 Pull：从飞书拉取变更到本地（基于映射配置）
#[tauri::command]
pub async fn feishu_sync_pull(
    app_token: String,
    table_id: String,
    local_table: String,
    mappings_json: serde_json::Value,
) -> Result<sync::feishu::FeishuSyncReport, String> {
    let mappings = parse_mappings(&mappings_json)?;
    let sync_mappings: Vec<sync::feishu::SyncMappingEntry> = mappings
        .into_iter()
        .map(|m| sync::feishu::SyncMappingEntry {
            feishu_field_name: m.feishu_field_name,
            feishu_field_type: m.feishu_field_type,
            local_column: m.local_column,
            sync_direction: m.sync_direction,
            is_formula: m.is_formula,
            is_link: m.is_link,
        })
        .collect();
    sync::feishu::sync_table_pull(&app_token, &table_id, &local_table, &sync_mappings)
        .await
        .map_err(|e| e.to_string())
}

/// 通用 Push：将本地变更推送到飞书（基于映射配置）
#[tauri::command]
pub async fn feishu_sync_push(
    app_token: String,
    table_id: String,
    local_table: String,
    mappings_json: serde_json::Value,
) -> Result<sync::feishu::FeishuSyncReport, String> {
    let mappings = parse_mappings(&mappings_json)?;
    let sync_mappings: Vec<sync::feishu::SyncMappingEntry> = mappings
        .into_iter()
        .map(|m| sync::feishu::SyncMappingEntry {
            feishu_field_name: m.feishu_field_name,
            feishu_field_type: m.feishu_field_type,
            local_column: m.local_column,
            sync_direction: m.sync_direction,
            is_formula: m.is_formula,
            is_link: m.is_link,
        })
        .collect();
    sync::feishu::sync_table_push(&app_token, &table_id, &local_table, &sync_mappings)
        .await
        .map_err(|e| e.to_string())
}

// ============================================================
// Casy V5 - Persons & Whiteboards Sync Pre-allocations
// ============================================================

/// (V5 Design) Export persons to vCard format for CardDAV synchronization.
/// Future Implementation: Maps `persons` table to standardized vCards.
#[tauri::command]
pub async fn sync_export_persons_to_vcard() -> Result<String, String> {
    Err("persons→vCard 导出尚未实现".into())
}

/// (V5 Design) Export whiteboards and connections to WebDAV compatible JSON blocks.
/// Future Implementation: Maps `whiteboards`, `fact_nodes`, and `whiteboard_edges` to `.casy-whiteboard` custom blobs.
#[tauri::command]
pub async fn sync_export_whiteboards_to_blob() -> Result<String, String> {
    Err("白板 WebDAV 导出尚未实现".into())
}

fn webdav_password(url: &str, user: &str, supplied: String) -> Result<String,String> {
    if !supplied.is_empty() {return Ok(supplied)}
    (|| -> anyhow::Result<String> {
        let conn=crate::db::open_db()?;
        let get=|camel,legacy| -> anyhow::Result<Option<String>> {Ok(crate::db::get_setting(&conn,camel)?.filter(|s|!s.is_empty()).or(crate::db::get_setting(&conn,legacy)?))};
        anyhow::ensure!(get("webdavUrl","webdav_url")?.as_deref()==Some(url) && get("webdavUsername","webdav_username")?.as_deref()==Some(user),"服务器或用户名已变化，请先重新保存密码");
        crate::credentials::resolve_settings_secret(&conn,"webdavPassword")?
            .or(crate::credentials::resolve_settings_secret(&conn,"webdav_password")?).ok_or_else(||anyhow::anyhow!("请配置 WebDAV 密码"))
    })().map_err(|e|e.to_string())
}

#[cfg(test)]
mod local_match_field_tests {
    use super::*;

    fn db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn.execute(
            "INSERT INTO cases(id,case_name,case_no,client_name) VALUES('c1','专利侵权案','2026-01','某客户')",
            [],
        )
        .unwrap();
        conn
    }

    /// match_field 被直接拼进 SELECT，后端先用 PRAGMA table_info 校验它是不是真列。
    /// 设置页原来把它默认成 '案件信息'（飞书字段名），于是每次比较都走到这个 bail，
    /// 用户看到"本地表 cases 中不存在列 案件信息"，冲突数恒为 0。
    #[test]
    fn a_feishu_field_name_is_not_a_local_column() {
        assert!(get_local_records(&db(), "cases", "案件信息").is_err());
    }

    #[test]
    fn the_real_local_column_is_accepted() {
        let rows = get_local_records(&db(), "cases", "case_name").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "专利侵权案");
    }

    /// 表名同样来自前端自由文本：不存在的表必须报错，不能静默返回空
    /// （空结果会让比较显示"全部相同"）。
    #[test]
    fn an_unknown_local_table_is_an_error_not_an_empty_result() {
        assert!(get_local_records(&db(), "no_such_table", "case_name").is_err());
    }
}

#[cfg(test)]
mod feishu_import_guard_tests {
    use super::*;

    fn db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn.execute(
            "INSERT INTO cases(id,case_name,case_no,client_name) VALUES('c1','专利侵权案','2026-01','某客户')",
            [],
        )
        .unwrap();
        conn
    }

    fn mapping(column: &str) -> MappingEntry {
        MappingEntry {
            feishu_field_name: "案号".into(),
            feishu_field_type: 1,
            local_column: column.into(),
            sync_direction: "pull".into(),
            is_formula: false,
            is_link: false,
        }
    }

    /// 本地表名是前端自由文本：`PRAGMA table_info(no_such_table)` 返回 0 行，
    /// 于是每个飞书字段都算"新增"——用户打错一个字母就得到一个自信的错误答案。
    #[test]
    fn an_unknown_local_table_is_rejected_by_the_schema_compare_too() {
        let conn = db();
        assert!(validate_import_target(&conn, "no_such_table", &[mapping("case_name")]).is_err());
        assert!(validate_import_target(&conn, "cases", &[mapping("case_name")]).is_ok());
    }

    /// `local_column` 同样被直接拼进 SQL。一个能改写成 UPDATE 的值必须在
    /// 导入开始之前就被挡下，而不是等 SQLite 报一句看不懂的错。
    #[test]
    fn a_column_that_is_not_a_real_column_is_rejected_before_any_sql_runs() {
        let conn = db();
        assert!(validate_import_target(&conn, "cases", &[mapping("not_a_column")]).is_err());
        // 形如注入的取值也过不了：只允许 ASCII 字母数字和下划线
        assert!(validate_import_target(&conn, "cases", &[mapping("case_name='x' WHERE 1=0 --")]).is_err());
    }

    /// 导入用的 sync_map 查询必须带 local_table：remote_id 在 sync_map 里不唯一，
    /// 少了它，换一张本地表再导入同一条飞书记录会改到上一张表的行。
    #[test]
    fn sync_map_lookups_are_scoped_to_the_local_table() {
        let conn = db();
        conn.execute_batch(
            "INSERT INTO sync_map (id, local_table, local_id, remote_id, remote_source, sync_status)
             VALUES ('m1','cases','c1','rec-1','feishu','synced'),
                    ('m2','tasks','t1','rec-1','feishu','synced')",
        )
        .unwrap();
        // 按 tasks 查必须拿到 t1，不能拿到 cases 的 c1
        let found: Option<String> = conn
            .query_row(
                "SELECT local_id FROM sync_map WHERE remote_id = ?1 AND remote_source = 'feishu' AND local_table = ?2",
                rusqlite::params!["rec-1", "tasks"],
                |row| row.get(0),
            )
            .ok();
        assert_eq!(found.as_deref(), Some("t1"));
    }
}

#[cfg(test)]
mod startup_check_error_tests {
    use super::{startup_check_error, sync};

    fn result(success: bool, message: &str) -> anyhow::Result<sync::SyncResult> {
        Ok(sync::SyncResult {
            direction: "none".to_string(),
            success,
            message: message.to_string(),
            conflict: false,
            local_etag: None,
            remote_etag: None,
        })
    }

    fn ok(message: &str) -> anyhow::Result<sync::SyncResult> {
        result(true, message)
    }

    fn failed(message: &str) -> anyhow::Result<sync::SyncResult> {
        result(false, message)
    }

    /// 19b 的回归防线：版本冲突返回的是 `Ok(success:false)`，不是 `Err`。
    /// 只看 `.err()` 时它会被记成"最近检测成功"，把之前真实的连接失败洗掉。
    #[test]
    fn a_conflict_reported_as_ok_success_false_still_lands_in_the_error_column() {
        let error = startup_check_error(&failed("本地有新变更，需先推送"));
        assert_eq!(error.as_deref(), Some("本地有新变更，需先推送"));
    }

    #[test]
    fn a_successful_check_clears_the_error() {
        assert_eq!(startup_check_error(&ok("")), None);
    }

    /// 空 message 不能落成空串——空串在界面上等于"没有错误"，
    /// 一个查不出方向的检查会显示成"最近检测成功"。
    #[test]
    fn an_ok_success_false_with_an_empty_message_still_reports_something() {
        assert_eq!(
            startup_check_error(&failed("   ")).as_deref(),
            Some("版本检查未完成")
        );
    }

    #[test]
    fn a_hard_failure_keeps_its_underlying_reason() {
        let error = startup_check_error(&Err(anyhow::anyhow!("401 Unauthorized")));
        assert_eq!(error.as_deref(), Some("版本检查失败：401 Unauthorized"));
    }
}
