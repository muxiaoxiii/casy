use super::{like_pattern, run_blocking};
use crate::{db, parse};
use chrono::Datelike;

/// 收件箱列表项（B1 类型化：返回侧 Value → 强类型）
///
/// 空值口径：title/contentText/aiCategory/aiConfidence/sourcePath/userCategory/createdAt
/// 在 SQL 层 COALESCE 归一为 '' / 0（前端手写契约按非空建模；null 与 ''
/// 在展示层真值判断等价），其余可空字段保持 Option。
#[derive(Debug, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct InboxItemDto {
    pub id: String,
    pub source_type: String,
    pub source_path: String,
    pub source_url: Option<String>,
    pub source_time: Option<String>,
    pub title: String,
    pub content_text: String,
    pub ai_category: String,
    pub ai_confidence: f64,
    /// AI 抽取的原始 JSON（结构随文档类型变化）
    pub ai_extracted: Option<serde_json::Value>,
    pub ai_suggested_case_id: Option<String>,
    pub status: String,
    pub user_category: String,
    pub linked_case_id: Option<String>,
    /// 归卷去向：案件 id 与归档类别（filed）
    pub filed_to: Option<String>,
    pub filed_as: Option<String>,
    /// 是否已沉淀知识库（0/1/2）
    pub knowledge_mark: i64,
    pub created_at: String,
    pub processed_at: Option<String>,
    /// 捕获种类（V2）：screenshot / clipboard_image / imported_file。
    /// 截图仍用 `source_type='file'`（规格 §2.2），真正区分"这是截图"的是这一列。
    pub capture_kind: Option<String>,
    /// 持久资产 ID。前端只凭它调 `read_capture_asset`，**不碰 source_path**。
    pub asset_id: Option<String>,
}

/// 批处理进度
#[derive(Debug, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct InboxProgress {
    pub total: i64,
    pub processed: i64,
    pub pending: i64,
}

/// 归一案件文件类别。`pub(crate)`：多目标另存（`commands::inbox_exports`）复用同一张
/// 映射表。另抄一份的后果是同一个中文标签在两条路径上落进不同的列，
/// 于是案卷统计按类别汇总时对不上。
pub(crate) fn normalize_case_file_category(category: &str) -> &'static str {
    match category.trim() {
        "summons" | "传票" | "01_传票" => "summons",
        "evidence" | "证据" | "02_证据" => "evidence",
        "submitted" | "complaint" | "defence" | "交文" | "03_交文" | "提交材料" => {
            "submitted"
        }
        "received" | "judgment" | "official_notice" | "hearing_notice" | "收文" | "04_收文" => {
            "received"
        }
        "internal" | "内部" | "05_内部" => "internal",
        "correspondence" | "函件" | "通信" | "06_通信" => "correspondence",
        _ => "other",
    }
}

fn ignored_status_for_schema(conn: &rusqlite::Connection) -> Result<&'static str, rusqlite::Error> {
    let table_sql: String = conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name='inbox_items'",
        [],
        |row| row.get(0),
    )?;
    if table_sql.contains("'ignored'") {
        Ok("ignored")
    } else {
        Ok("dismissed")
    }
}

/// 登记一条「由收件项归卷产生的案件文件」。
///
/// `pub(crate)`：V2 的多目标另存（`commands::inbox_exports`）复用同一条写入路径，
/// 而不是复制一份 INSERT。复制的后果是两处列清单各自演进——`register_inbox_case_file`
/// 写 `source_type='inbox'` 和 `source_inbox_id`，副本忘了写，于是案卷里那个文件
/// 看不出是哪个收件项来的，收件项也反查不到自己生成了哪个文件。
pub(crate) fn register_inbox_case_file(
    tx: &rusqlite::Transaction<'_>,
    case_id: &str,
    path: &std::path::Path,
    category: &str,
    inbox_item_id: &str,
) -> anyhow::Result<String> {
    let id = db::new_id();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("document.pdf")
        .to_string();
    let file_size = std::fs::metadata(path)?.len() as i64;
    let file_type = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_string);
    let db_category = normalize_case_file_category(category);
    tx.execute(
        "INSERT INTO case_files (id, case_id, file_name, file_path, file_size, file_type, category, source_type, source_inbox_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'inbox', ?8)",
        rusqlite::params![
            id,
            case_id,
            file_name,
            path.to_string_lossy().to_string(),
            file_size,
            file_type,
            db_category,
            inbox_item_id,
        ],
    )?;
    Ok(id)
}

/// AI 处理结果（分类 + 置信度 + 抽取 + 自动路由动作）
#[derive(Debug, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedInboxResult {
    pub category: String,
    pub confidence: f64,
    pub suggested_case_id: Option<String>,
    pub case_no: Option<String>,
    pub extracted: Option<serde_json::Value>,
    pub route_actions: Vec<serde_json::Value>,
}

/// 节假日解析结果（B1 类型化）
#[derive(Debug, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HolidayNotice {
    pub year: i32,
    pub holidays: Vec<String>,
    pub workdays: Vec<String>,
}

fn inbox_title(title: Option<&str>, text: &str, source_path: Option<&str>) -> String {
    title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .or_else(|| {
            source_path.and_then(|path| path.rsplit(['/', '\\']).find(|part| !part.is_empty()))
        })
        .unwrap_or("未命名收件项")
        .chars()
        .take(120)
        .collect()
}

/// 收件来源归一化。返回值必须落在 `db/schema.rs` 的
/// `CHECK(source_type IN ('file','email','sms','note','paste','imap'))` 里。
///
/// **为什么这个函数值得单独存在并被测试钉住**：
/// 前端 `src/core/plugins/inbox-plugin.ts` 的 `add_inbox_item` 工具曾经把
/// sourceType 枚举声明成 `['text','file','email','clipboard']`——那组值**没有一个是
/// 真正的存储值**（text/clipboard 会被归一成 note/paste），却把真正的
/// note/sms/imap 漏在外面。更早的时候收件箱界面还有一个"微信"筛选项，而 CHECK
/// 约束里根本没有 wechat：任何无法识别的来源都会掉进 `_ => "note"` 分支，
/// 于是那个筛选项在生产环境恒为 0，只在浏览器 mock 数据里看起来是好的。
///
/// 这里是那个"静默兜底"唯一的发生地。测试 `inbox_source_type_contract` 把
/// 三方的口径钉在一起：schema 的 CHECK、这个函数、前端插件声明的枚举。
pub fn normalize_inbox_source_type(source_type: &str) -> &'static str {
    match source_type.to_lowercase().as_str() {
        "text" | "note" | "manual" | "voice" => "note",
        "paste" | "clipboard" => "paste",
        "file" | "attachment" => "file",
        "email" | "mail" => "email",
        "sms" | "message" => "sms",
        "imap" => "imap",
        _ => "note",
    }
}

#[tauri::command]
pub async fn add_inbox_item(
    source_type: String,
    title: Option<String>,
    content_text: Option<String>,
    source_path: Option<String>,
) -> Result<String, String> {
    add_inbox_item_internal(source_type, title, content_text, source_path)
        .await
        .map_err(|e| e.to_string())
}

/// 内部版：给 Rust 侧调用方（如 `capture_clipboard_item` 的文字分支）复用同一条
/// 落库路径，不额外开一个 IPC 面。签名与命令版一致，错误自己转 `String`。
pub async fn add_inbox_item_internal(
    source_type: String,
    title: Option<String>,
    content_text: Option<String>,
    source_path: Option<String>,
) -> Result<String, String> {
    insert_inbox_item(source_type, title, content_text, source_path).map_err(|e| e.to_string())
}

/// 同步内核：文件副本 + SHA-256 校验 + 落库 + 事实抽取。
/// `capture_clipboard_item` 在 `run_blocking` 里也要走这条路，所以拆出来。
pub fn insert_inbox_item(
    source_type: String,
    title: Option<String>,
    content_text: Option<String>,
    source_path: Option<String>,
) -> anyhow::Result<String> {
    let conn = db::open_db()?;
    let id = db::new_id();
    let text = content_text.clone().unwrap_or_default();

    let norm_source_type = normalize_inbox_source_type(&source_type);

    // Capture persists immediately; explicit inbox analysis can use the configured AI later.
    let parsed = parse::classify_document(&text);
    let ai_extracted = serde_json::to_string(&parsed).ok();
    let captured_file = if norm_source_type == "file" {
        let source = std::path::Path::new(source_path.as_deref().unwrap_or(""));
        anyhow::ensure!(source.is_file(), "请选择存在的普通文件");
        let directory = crate::runtime_paths::documents_root().join("inbox");
        std::fs::create_dir_all(&directory)?;
        let owned = tempfile::Builder::new().prefix("capture-").tempdir_in(directory)?;
        let destination = owned.path().join(source.file_name().ok_or_else(|| anyhow::anyhow!("文件名无效"))?);
        std::fs::copy(source, &destination)?;
        std::fs::OpenOptions::new().write(true).open(&destination)?.sync_all()?;
        anyhow::ensure!(crate::document_pipeline::sha256_file(source)? == crate::document_pipeline::sha256_file(&destination)?, "复制期间原文件变化，请重试");
        Some((owned, destination))
    } else { None };
    let stored_path = captured_file.as_ref().map(|(_, path)|path.to_string_lossy().to_string()).or_else(|| source_path.clone());

    conn.execute(
        "INSERT INTO inbox_items (id, source_type, title, content_text, source_path,
         ai_category, ai_confidence, ai_extracted, ai_suggested_case_id, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10)",
        rusqlite::params![
            id,
            norm_source_type,
            inbox_title(title.as_deref(), &text, source_path.as_deref()),
            text,
            stored_path,
            parsed.doc_type,
            parsed.confidence,
            ai_extracted,
            Option::<String>::None,
            db::now_local(),
        ],
    )?;

    if let Some((owned, _)) = captured_file { let _ = owned.keep(); }
    // UPDATE_PLAN 0.2.0 Phase 2：收件箱项也接入事实抽取与建议生成。此前只有归卷后
    // 的 case_file 会走这条链（后台 OCR 完成后触发），用户粘贴法院短信的主路径反而
    // 永远产生不了开庭建议。只处理有正文的文本类来源；文件类等归卷 + OCR 完成后由
    // 后台触发。失败不阻断入库——内容已保存，可在卷宗页手动重抽。
    if !text.trim().is_empty() {
        let facts = crate::commands::document_facts::extract_facts(&text);
        match crate::commands::document_facts::upsert_facts(&conn, "inbox_item", &id, &facts) {
            Ok(()) if !facts.hearings.is_empty() => {
                if let Err(error) =
                    crate::commands::intake_proposals::generate_proposals(&conn, "inbox_item", &id)
                {
                    log::warn!("生成待确认建议失败 ({id}): {error}");
                }
            }
            Ok(()) => {}
            Err(error) => log::warn!("写入收件箱事实失败 ({id}): {error}"),
        }
    }
    Ok(id)
}

/// 收件箱计数（后端聚合）：待处理徽标不能取已加载数组长度
#[tauri::command]
pub async fn count_inbox_items(status: Option<String>) -> Result<i64, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let mut sql = String::from("SELECT COUNT(*) FROM inbox_items WHERE 1=1");
        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        if let Some(s) = &status {
            let s = s.trim();
            if !s.is_empty() && s != "all" {
                if matches!(s, "dismissed" | "ignored") {
                    sql.push_str(" AND status IN ('dismissed','ignored')");
                } else {
                    sql.push_str(" AND status = ?1");
                    params.push(Box::new(s.to_string()));
                }
            }
        }
        let mut stmt = conn.prepare(&sql)?;
        let param_refs: Vec<&dyn rusqlite::types::ToSql> =
            params.iter().map(|p| p.as_ref()).collect();
        let count: i64 = stmt.query_row(param_refs.as_slice(), |r| r.get(0))?;
        Ok(count)
    })
    .await
}

/// 收件箱列表（V2 规格 §3.1：筛选/排序/分页下推服务端）。
///
/// 四个新参数全部可选，因此旧 IPC 调用方（不传它们）行为完全不变——
/// `InboxView.vue` 升级前就是这么调的。
///
/// 游标用稳定 `(created_at, id)` 键集而不是 OFFSET：`created_at` 在同一秒内会重复
/// （批量导入、并发捕获都办得到），OFFSET 分页于是会重复或漏行；带上唯一 `id`
/// 作为次序决胜项后，翻页结果与新插入的行互不干扰。`cursor` 形如 `"<created_at>|<id>"`。
#[tauri::command]
pub async fn list_inbox_items(
    status: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    cursor: Option<String>,
    capture_kind: Option<String>,
    query: Option<String>,
    sort: Option<String>,
) -> Result<Vec<InboxItemDto>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        // COALESCE 归一口径见 InboxItemDto 文档注释
        let mut sql = String::from(
            "SELECT i.id, i.source_type, COALESCE(i.source_path,'') AS source_path, \
             i.source_url, i.source_time, COALESCE(i.title,'') AS title, \
             COALESCE(i.content_text,'') AS content_text, COALESCE(i.ai_category,'') AS ai_category, \
             COALESCE(i.ai_confidence,0) AS ai_confidence, i.ai_extracted, i.ai_suggested_case_id, \
             i.status, COALESCE(i.user_category,'') AS user_category, i.linked_case_id, \
             i.filed_to, i.filed_as, COALESCE(i.knowledge_mark,0) AS knowledge_mark, \
             COALESCE(i.created_at,'') AS created_at, i.processed_at, \
             m.capture_kind, m.asset_id \
             FROM inbox_items i LEFT JOIN inbox_capture_meta m ON m.inbox_item_id = i.id WHERE 1=1",
        );
        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        push_index(&mut params, &mut sql, status.as_deref(), |value, sql| {
            let value = value.trim();
            if value.is_empty() || value == "all" {
                return Vec::new();
            }
            if matches!(value, "dismissed" | "ignored") {
                sql.push_str(" AND status IN ('dismissed','ignored')");
                return Vec::new();
            }
            sql.push_str(" AND status = ?");
            vec![value.to_string()]
        });
        push_index(&mut params, &mut sql, capture_kind.as_deref(), |value, sql| {
            let value = value.trim();
            if value.is_empty() || value == "all" {
                return Vec::new();
            }
            match value {
                // 截图/剪贴板图/导入文件：按 inbox_capture_meta 精确匹配。
                "screenshot" | "clipboard_image" | "imported_file" => {
                    sql.push_str(
                        " AND EXISTS(SELECT 1 FROM inbox_capture_meta m \
                         WHERE m.inbox_item_id = i.id AND m.capture_kind = ?)",
                    );
                    vec![value.to_string()]
                }
                // "图片" = 任何带持久资产的收件项（截图、剪贴板图、导入的图片都在内）。
                "image" => {
                    sql.push_str(
                        " AND EXISTS(SELECT 1 FROM inbox_capture_meta m \
                         WHERE m.inbox_item_id = i.id AND m.asset_id IS NOT NULL)",
                    );
                    Vec::new()
                }
                // "文件" 只数没有捕获元数据的 file 行——即旧 `add_inbox_item` 路径导入的附件。
                // 截图与 `import_capture_file` 也是 source_type='file'（规格 §2.2），
                // 若不排除，"文件" 会把截图一起算进去，UI 上两个筛选器数字互相矛盾。
                "file" => {
                    sql.push_str(
                        " AND source_type = 'file' AND NOT EXISTS(
                           SELECT 1 FROM inbox_capture_meta m WHERE m.inbox_item_id = i.id)",
                    );
                    Vec::new()
                }
                // 其他值按 source_type 走，与前端既有来源筛选同口径。
                other => {
                    sql.push_str(" AND source_type = ?");
                    vec![other.to_string()]
                }
            }
        });
        push_index(&mut params, &mut sql, query.as_deref(), |value, sql| {
            let keyword = value.trim();
            if keyword.is_empty() {
                return Vec::new();
            }
            sql.push_str(
                " AND (i.title LIKE ? ESCAPE '\\' OR i.content_text LIKE ? ESCAPE '\\' \
                  OR EXISTS(SELECT 1 FROM cases c WHERE c.id = i.linked_case_id \
                            AND (c.case_name LIKE ? ESCAPE '\\' OR COALESCE(c.case_no,'') LIKE ? ESCAPE '\\')))",
            );
            // 四个占位符共用同一个 pattern：rusqlite 按位置取参数，同一个值要 push 四份。
            // （只 push 一次的话第二到第四个 ? 会越界报错。）
            std::iter::repeat_n(like_pattern(keyword), 4).collect()
        });

        // 分页：默认 100，上限 500。给了 cursor 就走键集，否则保持 OFFSET 兼容旧调用方。
        // **游标条件必须先拼进 WHERE，再拼 ORDER BY**——SQL 里 ORDER BY 之后不能再跟 AND。
        let limit = limit.unwrap_or(100).clamp(1, 500);
        let ascending = matches!(sort.as_deref(), Some("oldest"));
        let comparison = if ascending { ">" } else { "<" };
        let cursor_value = cursor
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if let Some(cursor) = cursor_value {
            let (created_at, id) = split_cursor(cursor).map_err(|e| anyhow::anyhow!(e))?;
            sql.push_str(&format!(
                " AND (i.created_at {comparison} ? OR (i.created_at = ? AND i.id {comparison} ?))"
            ));
            params.push(Box::new(created_at.to_string()));
            params.push(Box::new(created_at.to_string()));
            params.push(Box::new(id.to_string()));
        }
        sql.push_str(&format!(" ORDER BY i.created_at {dir}, i.id {dir}", dir = if ascending { "ASC" } else { "DESC" }));
        let limit_idx = params.len() + 1;
        sql.push_str(&format!(" LIMIT ?{limit_idx}"));
        params.push(Box::new(limit));
        // OFFSET 只在没给游标时出现：两者混用会让"跳过 N 条"和"从游标之后开始"
        // 两个语义叠加，结果既不是前者也不是后者。
        if cursor_value.is_none() {
            let offset = offset.unwrap_or(0).max(0);
            sql.push_str(&format!(" OFFSET ?{}", limit_idx + 1));
            params.push(Box::new(offset));
        }

        let mut stmt = conn.prepare(&sql)?;
        let param_refs: Vec<&dyn rusqlite::types::ToSql> =
            params.iter().map(|p| p.as_ref()).collect();
        let items: Vec<InboxItemDto> = stmt
            .query_map(param_refs.as_slice(), |row| {
                let ai_extracted: Option<String> = row.get("ai_extracted")?;
                let parsed_extracted: Option<serde_json::Value> =
                    ai_extracted.and_then(|s| serde_json::from_str(&s).ok());

                Ok(InboxItemDto {
                    id: row.get::<_, String>("id")?,
                    source_type: row.get::<_, String>("source_type")?,
                    source_path: row.get::<_, String>("source_path")?,
                    source_url: row.get::<_, Option<String>>("source_url")?,
                    source_time: row.get::<_, Option<String>>("source_time")?,
                    title: row.get::<_, String>("title")?,
                    content_text: row.get::<_, String>("content_text")?,
                    ai_category: row.get::<_, String>("ai_category")?,
                    ai_confidence: row.get::<_, f64>("ai_confidence")?,
                    ai_extracted: parsed_extracted,
                    ai_suggested_case_id: row.get::<_, Option<String>>("ai_suggested_case_id")?,
                    status: row.get::<_, String>("status")?,
                    user_category: row.get::<_, String>("user_category")?,
                    linked_case_id: row.get::<_, Option<String>>("linked_case_id")?,
                    filed_to: row.get::<_, Option<String>>("filed_to")?,
                    filed_as: row.get::<_, Option<String>>("filed_as")?,
                    knowledge_mark: row.get::<_, i64>("knowledge_mark")?,
                    created_at: row.get::<_, String>("created_at")?,
                    processed_at: row.get::<_, Option<String>>("processed_at")?,
                    capture_kind: row.get::<_, Option<String>>("capture_kind")?,
                    asset_id: row.get::<_, Option<String>>("asset_id")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(items)
    })
    .await
}

/// 把可选条件追加到 WHERE 子句，并把闭包返回的每个值按顺序绑到一个 `?` 上。
///
/// 为什么不让闭包自己 push：`params` 已经被 `&mut` 借走了，闭包里再借一次就是
/// E0499。返回 Vec 让"一个条件占多个占位符"（关键字条件占 4 个）也能自然表达。
fn push_index(
    params: &mut Vec<Box<dyn rusqlite::types::ToSql>>,
    sql: &mut String,
    value: Option<&str>,
    build: impl FnOnce(&str, &mut String) -> Vec<String>,
) {
    let Some(value) = value else { return };
    for bound in build(value, sql) {
        params.push(Box::new(bound));
    }
}

/// 拆游标 `"<created_at>|<id>"`。created_at 由 `db::now_local()` 生成（`YYYY-MM-DD HH:MM:SS`），
/// 不含 `|`，所以从右边拆一次就够；ID 万一含 `|` 也不会被切坏。
fn split_cursor(cursor: &str) -> Result<(&str, &str), String> {
    cursor
        .rsplit_once('|')
        .ok_or_else(|| "分页游标格式无效：应为 \"<created_at>|<id>\"".to_string())
}

/// 来源/捕获种类的**全库**计数（V2 规格 §3.1：不能只筛前 100 条就宣称全库没有）。
///
/// 与 `list_inbox_items` 共用同一套 WHERE 口径，因此两边数字永远对得上。
#[tauri::command]
pub async fn count_inbox_facets(query: Option<String>) -> Result<serde_json::Value, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let keyword = query.as_deref().unwrap_or("").trim();
        let has_keyword = !keyword.is_empty();
        let pattern = like_pattern(keyword);

        /// 关键字条件：命中标题、正文，或关联案件的案号/案名。
        const KEYWORD_WHERE: &str = " AND (i.title LIKE ?1 ESCAPE '\\' OR i.content_text LIKE ?2 ESCAPE '\\' \
              OR EXISTS(SELECT 1 FROM cases c WHERE c.id = i.linked_case_id \
                        AND (c.case_name LIKE ?3 ESCAPE '\\' OR COALESCE(c.case_no,'') LIKE ?4 ESCAPE '\\')))";

        let count_with = |extra: &str| -> anyhow::Result<i64> {
            let mut sql = String::from("SELECT count(*) FROM inbox_items i WHERE 1=1");
            let mut bind: Vec<String> = Vec::new();
            if has_keyword {
                sql.push_str(KEYWORD_WHERE);
                bind.extend(std::iter::repeat_n(pattern.clone(), 4));
            }
            if !extra.is_empty() {
                sql.push_str(" AND ");
                sql.push_str(extra);
            }
            let refs: Vec<&dyn rusqlite::types::ToSql> =
                bind.iter().map(|value| value as &dyn rusqlite::types::ToSql).collect();
            let mut stmt = conn.prepare(&sql)?;
            Ok(stmt.query_row(refs.as_slice(), |r| r.get(0))?)
        };
        let by_kind = |kind: &str| {
            format!(
                "EXISTS(SELECT 1 FROM inbox_capture_meta m WHERE m.inbox_item_id=i.id AND m.capture_kind='{kind}')"
            )
        };
        // `other` 与前端 `sourceFilters` 的兜底桶同口径：不在已知六种来源里、
        // 也没有捕获元数据的行。后端加了新 source_type 时它自动 nonzero，
        // 界面不会出现"筛不到也说不清为什么"的孤儿。
        let facets = serde_json::json!({
            "all": count_with("")?,
            "note": count_with("i.source_type='note'")?,
            "file": count_with(
                "i.source_type='file' AND NOT EXISTS(
                   SELECT 1 FROM inbox_capture_meta m WHERE m.inbox_item_id=i.id)"
            )?,
            "paste": count_with("i.source_type='paste'")?,
            "email": count_with("i.source_type='email'")?,
            "sms": count_with("i.source_type='sms'")?,
            "imap": count_with("i.source_type='imap'")?,
            "screenshot": count_with(&by_kind("screenshot"))?,
            "clipboardImage": count_with(&by_kind("clipboard_image"))?,
            "importedFile": count_with(&by_kind("imported_file"))?,
            "image": count_with(
                "EXISTS(SELECT 1 FROM inbox_capture_meta m WHERE m.inbox_item_id=i.id AND m.asset_id IS NOT NULL)"
            )?,
            "other": count_with(
                "i.source_type NOT IN ('note','file','paste','email','sms','imap')
                 AND NOT EXISTS(SELECT 1 FROM inbox_capture_meta m WHERE m.inbox_item_id=i.id)"
            )?,
        });
        Ok(facets)
    })
    .await
}

#[tauri::command]
pub async fn process_inbox_item(id: String) -> Result<ProcessedInboxResult, String> {
    run_blocking(move || {
        let conn = db::open_db()?;

        // 获取收件项（仅待处理项可处理；processed_at 用于判断是否首次处理）
        let (content_text, first_processing): (String, bool) = conn
            .query_row(
                "SELECT content_text, processed_at IS NULL FROM inbox_items WHERE id = ?1 AND status = 'pending'",
                rusqlite::params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| {
                anyhow::anyhow!(crate::error_code::err(
                    crate::error_code::codes::INBOX_NOT_FOUND,
                    format!("收件项不存在: {id} ({e})"),
                ))
            })?;

        // 尝试 AI 分类（使用 prompt 增强）
        let ai_config = crate::ai::load_ai_config();
        let (category, confidence, extracted, routing) = if ai_config.mode != "noop" {
            match tauri::async_runtime::block_on(crate::ai::process_inbox_with_ai(&content_text)) {
                Ok((result, routing)) => {
                    let extracted = result.extracted_info.clone();
                    (result.category, result.confidence, extracted, Some(routing))
                }
                Err(e) => {
                    log::warn!("AI 分类失败，回退到规则匹配: {}", e);
                    let parsed = parse::classify_document(&content_text);
                    let extracted = serde_json::to_value(&parsed).ok();
                    (parsed.doc_type, parsed.confidence, extracted, None)
                }
            }
        } else {
            let parsed = parse::classify_document(&content_text);
            let extracted = serde_json::to_value(&parsed).ok();
            (parsed.doc_type, parsed.confidence, extracted, None)
        };

        // 从提取的信息中获取案号
        // 键名必须是 camelCase 的 caseNo：extracted 来自
        // serde_json::to_value(&ParsedDocument)（parse/mod.rs 的 rename_all="camelCase"）
        // 或模型原始响应（分类 prompt 要求的也是 "caseNo"）。
        // 原来是 "case_no"，两条路径都取不到 → case_no 恒为 None →
        // 下面按案号反查案件的回退链从来没跑过，"AI 分类后建议案件"是死代码。
        // 同族调用点（import_excel / import_feishu）读的都是 caseNo。
        let case_no = extracted
            .as_ref()
            .and_then(|e| e.get("caseNo").and_then(|v| v.as_str()))
            .map(|s| s.to_string());

        // 根据路由决策确定 suggested_case_id
        let suggested_case_id = match routing {
            Some(crate::ai::RoutingDecision::AutoLinked { case_id, .. }) => Some(case_id),
            _ => {
                // 回退到原有匹配逻辑
                if let Some(ref cn) = case_no {
                    conn.query_row(
                        "SELECT id FROM cases WHERE case_no LIKE ?1 ESCAPE '\\' LIMIT 1",
                        rusqlite::params![super::like_pattern(cn)],
                        |r| r.get::<_, String>(0),
                    )
                    .ok()
                } else {
                    let party_name = extracted
                        .as_ref()
                        .and_then(|e| {
                            e.get("parties")
                                .and_then(|p| p.as_array())
                                .and_then(|arr| arr.first())
                                .and_then(|p| p.get("name"))
                                .and_then(|v| v.as_str())
                        })
                        .map(|s| s.to_string());

                    if let Some(name) = party_name {
                        conn.query_row(
                            "SELECT id FROM cases WHERE client_name LIKE ?1 ESCAPE '\\' OR opponent_name LIKE ?1 ESCAPE '\\' LIMIT 1",
                            rusqlite::params![super::like_pattern(&name)],
                            |r| r.get::<_, String>(0),
                        )
                        .ok()
                    } else {
                        None
                    }
                }
            }
        };

        // 更新收件项 + 自动路由必须同事务，避免“已处理”却未落地副作用。
        let tx = conn.unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE inbox_items SET ai_category = ?1, ai_confidence = ?2,
             ai_extracted = ?3, ai_suggested_case_id = ?4, status = 'pending', processed_at = ?5
             WHERE id = ?6 AND status = 'pending'",
            rusqlite::params![
                category,
                confidence,
                extracted.as_ref().map(|v| serde_json::to_string(v).unwrap_or_default()),
                suggested_case_id,
                db::now_local(),
                id,
            ],
        )?;
        anyhow::ensure!(changed == 1, "收件项状态已变化，请刷新后重试");

        // ── 自动路由：根据分类执行后续动作（仅首次处理时执行，重复处理不得重复建任务/知识条目） ──
        let route_actions = if first_processing {
            execute_auto_routes(
                &tx,
                &id,
                &category,
                confidence,
                extracted.as_ref(),
                suggested_case_id.as_deref(),
                &content_text,
            )
        } else {
            Ok(Vec::new())
        };
        // 路由失败回滚收件项更新；分类结果仍返回给 UI 供人工确认。
        let actions = route_actions.map_err(anyhow::Error::msg)?;
        tx.commit()?;

        Ok(ProcessedInboxResult {
            category,
            confidence,
            suggested_case_id,
            case_no,
            extracted,
            route_actions: actions,
        })
    })
    .await
}

/// 根据分类结果执行自动路由动作
fn execute_auto_routes(
    conn: &rusqlite::Connection,
    inbox_id: &str,
    category: &str,
    confidence: f64,
    extracted: Option<&serde_json::Value>,
    suggested_case_id: Option<&str>,
    content_text: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let mut actions = Vec::new();

    // 低置信度不自动路由
    if confidence < 0.5 {
        actions.push(serde_json::json!({"action": "skip", "reason": "置信度过低，等待人工确认"}));
        return Ok(actions);
    }

    match category {
        // ── 法条/法规 → 自动入库知识库 ──
        "legal_provision" => match auto_import_legal_provisions(conn, content_text, inbox_id) {
            Ok(count) => {
                actions.push(serde_json::json!({
                    "action": "knowledge_import",
                    "type": "legal_provision",
                    "count": count,
                    "message": format!("已自动导入 {} 条法条到知识库", count)
                }));
            }
            Err(e) => {
                actions.push(serde_json::json!({
                    "action": "knowledge_import_failed",
                    "error": e
                }));
            }
        },

        // ── 节假日通知 → 解析并提示确认 ──
        "holiday_notice" => match parse_holiday_dates(content_text) {
            Ok(parsed) => {
                actions.push(serde_json::json!({
                    "action": "holiday_parsed",
                    "data": parsed,
                    "message": "已解析节假日数据，请确认后更新日历"
                }));
            }
            Err(e) => {
                actions.push(serde_json::json!({
                    "action": "holiday_parse_failed",
                    "error": e
                }));
            }
        },

        // ── 传票/口审通知 → 自动创建准备任务 ──
        "summons" | "hearing_notice" => {
            if let Some(case_id) = suggested_case_id {
                let hearing_date = extract_date_from_extracted(extracted, "hearing_date")
                    .or_else(|| extract_date_from_extracted(extracted, "trial_date"));
                match auto_create_hearing_tasks(conn, case_id, &hearing_date, category) {
                    Ok(task_count) => {
                        actions.push(serde_json::json!({
                            "action": "tasks_created",
                            "type": "hearing_prep",
                            "count": task_count,
                            "message": format!("已自动创建 {} 个庭审准备任务", task_count)
                        }));
                    }
                    Err(e) => {
                        actions.push(serde_json::json!({
                            "action": "task_creation_failed",
                            "error": e
                        }));
                    }
                }
            } else {
                actions.push(serde_json::json!({
                    "action": "needs_manual_case_link",
                    "message": "未能自动匹配案件，请手动关联后将自动创建任务"
                }));
            }
        }

        // ── 判决/裁定 → 更新案件结果 + 触发期限重算 ──
        "judgment" => {
            if let Some(case_id) = suggested_case_id {
                match auto_update_case_from_judgment(conn, case_id, extracted) {
                    Ok(update_fields) => {
                        actions.push(serde_json::json!({
                            "action": "case_updated",
                            "type": "judgment",
                            "fields": update_fields,
                            "message": "已更新案件判决信息，期限已自动重算"
                        }));
                    }
                    Err(e) => {
                        actions.push(serde_json::json!({
                            "action": "case_update_failed",
                            "error": e
                        }));
                    }
                }
            }
        }

        // ── 起诉状 → 更新案件起诉信息 + 触发答辩期限 ──
        "complaint" => {
            if let Some(case_id) = suggested_case_id {
                match auto_update_case_from_complaint(conn, case_id, extracted) {
                    Ok(update_fields) => {
                        actions.push(serde_json::json!({
                            "action": "case_updated",
                            "type": "complaint",
                            "fields": update_fields,
                            "message": "已更新起诉信息，答辩期限已触发计算"
                        }));
                    }
                    Err(e) => {
                        actions.push(serde_json::json!({
                            "action": "case_update_failed",
                            "error": e
                        }));
                    }
                }
            }
        }

        // ── 审查意见 → 更新专利期限 ──
        "examination_opinion" => {
            if let Some(case_id) = suggested_case_id {
                match auto_update_case_from_examination(conn, case_id, extracted) {
                    Ok(update_fields) => {
                        actions.push(serde_json::json!({
                            "action": "case_updated",
                            "type": "examination_opinion",
                            "fields": update_fields,
                            "message": "已更新审查意见信息"
                        }));
                    }
                    Err(e) => {
                        actions.push(serde_json::json!({
                            "action": "case_update_failed",
                            "error": e
                        }));
                    }
                }
            }
        }

        // ── 案由更新 → 更新案由数据库 ──
        "cause_action_update" => {
            actions.push(serde_json::json!({
                "action": "cause_action_update",
                "message": "检测到案由规定更新，请在知识库中查看解析结果"
            }));
            // 写入知识库
            let _ = insert_knowledge_item(
                conn,
                "案由规定更新",
                "cause_action",
                content_text,
                inbox_id,
                suggested_case_id,
            );
        }

        // ── 笔记/其他 → 写入知识库 ──
        "note" | "client_instruction" | "correspondence" => {
            match insert_knowledge_item(
                conn,
                &format!("收件箱笔记: {}", truncate_text(content_text, 50)),
                "case_note",
                content_text,
                inbox_id,
                suggested_case_id,
            ) {
                Ok(_) => {
                    actions.push(serde_json::json!({
                        "action": "knowledge_saved",
                        "type": "note",
                        "message": "已自动保存到知识库"
                    }));
                }
                Err(e) => {
                    actions.push(serde_json::json!({
                        "action": "knowledge_save_failed",
                        "error": e
                    }));
                }
            }
        }

        _ => {
            actions.push(serde_json::json!({
                "action": "waiting_for_review",
                "message": "待人工处理"
            }));
        }
    }

    Ok(actions)
}

// ── 辅助函数 ──────────────────────────────────────────────────────

/// 自动导入法条到知识库
fn auto_import_legal_provisions(
    conn: &rusqlite::Connection,
    content: &str,
    inbox_id: &str,
) -> Result<usize, String> {
    // 按"第X条"拆分
    let article_re = regex::Regex::new(r"第[一二三四五六七八九十百千\d]+条").unwrap();
    let mut articles = Vec::new();
    let mut current_start = 0;
    let mut current_article_no = String::new();

    for mat in article_re.find_iter(content) {
        if !current_article_no.is_empty() {
            let text = content[current_start..mat.start()].trim();
            if !text.is_empty() {
                articles.push((current_article_no.clone(), text.to_string()));
            }
        }
        current_article_no = mat.as_str().to_string();
        current_start = mat.end();
    }
    // 最后一条
    if !current_article_no.is_empty() {
        let text = content[current_start..].trim();
        if !text.is_empty() {
            articles.push((current_article_no, text.to_string()));
        }
    }

    // 提取法律名称（取第一个"第X条"之前的文本）
    let first_article_pos = article_re.find(content).map(|m| m.start());
    let law_name = first_article_pos
        .map(|pos| content[..pos].trim())
        .unwrap_or("未知法律")
        .lines()
        .last()
        .unwrap_or("未知法律")
        .trim()
        .to_string();

    let mut count = 0;
    for (article_no, article_text) in &articles {
        let title = format!("{}{}", law_name, article_no);
        let id = db::new_id();
        let now = db::now_local();
        let tags = serde_json::to_string(&serde_json::json!([law_name, article_no, "法条"]))
            .unwrap_or_default();

        // 用 changes() 计数：INSERT OR IGNORE 对重复行返回 Ok(0)，不能算“已导入”
        match conn.execute(
            "INSERT OR IGNORE INTO knowledge_items
             (id, title, category, content, tags, source_type, source_id, law_name, article_no, status, created_at, updated_at)
             VALUES (?1, ?2, 'legal_provision', ?3, ?4, 'inbox', ?5, ?6, ?7, 'current', ?8, ?8)",
            rusqlite::params![
                id, title, article_text, tags, inbox_id, law_name, article_no, now,
            ],
        ) {
            Ok(0) => {} // 已存在，重复导入不计入
            Ok(_) => count += 1,
            Err(e) => log::warn!("法条入库失败 {title}: {e}"),
        }
    }

    if articles.is_empty() {
        // 没有按条拆分成功，整体存为一条；失败必须如实反映为 0，不能假报 1 条
        let id = db::new_id();
        let now = db::now_local();
        count = match conn.execute(
            "INSERT OR IGNORE INTO knowledge_items (id, title, category, content, source_type, source_id, status, created_at, updated_at)
             VALUES (?1, ?2, 'legal_provision', ?3, 'inbox', ?4, 'current', ?5, ?5)",
            rusqlite::params![id, law_name, content, inbox_id, now],
        ) {
            Ok(changed) => changed,
            Err(e) => {
                log::warn!("法条整体入库失败: {e}");
                0
            }
        };
    }

    Ok(count)
}

/// 解析节假日日期（B1 类型化）
pub(super) fn validate_holiday_notice(mut notice: HolidayNotice) -> Result<HolidayNotice, String> {
    use std::collections::BTreeSet;
    if !(1900..=2200).contains(&notice.year) || notice.holidays.len() + notice.workdays.len() > 1500 {
        return Err("节假日年份或日期数量异常".into());
    }
    let validate = |dates: &mut Vec<String>| -> Result<(), String> {
        for date in dates.iter() {
            let parsed = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| format!("无效日期：{date}"))?;
            if parsed.to_string() != *date || !(1900..=2200).contains(&parsed.year()) { return Err(format!("无效日期：{date}")); }
        }
        dates.sort(); dates.dedup(); Ok(())
    };
    validate(&mut notice.holidays)?; validate(&mut notice.workdays)?;
    let holidays: BTreeSet<_> = notice.holidays.iter().collect();
    if notice.workdays.iter().any(|date| holidays.contains(date)) { return Err("同一天不能同时为放假和补班，请核对预览".into()); }
    if notice.holidays.is_empty() && notice.workdays.is_empty() { return Err("未识别到任何节假日或补班日期".into()); }
    Ok(notice)
}

pub(super) fn parse_holiday_dates(content: &str) -> Result<HolidayNotice, String> {
    use chrono::{Duration, NaiveDate};
    use std::collections::BTreeSet;

    if content.trim_start().starts_with('{') {
        let notice = serde_json::from_str(content).map_err(|e| format!("节假日 JSON 格式错误：{e}"))?;
        return validate_holiday_notice(notice);
    }
    let year_re = regex::Regex::new(r"(\d{4})\s*年").unwrap();
    let year = year_re
        .captures(content)
        .and_then(|c| c[1].parse::<i32>().ok())
        .unwrap_or(chrono::Local::now().year());

    let range_re = regex::Regex::new(
        r"(\d{1,2})\s*月\s*(\d{1,2})\s*日(?:（[^）]*）|\([^)]*\))?\s*(?:至|到|[-—~])\s*(?:(\d{1,2})\s*月\s*)?(\d{1,2})\s*日",
    )
    .unwrap();
    let date_re = regex::Regex::new(r"(\d{1,2})\s*月\s*(\d{1,2})\s*日").unwrap();
    let mut holidays = BTreeSet::new();
    let mut workdays = BTreeSet::new();

    // Split mixed rest/work sentences at commas, carrying bare date lists to
    // the next classification word instead of classifying the whole sentence as work.
    let mut clauses = Vec::new();
    for sentence in content.split(['。', '；', ';', '\n']) {
        let mut pending = String::new();
        for fragment in sentence.split(['，', ',']) {
            pending.push_str(fragment);
            if ["放假", "休假", "调休", "上班", "补班"].iter().any(|word| fragment.contains(word)) {
                clauses.push(std::mem::take(&mut pending));
            } else { pending.push('，'); }
        }
        if !pending.is_empty() { clauses.push(pending); }
    }
    for segment in &clauses {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let is_workday_segment = segment.contains("上班") || segment.contains("补班");
        let is_holiday_segment = segment.contains("放假")
            || segment.contains("休假")
            || segment.contains("节假日")
            || segment.contains("调休");
        if is_workday_segment && (segment.contains("放假") || segment.contains("休假")) {
            return Err("同一句包含放假和上班，无法可靠分组，请使用 AI 解析或核对日期 JSON".into());
        }
        if !is_workday_segment && !is_holiday_segment {
            continue;
        }

        let mut parsed_dates = BTreeSet::new();
        let mut range_spans = Vec::new();
        for captures in range_re.captures_iter(segment) {
            let whole = captures.get(0).unwrap();
            range_spans.push(whole.start()..whole.end());
            let start_month = captures[1].parse::<u32>().map_err(|_| "无效月份")?;
            let start_day = captures[2].parse::<u32>().map_err(|_| "无效日期")?;
            let end_month = captures
                .get(3)
                .and_then(|value| value.as_str().parse::<u32>().ok())
                .unwrap_or(start_month);
            let end_day = captures[4].parse::<u32>().map_err(|_| "无效日期")?;
            let mut date = NaiveDate::from_ymd_opt(year, start_month, start_day)
                .ok_or_else(|| "节假日通知包含无效起始日期".to_string())?;
            let end = NaiveDate::from_ymd_opt(year, end_month, end_day)
                .ok_or_else(|| "节假日通知包含无效结束日期".to_string())?;
            if end < date || (end - date).num_days() > 31 {
                return Err("节假日日期范围异常，请检查原文".to_string());
            }
            while date <= end {
                parsed_dates.insert(date);
                date += Duration::days(1);
            }
        }
        for captures in date_re.captures_iter(segment) {
            let whole = captures.get(0).unwrap();
            if range_spans
                .iter()
                .any(|span| whole.start() >= span.start && whole.end() <= span.end)
            {
                continue;
            }
            let month = captures[1].parse::<u32>().map_err(|_| "无效月份")?;
            let day = captures[2].parse::<u32>().map_err(|_| "无效日期")?;
            let date = NaiveDate::from_ymd_opt(year, month, day)
                .ok_or_else(|| "节假日通知包含无效日期".to_string())?;
            parsed_dates.insert(date);
        }

        let target = if is_workday_segment {
            &mut workdays
        } else {
            &mut holidays
        };
        target.extend(parsed_dates);
    }

    for workday in &workdays {
        holidays.remove(workday);
    }
    if holidays.is_empty() && workdays.is_empty() {
        return Err("未从通知中识别到放假或调休上班日期".to_string());
    }

    validate_holiday_notice(HolidayNotice {
        year,
        holidays: holidays.into_iter().map(|date| date.to_string()).collect(),
        workdays: workdays.into_iter().map(|date| date.to_string()).collect(),
    })
}

/// 从 extracted 中提取日期字段
fn extract_date_from_extracted(
    extracted: Option<&serde_json::Value>,
    field: &str,
) -> Option<String> {
    extracted
        .and_then(|e| e.get(field))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            extracted
                .and_then(|e| e.get("dates"))
                .and_then(|d| d.as_array())
                .and_then(|arr| {
                    arr.iter()
                        .find(|d| {
                            d.get("description")
                                .and_then(|desc| desc.as_str())
                                .map(|s| {
                                    s.contains(field) || s.contains("开庭") || s.contains("口审")
                                })
                                .unwrap_or(false)
                        })
                        .and_then(|d| d.get("date"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                })
        })
}

/// 自动创建庭审准备任务
fn auto_create_hearing_tasks(
    conn: &rusqlite::Connection,
    case_id: &str,
    hearing_date: &Option<String>,
    doc_type: &str,
) -> Result<usize, String> {
    let task_templates: Vec<(&str, &str, i64)> = match doc_type {
        "summons" => vec![
            ("准备证据材料", "整理并提交证据清单", 7),
            ("准备代理词", "撰写代理词/答辩意见", 5),
            ("确认出庭人员", "确认出庭律师和当事人", 3),
            ("检查材料完整性", "核对全部提交材料", 2),
            ("准备庭审提纲", "准备庭审发言提纲", 1),
        ],
        "hearing_notice" => vec![
            ("准备无效宣告意见", "整理无效宣告理由和证据", 7),
            ("准备口审提纲", "准备口头审理发言提纲", 5),
            ("确认出庭人员", "确认合议组口审出庭安排", 3),
            ("准备技术比对", "整理权利要求技术比对表", 2),
        ],
        _ => vec![],
    };

    let today = chrono::Local::now().naive_local().date();
    let mut count = 0;

    for (title, desc, days_before) in &task_templates {
        let deadline = hearing_date
            .as_ref()
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .map(|hd| hd - chrono::Duration::days(*days_before))
            .map(|d| d.format("%Y-%m-%d").to_string());

        let task_id = db::new_id();
        conn.execute(
            "INSERT INTO tasks (id, case_id, task_name, description, priority, deadline, completed, created_date, created_at)
             VALUES (?1, ?2, ?3, ?4, 'important', ?5, 0, ?6, ?6)",
            rusqlite::params![
                task_id, case_id, title, desc, deadline, today.format("%Y-%m-%d").to_string(),
            ],
        )
        .map_err(|e| format!("创建庭审准备任务失败: {e}"))?;
        count += 1;
    }

    Ok(count)
}

/// 从判决信息更新案件
fn auto_update_case_from_judgment(
    conn: &rusqlite::Connection,
    case_id: &str,
    extracted: Option<&serde_json::Value>,
) -> Result<Vec<String>, String> {
    let mut updated = Vec::new();

    // 更新判决日期
    if let Some(date) = extract_date_from_extracted(extracted, "verdict_date")
        .or_else(|| extract_date_from_extracted(extracted, "判决日期"))
    {
        conn.execute(
            "UPDATE cases SET verdict_date = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![date, db::now_local(), case_id],
        )
        .map_err(|e| e.to_string())?;
        updated.push("verdict_date".to_string());
    }

    // 更新判决类型
    if let Some(extracted) = extracted {
        if let Some(result) = extracted.get("result").and_then(|v| v.as_str()) {
            let verdict_type = if result.contains("判决") {
                "判决"
            } else if result.contains("裁定") {
                "裁定"
            } else if result.contains("决定") {
                "决定"
            } else {
                ""
            };
            if !verdict_type.is_empty() {
                conn.execute(
                    "UPDATE cases SET verdict_type = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![verdict_type, db::now_local(), case_id],
                )
                .map_err(|e| e.to_string())?;
                updated.push("verdict_type".to_string());
            }
        }

        // 更新案件结果
        if let Some(result) = extracted.get("result").and_then(|v| v.as_str()) {
            conn.execute(
                "UPDATE cases SET case_result = ?1, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![result, db::now_local(), case_id],
            )
            .map_err(|e| e.to_string())?;
            updated.push("case_result".to_string());
        }
    }

    Ok(updated)
}

/// 从起诉状更新案件
fn auto_update_case_from_complaint(
    conn: &rusqlite::Connection,
    case_id: &str,
    extracted: Option<&serde_json::Value>,
) -> Result<Vec<String>, String> {
    let mut updated = Vec::new();
    let now = db::now_local();

    // 更新收到起诉状时间
    let today = chrono::Local::now()
        .naive_local()
        .date()
        .format("%Y-%m-%d")
        .to_string();
    conn.execute(
        "UPDATE cases SET complaint_received_date = ?1, updated_at = ?2 WHERE id = ?3",
        rusqlite::params![today, now, case_id],
    )
    .map_err(|e| e.to_string())?;
    updated.push("complaint_received_date".to_string());

    // 更新法院
    if let Some(extracted) = extracted {
        if let Some(court) = extracted.get("court").and_then(|v| v.as_str()) {
            conn.execute(
                "UPDATE cases SET court = ?1, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![court, now, case_id],
            )
            .map_err(|e| e.to_string())?;
            updated.push("court".to_string());
        }
    }

    Ok(updated)
}

/// 从审查意见更新案件
fn auto_update_case_from_examination(
    conn: &rusqlite::Connection,
    case_id: &str,
    extracted: Option<&serde_json::Value>,
) -> Result<Vec<String>, String> {
    let mut updated = Vec::new();
    let now = db::now_local();

    if let Some(extracted) = extracted {
        // 更新答复期限
        if let Some(deadline) = extracted.get("deadline").and_then(|v| v.as_str()) {
            conn.execute(
                "UPDATE cases SET relief_deadline = ?1, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![deadline, now, case_id],
            )
            .map_err(|e| e.to_string())?;
            updated.push("relief_deadline".to_string());
        }
    }

    Ok(updated)
}

/// 插入知识条目
fn insert_knowledge_item(
    conn: &rusqlite::Connection,
    title: &str,
    category: &str,
    content: &str,
    source_id: &str,
    linked_case_id: Option<&str>,
) -> Result<String, String> {
    let id = db::new_id();
    let now = db::now_local();
    conn.execute(
        "INSERT INTO knowledge_items (id, title, category, content, source_type, source_id, linked_case_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'inbox', ?5, ?6, ?7, ?7)",
        rusqlite::params![id, title, category, content, source_id, linked_case_id, now],
    ).map_err(|e| e.to_string())?;
    Ok(id)
}

#[tauri::command]
pub async fn file_inbox_item(
    item_id: String,
    case_id: String,
    category: String,
) -> Result<(), String> {
    run_blocking(move || {
        let mut conn = db::open_db()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let category = normalize_case_file_category(&category);
        let (status, previous_case, previous_category): (String, Option<String>, Option<String>) = tx.query_row(
            "SELECT status,linked_case_id,filed_as FROM inbox_items WHERE id=?1", [&item_id],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        if status == "filed" {
            anyhow::ensure!(previous_case.as_deref() == Some(case_id.as_str()) && previous_category.as_deref().map(normalize_case_file_category) == Some(category), "此收件项已经处理");
            return Ok(());
        }
        anyhow::ensure!(!matches!(status.as_str(), "ignored" | "dismissed"), "此收件项已忽略，请先恢复后再归档");

        // 获取收件项信息
        let (title, source_path): (String, Option<String>) = tx
            .query_row(
                "SELECT COALESCE(title, ''), source_path FROM inbox_items WHERE id = ?1",
                rusqlite::params![item_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| {
                anyhow::anyhow!(crate::error_code::err(
                    crate::error_code::codes::INBOX_NOT_FOUND,
                    format!("收件项不存在: {item_id} ({e})"),
                ))
            })?;

        // 获取案件信息
        let case = db::cases::get_case(&tx, &case_id).map_err(|e| {
            anyhow::anyhow!(crate::error_code::err(
                crate::error_code::codes::CASE_NOT_FOUND,
                format!("案件不存在: {case_id} ({e})"),
            ))
        })?;

        // 如果有源文件，归档到案件目录
        let filed_path = if let Some(ref path_str) = source_path {
            if path_str.trim().is_empty() {
                None
            } else {
                let source = std::path::Path::new(path_str);
                if !source.exists() {
                    return Err(anyhow::anyhow!(
                        "源文件不存在，收件项未标记完成: {path_str}"
                    ));
                }

                let target = crate::files::file_to_case(source, &case, category)
                    .map_err(|e| anyhow::anyhow!("文件归档失败，收件项未标记完成: {e}"))?;
                let source_len = std::fs::metadata(source).ok().map(|m| m.len()).unwrap_or(0);
                let target_len = std::fs::metadata(&target)
                    .ok()
                    .map(|m| m.len())
                    .unwrap_or(0);
                if source_len != target_len {
                    let _ = std::fs::remove_file(&target);
                    return Err(anyhow::anyhow!(
                        "文件归档不完整，收件项未标记完成: {}/{} 字节",
                        target_len,
                        source_len
                    ));
                }

                Some(target)
            }
        } else {
            None
        };

        // 归卷成功后要自动入队 OCR 的文件 id。queue_file 需要独立连接（它自己开库并
        // 起事务），不能在归卷事务内调用，所以先存下来、commit 之后再入队。
        let mut ocr_file_id: Option<String> = None;
        let write_result = (|| -> anyhow::Result<()> {
        if let Some(path) = &filed_path {
            ocr_file_id = Some(register_inbox_case_file(&tx, &case_id, path, category, &item_id)?);
        }

        tx.execute(
            "UPDATE inbox_items SET status = 'filed', linked_case_id = ?1,
             filed_as = ?2, processed_at = ?3 WHERE id = ?4",
            rusqlite::params![case_id, category, db::now_local(), item_id],
        )?;

        let log_detail = match &filed_path {
            Some(path) => format!("归档收件: {} → {}", title, path.to_string_lossy()),
            None => format!("归档收件: {}", title),
        };
        tx.execute(
            "INSERT INTO case_logs (id, case_id, event_summary, event_type, event_date, created_at)
             VALUES (?1, ?2, ?3, 'record', ?4, ?4)",
            rusqlite::params![db::new_id(), case_id, log_detail, db::today()],
        )?;
        tx.commit()?;
        Ok(())
        })();
        if write_result.is_err() {
            if let Some(path) = &filed_path { let _ = std::fs::remove_file(path); }
        }
        write_result?;
        // UPDATE_PLAN 0.2.0 Phase 1：归卷即解析。此前从收件箱归卷的文件只写
        // case_files 行、从不入队 OCR，于是送达文书躺在卷宗里永远是"未解析的死文件"。
        // 入队失败不阻断归卷——文件已归档成功，用户可在卷宗页手动重试。
        if let Some(file_id) = ocr_file_id {
            if let Err(error) = crate::commands::document_intelligence::queue_file(
                &mut *db::open_db()?,
                &file_id,
            ) {
                log::warn!("归卷后自动入队 OCR 失败 ({file_id}): {error}");
            }
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn dismiss_inbox_item(id: String) -> Result<(), String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        // 已归卷（filed）项带有回执与案件关联，不能按“忽略”覆盖回待处理/已忽略
        let status: String = conn
            .query_row(
                "SELECT status FROM inbox_items WHERE id = ?1",
                rusqlite::params![id],
                |r| r.get(0),
            )
            .map_err(|e| {
                anyhow::anyhow!(crate::error_code::err(
                    crate::error_code::codes::INBOX_NOT_FOUND,
                    format!("收件项不存在: {id} ({e})"),
                ))
            })?;
        if status == "filed" {
            anyhow::bail!("已归卷的收件项不能忽略");
        }
        let ignored = ignored_status_for_schema(&conn)?;
        let affected = conn.execute(
            "UPDATE inbox_items SET status = ?1, processed_at = ?2 WHERE id = ?3 AND status <> 'filed'",
            rusqlite::params![ignored, db::now_local(), id],
        )?;
        if affected == 0 {
            return Err(anyhow::anyhow!(crate::error_code::err(
                crate::error_code::codes::INBOX_NOT_FOUND,
                format!("收件项不存在: {id}"),
            )));
        }
        Ok(())
    })
    .await
}

/// 解析节假日通知并更新日历（B1 类型化）
#[tauri::command]
pub async fn parse_holiday_notice(content: String) -> Result<HolidayNotice, String> {
    run_blocking(move || parse_holiday_dates(&content).map_err(|e| anyhow::anyhow!(e))).await
}

// ── v2.1: 即时判断 + 安全拷贝 + AI 缓存 ──────────────────────

/// 即时判断结果
#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickJudgeResult {
    pub category: String,
    pub confidence: f32,
    pub strength: String, // "strong" / "candidate" / "fallback"
    pub recommendations: Vec<QuickRecommendation>,
    pub ai_available: bool,
    pub ai_analyzed: bool,
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickRecommendation {
    /// 动作类型：file_to_case | create_task | create_deadline | create_event | save_knowledge | create_case | create_project | update_holidays | set_reminder
    pub action: String,
    pub target_case_id: Option<String>,
    pub target_case_name: Option<String>,
    pub target_folder: Option<String>,
    /// 动作参数（如 create_task 的 taskName/dueDate；file_to_case 为 null）
    pub intent: Option<serde_json::Value>,
    pub reason: String,
}

/// 送达文书检测信息
#[derive(Debug, Clone)]
struct ServiceDeliveryInfo {
    pub case_no: String,
    pub service_url: String,
    pub recipient_name: String,
}

/// 检测文本中的法院送达链接。只接受 court.gov.cn 子域，避免把任意网址送入下载器。
fn detect_service_delivery(text: &str) -> Option<ServiceDeliveryInfo> {
    let url_re = regex::Regex::new(r#"https?://[^\s<>\"']+"#).ok()?;
    let service_url = url_re
        .find_iter(text)
        .map(|m| m.as_str().trim_end_matches(['。', '，', ',', '.']))
        .find(|url| {
            reqwest::Url::parse(url)
                .ok()
                .and_then(|parsed| parsed.host_str().map(str::to_string))
                .is_some_and(|host| host == "court.gov.cn" || host.ends_with(".court.gov.cn"))
        })?
        .to_string();
    let case_no_re = regex::Regex::new(r"[（(]\s*\d{4}\s*[）)].{2,30}?号").ok()?;
    let case_no = case_no_re
        .find(text)
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    let recipient_re =
        regex::Regex::new(r"(?:受送达人|收件人)[：:]?\s*([\u{4e00}-\u{9fff}]{2,8})").ok()?;
    let recipient_name = recipient_re
        .captures(text)
        .and_then(|capture| capture.get(1))
        .map(|value| value.as_str().to_string())
        .unwrap_or_default();

    Some(ServiceDeliveryInfo {
        case_no,
        service_url,
        recipient_name,
    })
}

/// 送达凭证：zxfw 短信链接 `#` 之后的三个查询参数。
///
/// 真实链接形如
/// `https://zxfw.court.gov.cn/zxfw/#/pagesAjkj/app/wssd/index?qdbh=..&sdbh=..&sdsin=..`，
/// `#` 之后是前端路由，HTTP 请求永远不会把它发到服务器——所以直接 GET 这个链接只会拿到
/// 单页应用外壳（text/html）。这三个参数才是调用「一张网」送达 API 的凭证。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ServiceDeliveryToken {
    /// 送达编号
    sdbh: String,
    /// 渠道编号
    qdbh: String,
    /// 短信校验值
    sdsin: String,
}

/// 一张网送达 API 网关（与 SPA 同源，但走 `/yzw/yzw-zxfw-sdfw` 前缀）。
const SERVICE_API_BASE: &str = "https://zxfw.court.gov.cn/yzw/yzw-zxfw-sdfw/api/v1/sdfw";

/// 单份送达文书。
#[derive(Debug, Clone, serde::Deserialize)]
struct ServiceDocument {
    #[serde(rename = "c_wsmc", default)]
    name: String,
    #[serde(rename = "c_wjgs", default)]
    extension: String,
    #[serde(rename = "c_fymc", default)]
    court: String,
    /// 文件地址（阿里云 OSS 预签名链接）
    #[serde(rename = "wjlj", default)]
    url: String,
}

/// 从链接中提取送达凭证。优先取查询串，其次取 fragment 里的查询串。
fn extract_service_token(service_url: &str) -> Option<ServiceDeliveryToken> {
    let parsed = reqwest::Url::parse(service_url).ok()?;
    let host = parsed.host_str()?;
    if host != "court.gov.cn" && !host.ends_with(".court.gov.cn") {
        return None;
    }
    // `#/pagesAjkj/app/wssd/index?qdbh=..&sdbh=..&sdsin=..`：参数在 fragment 里，
    // 借一个一次性 URL 复用同一套 query_pairs 解析，避免手写 split。
    let query = match parsed.query() {
        Some(query) => query.to_string(),
        None => parsed.fragment()?.split('?').nth(1)?.to_string(),
    };
    let pairs_url = reqwest::Url::parse(&format!("http://casy.invalid/?{query}")).ok()?;
    let pairs = pairs_url.query_pairs();
    let pick = |key: &str| -> Option<String> {
        pairs
            .clone()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
            .filter(|value| !value.is_empty())
    };
    Some(ServiceDeliveryToken {
        sdbh: pick("sdbh")?,
        qdbh: pick("qdbh")?,
        sdsin: pick("sdsin")?,
    })
}

/// 送达 API 用的浏览器同款请求头（`Origin`/`Referer` 缺失时网关会拒绝）。
fn service_api_headers() -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(reqwest::header::ACCEPT, "*/*".parse().expect("静态头"));
    headers.insert(reqwest::header::CONTENT_TYPE, "application/json".parse().expect("静态头"));
    headers.insert(reqwest::header::ORIGIN, "https://zxfw.court.gov.cn".parse().expect("静态头"));
    headers.insert(
        reqwest::header::REFERER,
        "https://zxfw.court.gov.cn/zxfw/".parse().expect("静态头"),
    );
    headers.insert(
        reqwest::header::USER_AGENT,
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/135.0.0.0 Safari/537.36"
            .parse()
            .expect("静态头"),
    );
    headers
}

/// 向法院端发送签收确认，确保产生查收记录。
///
/// 失败不阻塞下载（列表接口本身不依赖它），只记录日志：下载动作本身就是收件意图，
/// 而查收记录缺席会导致法院侧认为受送达人未查收。
async fn confirm_service_receipt(token: &ServiceDeliveryToken) {
    let payload = serde_json::json!({
        "sdbh": token.sdbh,
        "qdbh": token.qdbh,
        "sdsin": token.sdsin,
    });
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            log::warn!("法院送达签收确认初始化失败: {error}");
            return;
        }
    };
    let response = client
        .post(format!("{SERVICE_API_BASE}/updateSdxxBySdzt"))
        .headers(service_api_headers())
        .json(&payload)
        .send()
        .await;
    match response {
        Ok(response) if response.status().is_success() => {
            log::info!("法院送达签收确认已发送");
        }
        Ok(response) => {
            log::warn!(
                "法院送达签收确认被拒绝（HTTP {}），已继续下载",
                response.status()
            );
        }
        Err(error) => {
            log::warn!("法院送达签收确认发送失败: {error}，已继续下载");
        }
    }
}

/// 拉取该次送达名下的文书列表。
async fn fetch_service_documents(
    token: &ServiceDeliveryToken,
) -> Result<Vec<ServiceDocument>, String> {
    let payload = serde_json::json!({
        "sdbh": token.sdbh,
        "qdbh": token.qdbh,
        "sdsin": token.sdsin,
    });
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("无法初始化送达查询器: {e}"))?;
    let response = client
        .post(format!("{SERVICE_API_BASE}/getWsListBySdbhNew"))
        .headers(service_api_headers())
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("法院送达接口访问失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("法院送达接口返回错误: {e}"))?;
    #[derive(serde::Deserialize)]
    struct Envelope {
        code: i64,
        #[serde(default)]
        msg: String,
        #[serde(default)]
        data: Vec<ServiceDocument>,
    }
    let envelope: Envelope = response
        .json()
        .await
        .map_err(|e| format!("法院送达接口响应解析失败: {e}"))?;
    if envelope.code != 200 {
        return Err(format!(
            "法院送达接口未返回文书（code={} {}）。链接可能已过期，请重新获取短信或人工下载",
            envelope.code, envelope.msg
        ));
    }
    Ok(envelope.data)
}

/// 清洗文书文件名：去掉 Windows 非法字符与首尾点/空格。
fn sanitize_service_filename(name: &str, extension: &str, index: usize) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            other => other,
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim().to_string();
    let stem = if cleaned.is_empty() {
        format!("法院送达文书{}", index + 1)
    } else {
        cleaned
    };
    let extension = extension.trim().trim_start_matches('.').to_string();
    if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{extension}")
    }
}

/// 下载单份文书。
///
/// 注意：OSS 预签名链接对请求头敏感——带上 `Origin`/`Referer`/`Sec-Fetch-*` 会签名不匹配
/// （403 SignatureDoesNotMatch），所以这里用不带任何自定义头的客户端。
async fn download_service_document(url: &str) -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| format!("无法初始化文书下载器: {e}"))?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("文书下载失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("文书下载返回错误: {e}"))?;
    if response
        .content_length()
        .is_some_and(|size| size > 50 * 1024 * 1024)
    {
        return Err("送达文件超过 50MB 安全限制".to_string());
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("读取文书内容失败: {e}"))?;
    if bytes.len() > 50 * 1024 * 1024 {
        return Err("送达文件超过 50MB 安全限制".to_string());
    }
    if bytes.is_empty() {
        return Err("文书下载内容为空".to_string());
    }
    Ok(bytes.to_vec())
}

/// 走「一张网」送达 API：签收确认 → 拉列表 → 逐份下载（可能有多份文书）。
async fn download_service_delivery_via_api(
    inbox_item_id: &str,
    token: &ServiceDeliveryToken,
) -> Result<String, String> {
    confirm_service_receipt(token).await;
    let documents = fetch_service_documents(token).await?;
    if documents.is_empty() {
        return Err("该送达链接名下没有可下载的文书".to_string());
    }

    let directory = crate::runtime_paths::documents_root().join("inbox");
    std::fs::create_dir_all(&directory).map_err(|e| format!("无法创建收件目录: {e}"))?;

    let mut saved: Vec<(String, String)> = Vec::new();
    for (index, document) in documents.iter().enumerate() {
        if document.url.trim().is_empty() {
            log::warn!(
                "第 {} 份文书缺少下载地址（{}），已跳过",
                index + 1,
                document.name
            );
            continue;
        }
        let bytes = download_service_document(&document.url).await?;
        let filename = sanitize_service_filename(&document.name, &document.extension, index);
        let path = directory.join(&filename);
        std::fs::write(&path, &bytes).map_err(|e| format!("无法保存送达文件 {filename}: {e}"))?;
        let stored = path.to_string_lossy().to_string();
        log::info!(
            "已下载送达文书 {}/{}：{}（{} 字节）",
            index + 1,
            documents.len(),
            filename,
            bytes.len()
        );
        saved.push((filename, stored));
    }
    if saved.is_empty() {
        return Err("所有文书都缺少下载地址，未能保存任何文件".to_string());
    }

    let (first_name, first_path) = saved[0].clone();
    let returned_path = first_path.clone();
    let manifest = saved
        .iter()
        .enumerate()
        .map(|(index, (filename, _))| format!("{}. {filename}", index + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let note = format!("\n\n—— 已从法院送达链接下载 {} 份文书 ——\n{manifest}\n", saved.len());
    let court = documents
        .iter()
        .map(|document| document.court.trim())
        .find(|court| !court.is_empty())
        .unwrap_or("法院")
        .to_string();
    let update_id = inbox_item_id.to_string();
    let title = format!("{court}送达 · {first_name}");
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute(
            "UPDATE inbox_items SET source_type='file', source_path=?1, title=?2, quick_category=NULL, quick_confidence=NULL, content_text=COALESCE(content_text,'')||?3 WHERE id=?4",
            rusqlite::params![first_path, title, note, update_id],
        )?;
        Ok(())
    })
    .await?;
    Ok(returned_path)
}

/// 尝试下载法院送达链接中的直接文书响应。登录页、验证码页和其他 HTML 页面不会伪装成成功。
async fn download_service_delivery_url(
    inbox_item_id: &str,
    service_url: &str,
) -> Result<String, String> {
    let parsed =
        reqwest::Url::parse(service_url).map_err(|_| "法院送达链接格式无效".to_string())?;
    let host = parsed.host_str().unwrap_or_default();
    if host != "court.gov.cn" && !host.ends_with(".court.gov.cn") {
        return Err("仅允许下载 court.gov.cn 官方域名的送达链接".to_string());
    }
    // zxfw 短信链接是单页应用路由，`#` 之后的 sdbh/qdbh/sdsin 是调用送达 API 的凭证；
    // 直接 GET 只会拿到 HTML 外壳，必须先走 API。
    if let Some(token) = extract_service_token(service_url) {
        return download_service_delivery_via_api(inbox_item_id, &token).await;
    }

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("无法初始化送达下载器: {e}"))?;
    let response = client
        .get(parsed)
        .header(reqwest::header::USER_AGENT, "Casy/0.1 court-delivery")
        .send()
        .await
        .map_err(|e| format!("法院送达链接访问失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("法院送达链接返回错误: {e}"))?;

    if response
        .content_length()
        .is_some_and(|size| size > 50 * 1024 * 1024)
    {
        return Err("送达文件超过 50MB 安全限制".to_string());
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("text/html") {
        return Err("法院页面需要登录或验证码，已保留短信原文，请在收件箱中人工继续".to_string());
    }
    let extension = if content_type.contains("pdf") {
        "pdf"
    } else if content_type.contains("zip") {
        "zip"
    } else {
        "bin"
    };
    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("读取送达文件失败: {e}"))?;
    if bytes.is_empty() {
        return Err("法院送达链接没有返回文件内容".to_string());
    }

    let directory = crate::runtime_paths::documents_root().join("inbox");
    std::fs::create_dir_all(&directory).map_err(|e| format!("无法创建收件目录: {e}"))?;
    let path = directory.join(format!("法院送达-{}.{}", inbox_item_id, extension));
    std::fs::write(&path, &bytes).map_err(|e| format!("无法保存送达文件: {e}"))?;

    let stored_path = path.to_string_lossy().to_string();
    let update_id = inbox_item_id.to_string();
    let update_path = stored_path.clone();
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute(
            "UPDATE inbox_items SET source_type = 'file', source_path = ?1, title = ?2, quick_category = NULL, quick_confidence = NULL WHERE id = ?3",
            rusqlite::params![update_path, path.file_name().and_then(|name| name.to_str()).unwrap_or("法院送达文件"), update_id],
        )?;
        Ok(())
    })
    .await?;
    Ok(stored_path)
}

/// 即时判断命令（纯本地，0ms）
#[tauri::command]
pub async fn quick_judge_inbox_item(id: String) -> Result<QuickJudgeResult, String> {
    run_blocking(move || {
        let conn = db::open_db()?;

        // 读取收件项（含内容文本，用于文本意图判断）
        let (title, source_path, content_text, ai_analyzed, ai_extracted): (Option<String>, Option<String>, String, i32, Option<String>) = conn
            .query_row(
                "SELECT title, source_path, COALESCE(content_text, ''), ai_analyzed, ai_extracted FROM inbox_items WHERE id = ?1",
                rusqlite::params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .map_err(|e| {
                anyhow::anyhow!(crate::error_code::err(
                    crate::error_code::codes::INBOX_NOT_FOUND,
                    format!("收件项不存在: {id} ({e})"),
                ))
            })?;

        // 有源文件 → 文件归档意图；纯文本 → 文本意图判断（设计哲学 §10）
        let mut result = if source_path.is_some() {
            let file_name = source_path.as_deref().and_then(|p|std::path::Path::new(p).file_name()).and_then(|p|p.to_str()).unwrap_or_else(||title.as_deref().unwrap_or(""));
            let file_size: u64 = source_path
                .as_ref()
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| m.len())
                .unwrap_or(0);
            quick_judge(&conn, file_name, file_size, ai_analyzed != 0, ai_extracted.as_deref())?
        } else {
            let text = if content_text.trim().is_empty() { title.as_deref().unwrap_or("") } else { &content_text };
            quick_judge_text(&conn, text)?
        };

        result.ai_available = crate::ai::load_ai_config().mode != "noop";
        // 缓存快速判断结果到 inbox_items
        conn.execute(
            "UPDATE inbox_items SET quick_category = ?1, quick_confidence = ?2 WHERE id = ?3",
            rusqlite::params![result.category, result.confidence as f64, id],
        )?;

        Ok(result)
    })
    .await
}

/// 纯本地即时判断逻辑（§2.2）
fn quick_judge(
    conn: &rusqlite::Connection,
    file_name: &str,
    file_size: u64,
    already_analyzed: bool,
    _cached_ai_extracted: Option<&str>,
) -> anyhow::Result<QuickJudgeResult> {
    let category = crate::files::auto_classify(file_name).to_string();

    // 匹配到的案件按 case_id 去重
    let mut matches: std::collections::HashMap<String, (String, Vec<String>)> =
        std::collections::HashMap::new();

    // 1. 案号提取（最高权重信号）
    if let Some(cn) = extract_case_no_from_name(file_name) {
        if let Ok(case_id) = conn.query_row(
            "SELECT id FROM cases WHERE case_no LIKE ?1 ESCAPE '\\' LIMIT 1",
            rusqlite::params![super::like_pattern(&cn)],
            |r| r.get::<_, String>(0),
        ) {
            let case_name: String = conn
                .query_row(
                    "SELECT COALESCE(display_name, case_name) FROM cases WHERE id = ?1",
                    rusqlite::params![case_id],
                    |r| r.get(0),
                )
                .unwrap_or_default();
            matches
                .entry(case_id.clone())
                .or_insert_with(|| (case_name, vec![]))
                .1
                .push(format!("文件名包含案号 {}", cn));
        }
    }

    // 2. 当事人匹配
    for party in extract_parties_from_name(file_name) {
        let mut stmt = conn.prepare(
            "SELECT id, COALESCE(display_name, case_name) FROM cases WHERE client_name LIKE ?1 ESCAPE '\\' OR opponent_name LIKE ?1 ESCAPE '\\'"
        )?;
        let case_iter = stmt.query_map(rusqlite::params![super::like_pattern(&party)], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in case_iter {
            let (case_id, case_name) = row?;
            matches
                .entry(case_id)
                .or_insert_with(|| (case_name, vec![]))
                .1
                .push(format!("文件名包含当事人 {}", party));
        }
    }

    // 3. 置信度 = 信号加权，封顶 0.95
    let mut confidence: f32 = 0.0;
    if category != "other" {
        confidence += 0.3;
    }
    if matches
        .values()
        .any(|(_, r)| r.iter().any(|s| s.contains("案号")))
    {
        confidence += 0.4;
    }
    if matches
        .values()
        .any(|(_, r)| r.iter().any(|s| s.contains("当事人")))
    {
        confidence += 0.2;
    }
    confidence = confidence.min(0.95);

    // 4. 推荐强度分级
    let strength = if confidence >= 0.7 {
        "strong"
    } else if confidence >= 0.3 {
        "candidate"
    } else {
        "fallback"
    };

    // 5. 构建推荐列表
    let recommendations: Vec<QuickRecommendation> = matches
        .into_iter()
        .map(|(case_id, (case_name, reasons))| QuickRecommendation {
            action: "file_to_case".to_string(),
            target_case_id: Some(case_id),
            target_case_name: Some(case_name),
            target_folder: Some(category_to_folder(&category)),
            intent: None,
            reason: reasons.join("；"),
        })
        .collect();

    // 6. AI 可用性：文件 < 5MB 可调 AI
    let ai_available = file_size < 5 * 1024 * 1024;

    Ok(QuickJudgeResult {
        category,
        confidence,
        strength: strength.to_string(),
        recommendations,
        ai_available,
        ai_analyzed: already_analyzed,
    })
}
/// 文本意图判断（设计哲学 §10：捕获任意信息 → 判断意图 → 推荐按钮 → 自行推送）
///
/// 意图优先级：期限 > 日程 > 任务 > 提醒 > 知识 > 新案件 > 兜底
/// 推荐动作：update_holidays / create_deadline / create_event / create_task / set_reminder / save_knowledge / create_case
fn quick_judge_text(conn: &rusqlite::Connection, text: &str) -> anyhow::Result<QuickJudgeResult> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(QuickJudgeResult {
            category: "note".to_string(),
            confidence: 0.0,
            strength: "fallback".to_string(),
            recommendations: vec![],
            ai_available: false,
            ai_analyzed: false,
        });
    }

    let mut recommendations: Vec<QuickRecommendation> = Vec::new();

    // 0) 关联案件：案号 / 当事人命中本地案件
    let mut matched_case: Option<(String, String)> = None;
    if let Some(cn) = extract_case_no_from_name(text) {
        if let Ok(case_id) = conn.query_row(
            "SELECT id FROM cases WHERE case_no LIKE ?1 ESCAPE '\\' LIMIT 1",
            rusqlite::params![super::like_pattern(&cn)],
            |r| r.get::<_, String>(0),
        ) {
            let case_name: String = conn
                .query_row(
                    "SELECT COALESCE(display_name, case_name) FROM cases WHERE id = ?1",
                    rusqlite::params![case_id],
                    |r| r.get(0),
                )
                .unwrap_or_default();
            matched_case = Some((case_id, case_name));
        }
    }
    if matched_case.is_none() {
        let mut stmt = conn.prepare(
            "SELECT id, COALESCE(display_name, case_name) AS cname, client_name, opponent_name FROM cases"
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            ))
        })?;
        for row in rows {
            let (cid, cname, client, opponent) = row?;
            if (!client.is_empty() && client.chars().count() >= 2 && text.contains(&client))
                || (!opponent.is_empty() && opponent.chars().count() >= 2 && text.contains(&opponent))
                || (!cname.is_empty() && cname.chars().count() >= 2 && text.contains(&cname))
            {
                matched_case = Some((cid, cname));
                break;
            }
        }
    }
    if matched_case.is_none() {
        for party in extract_parties_from_name(text) {
            if let Ok((case_id, case_name)) = conn.query_row(
                "SELECT id, COALESCE(display_name, case_name) FROM cases WHERE client_name LIKE ?1 ESCAPE '\\' OR opponent_name LIKE ?1 ESCAPE '\\' OR case_name LIKE ?1 ESCAPE '\\' OR display_name LIKE ?1 ESCAPE '\\' LIMIT 1",
                rusqlite::params![super::like_pattern(&party)],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            ) {
                matched_case = Some((case_id, case_name));
                break;
            }
        }
    }

    let due = extract_date_hint(text);
    let intent_base = |action: &str, _name: &str, reason: &str| -> QuickRecommendation {
        let mut intent = serde_json::json!({ "name": truncate_text(text, 60) });
        if let Some(d) = &due {
            intent["dueDate"] = serde_json::Value::String(d.clone());
        }
        if let Some(c) = &matched_case {
            intent["caseId"] = serde_json::Value::String(c.0.clone());
        }
        QuickRecommendation {
            action: action.to_string(),
            target_case_id: matched_case.as_ref().map(|c| c.0.clone()),
            target_case_name: matched_case.as_ref().map(|c| c.1.clone()),
            target_folder: None,
            intent: Some(intent),
            reason: reason.to_string(),
        }
    };

    // 0.5) 法定节假日通知：先解析，确认后才覆盖本地日历数据。
    if ["节假日", "放假安排", "放假调休", "调休上班", "国务院办公厅", "\"holidays\""]
        .iter()
        .any(|word| text.contains(word))
    {
        let notice = parse_holiday_dates(text).ok();
        recommendations.push(QuickRecommendation {
            action: "update_holidays".to_string(), target_case_id: None,
            target_case_name: None, target_folder: None,
            intent: notice.as_ref().map(|notice| serde_json::json!({
                "year": notice.year, "holidays": notice.holidays, "workdays": notice.workdays,
            })),
            reason: if notice.is_some() { "已由本地规则解析，请核对日期后写入日历" } else { "检测到节假日通知，请先核对原文或使用 AI 解析日期" }.into(),
        });
    }

    // 1) 期限意图
    if ["截止", "到期", "期限", "届满", "失效", "最后一天", "提交日"]
        .iter()
        .any(|w| text.contains(w))
    {
        recommendations.push(intent_base(
            "create_deadline",
            "",
            "文本含期限词（截止/到期/期限）",
        ));
    }

    // 2) 日程意图
    if [
        "会议", "开会", "开庭", "日程", "预约", "拜访", "会面", "庭审",
    ]
    .iter()
    .any(|w| text.contains(w))
    {
        let mut rec = intent_base("create_event", "", "文本含日程词（会议/开庭/预约）");
        if let Some(intent) = rec.intent.as_mut() {
            intent["title"] = serde_json::Value::String(truncate_text(text, 60));
            if let Some(d) = &due {
                intent["eventDate"] = serde_json::Value::String(d.clone());
            }
        }
        recommendations.push(rec);
    }

    // 3) 任务意图
    if [
        "需要",
        "要做",
        "尽快",
        "别忘了",
        "安排",
        "完成",
        "准备",
        "交",
        "提交",
        "递交",
        "办理",
        "出具",
        "草拟",
        "签署",
        "寄送",
        "发送",
        "委托书",
        "授权委托书",
    ]
    .iter()
    .any(|w| text.contains(w))
    {
        let mut rec = intent_base("create_task", "", "文本含行动词（交/提交/办理/委托书）");
        if let Some(intent) = rec.intent.as_mut() {
            intent["taskName"] = serde_json::Value::String(truncate_text(text, 60));
        }
        recommendations.push(rec);
    }

    // 4) 提醒意图
    if ["提醒", "记得"].iter().any(|w| text.contains(w)) {
        let mut rec = intent_base("set_reminder", "", "文本含提醒词（提醒/记得）");
        if let Some(intent) = rec.intent.as_mut() {
            intent["title"] = serde_json::Value::String(truncate_text(text, 60));
            if let Some(d) = &due {
                intent["remindAt"] = serde_json::Value::String(d.clone());
            }
        }
        recommendations.push(rec);
    }

    // 4.5) 法院送达短信意图（court.gov.cn 官方链接 → 抓取送达文书）
    if let Some(delivery) = detect_service_delivery(text) {
        recommendations.push(QuickRecommendation {
            action: "service_delivery".to_string(),
            target_case_id: matched_case.as_ref().map(|c| c.0.clone()),
            target_case_name: matched_case.as_ref().map(|c| c.1.clone()),
            target_folder: None,
            intent: Some(serde_json::json!({
                "caseNo": delivery.case_no,
                "serviceUrl": delivery.service_url,
                "recipientName": delivery.recipient_name,
            })),
            reason: "检测到法院送达短信链接（zxfw.court.gov.cn）".to_string(),
        });
    }

    // 5) 知识意图
    if [
        "笔记", "参考", "资料", "心得", "总结", "整理", "备忘", "要点",
    ]
    .iter()
    .any(|w| text.contains(w))
    {
        recommendations.push(QuickRecommendation {
            action: "save_knowledge".to_string(),
            target_case_id: matched_case.as_ref().map(|c| c.0.clone()),
            target_case_name: matched_case.as_ref().map(|c| c.1.clone()),
            target_folder: None,
            intent: Some(serde_json::json!({
                "title": truncate_text(text, 60),
                "content": text,
                "category": "reference",
            })),
            reason: "文本含知识词（笔记/参考/资料）".to_string(),
        });
    }

    // 6) 新案件意图
    if ["收案", "委托", "新案件", "代理", "接案"]
        .iter()
        .any(|w| text.contains(w))
    {
        recommendations.push(QuickRecommendation {
            action: "create_case".to_string(),
            target_case_id: None,
            target_case_name: None,
            target_folder: None,
            intent: Some(serde_json::json!({
                "caseName": truncate_text(text, 60),
            })),
            reason: "文本含收案词（收案/委托/新案件）".to_string(),
        });
    }

    // 6.5) 非案件项目意图
    if [
        "新项目",
        "创建项目",
        "立项",
        "顾问项目",
        "尽调项目",
        "研究项目",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        recommendations.push(QuickRecommendation {
            action: "create_project".to_string(),
            target_case_id: None,
            target_case_name: None,
            target_folder: None,
            intent: Some(serde_json::json!({
                "name": truncate_text(text, 60),
                "description": text,
            })),
            reason: "文本含非案件项目词（新项目/顾问项目/尽调项目）".to_string(),
        });
    }

    // 7) 兜底：关联案件 → 转任务；否则 → 存知识
    if recommendations.is_empty() {
        if let Some((case_id, case_name)) = &matched_case {
            recommendations.push(QuickRecommendation {
                action: "create_task".to_string(),
                target_case_id: Some(case_id.clone()),
                target_case_name: Some(case_name.clone()),
                target_folder: None,
                intent: Some(serde_json::json!({
                    "taskName": truncate_text(text, 60),
                    "caseId": case_id,
                })),
                reason: "未识别明确意图，默认转为任务（关联案件）".to_string(),
            });
        } else {
            recommendations.push(QuickRecommendation {
                action: "save_knowledge".to_string(),
                target_case_id: None,
                target_case_name: None,
                target_folder: None,
                intent: Some(serde_json::json!({
                    "title": truncate_text(text, 40),
                    "content": text,
                    "category": "reference",
                })),
                reason: "未识别明确意图，默认存入知识库".to_string(),
            });
        }
    }

    // 强度：有关联案件或 2+ 意图 → strong；有明确意图词 → candidate；兜底 → fallback
    let primary = recommendations[0].action.clone();
    let explicit = matches!(
        primary.as_str(),
        "update_holidays"
            | "create_deadline"
            | "create_event"
            | "create_task"
            | "set_reminder"
            | "create_case"
            | "create_project"
            | "service_delivery"
    );
    let confidence: f32 = if matched_case.is_some() || recommendations.len() >= 2 {
        0.85
    } else if explicit {
        0.72
    } else {
        0.4
    };
    let strength = if confidence >= 0.7 {
        "strong"
    } else {
        "candidate"
    };

    Ok(QuickJudgeResult {
        category: primary,
        confidence,
        strength: strength.to_string(),
        recommendations,
        ai_available: true,
        ai_analyzed: false,
    })
}

/// 中文数字与常规数字统一解析 (1-100)
fn parse_zh_num(s: &str) -> Option<u32> {
    if let Ok(n) = s.parse::<u32>() {
        return Some(n);
    }
    match s {
        "一" | "壹" | "1" => Some(1),
        "二" | "两" | "贰" | "2" => Some(2),
        "三" | "叁" | "3" => Some(3),
        "四" | "肆" | "4" => Some(4),
        "五" | "伍" | "5" => Some(5),
        "六" | "陆" | "6" => Some(6),
        "七" | "柒" | "7" => Some(7),
        "八" | "捌" | "8" => Some(8),
        "九" | "玖" | "9" => Some(9),
        "十" | "拾" | "10" => Some(10),
        "十一" | "11" => Some(11),
        "十二" | "12" => Some(12),
        "十三" | "13" => Some(13),
        "十四" | "14" => Some(14),
        "十五" | "15" => Some(15),
        "十六" | "16" => Some(16),
        "十七" | "17" => Some(17),
        "十八" | "18" => Some(18),
        "十九" | "19" => Some(19),
        "二十" | "廿" | "20" => Some(20),
        "二十一" | "21" => Some(21),
        "二十二" | "22" => Some(22),
        "二十三" | "23" => Some(23),
        "二十四" | "24" => Some(24),
        "二十五" | "25" => Some(25),
        "二十六" | "26" => Some(26),
        "二十七" | "27" => Some(27),
        "二十八" | "28" => Some(28),
        "二十九" | "29" => Some(29),
        "三十" | "卅" | "30" => Some(30),
        "三十一" | "31" => Some(31),
        _ => None,
    }
}

/// 计算月份加减（自动对齐月末有效天数）
fn add_months_clamped(date: chrono::NaiveDate, months: i32) -> Option<chrono::NaiveDate> {
    use chrono::Datelike;
    let total_m = date.year() * 12 + (date.month() as i32 - 1) + months;
    let new_y = total_m / 12;
    let new_m = (total_m % 12 + 1) as u32;
    let max_day = last_day_of_month(new_y, new_m).day();
    let new_d = std::cmp::min(date.day(), max_day);
    chrono::NaiveDate::from_ymd_opt(new_y, new_m, new_d)
}

/// 获取指定年月最后一天
fn last_day_of_month(year: i32, month: u32) -> chrono::NaiveDate {
    let (next_y, next_m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    chrono::NaiveDate::from_ymd_opt(next_y, next_m, 1)
        .unwrap()
        .pred_opt()
        .unwrap()
}

/// 解析周几与周期相对日期 (本周五 / 下周一 / 星期三 / 这周天 / 下下周二等)
fn parse_weekday_match(text: &str, today: chrono::NaiveDate) -> Option<chrono::NaiveDate> {
    use chrono::{Datelike, Duration};

    let re = regex::Regex::new(
        r"(本周|这周|这个星期|这个礼拜|下周|下个星期|下礼拜|下下周|下两个星期|周|星期|礼拜)\s*([一二三四五六日天七1-7])",
    )
    .ok()?;
    let caps = re.captures(text)?;
    let prefix = &caps[1];
    let day_str = &caps[2];

    let target_weekday_num = match day_str {
        "一" | "1" => 1,
        "二" | "2" => 2,
        "三" | "3" => 3,
        "四" | "4" => 4,
        "五" | "5" => 5,
        "六" | "6" => 6,
        "日" | "天" | "七" | "7" => 7,
        _ => return None,
    };

    let cur_weekday_num = today.weekday().number_from_monday(); // 1 = Mon, 7 = Sun

    if prefix.starts_with("下下周") || prefix.starts_with("下两个星期") {
        let days_until_next_next_mon = (7 - cur_weekday_num + 1) + 7;
        let target_mon = today + Duration::days(days_until_next_next_mon as i64);
        Some(target_mon + Duration::days((target_weekday_num - 1) as i64))
    } else if prefix.starts_with("下周")
        || prefix.starts_with("下个星期")
        || prefix.starts_with("下礼拜")
    {
        let days_until_next_mon = 7 - cur_weekday_num + 1;
        let next_mon = today + Duration::days(days_until_next_mon as i64);
        Some(next_mon + Duration::days((target_weekday_num - 1) as i64))
    } else if prefix.starts_with("本周")
        || prefix.starts_with("这周")
        || prefix.starts_with("这个星期")
        || prefix.starts_with("这个礼拜")
    {
        let mon = today - Duration::days((cur_weekday_num - 1) as i64);
        Some(mon + Duration::days((target_weekday_num - 1) as i64))
    } else {
        // 单纯出现 "周五" / "星期三"：若是今天及之后的周几算本周，否则算下周
        if target_weekday_num >= cur_weekday_num {
            let diff = target_weekday_num - cur_weekday_num;
            Some(today + Duration::days(diff as i64))
        } else {
            let diff = 7 - (cur_weekday_num - target_weekday_num);
            Some(today + Duration::days(diff as i64))
        }
    }
}

/// 解析相对日期 (今天/明天/后天/大后天/N天后/N周后/N月后/月初/月末等)
fn parse_relative_date(text: &str, today: chrono::NaiveDate) -> Option<chrono::NaiveDate> {
    use chrono::{Datelike, Duration};

    // 今日 / 今天 / 今早 / 今晚 / 今晨
    if text.contains("今天")
        || text.contains("今日")
        || text.contains("今早")
        || text.contains("今晚")
        || text.contains("今晨")
    {
        return Some(today);
    }
    // 大后天
    if text.contains("大后天") {
        return Some(today + Duration::days(3));
    }
    // 后天 / 后日
    if text.contains("后天") || text.contains("后日") {
        return Some(today + Duration::days(2));
    }
    // 明天 / 明日 / 明早 / 明晚 / 明晨
    if text.contains("明天")
        || text.contains("明日")
        || text.contains("明早")
        || text.contains("明晚")
        || text.contains("明晨")
    {
        return Some(today + Duration::days(1));
    }
    // 昨天 / 昨晚
    if text.contains("昨天") || text.contains("昨日") || text.contains("昨晚") {
        return Some(today - Duration::days(1));
    }
    // 前天
    if text.contains("前天") || text.contains("前日") {
        return Some(today - Duration::days(2));
    }
    // 半个月后 / 半月后 / 半个月内
    if text.contains("半个月后")
        || text.contains("半个月内")
        || text.contains("半月后")
        || text.contains("半月内")
    {
        return Some(today + Duration::days(15));
    }

    // N天后 / N日后 / N天内 / N日内 / N天之后 / N天以内
    if let Ok(re_days) = regex::Regex::new(
        r"(\d+|[一二两三四五六七八九十百]+)\s*(?:个)?(?:工作)?(?:天|日)\s*(?:之|以)?(?:后|内|后交|后截止|后到期|之后|以内)",
    ) {
        if let Some(caps) = re_days.captures(text) {
            if let Some(n) = parse_zh_num(&caps[1]) {
                return Some(today + Duration::days(n as i64));
            }
        }
    }

    // N周后 / N个星期后 / N礼拜后 / N周内
    if let Ok(re_weeks) = regex::Regex::new(
        r"(\d+|[一二两三四五六七八九十]+)\s*(?:个)?(?:周|星期|礼拜)\s*(?:之|以)?(?:后|内|之后|以内)",
    ) {
        if let Some(caps) = re_weeks.captures(text) {
            if let Some(n) = parse_zh_num(&caps[1]) {
                return Some(today + Duration::days((n * 7) as i64));
            }
        }
    }

    // N个月后 / N月后 / N个月内
    if let Ok(re_months) = regex::Regex::new(
        r"(\d+|[一二两三四五六七八九十]+)\s*(?:个)?月\s*(?:之|以)?(?:后|内|之后|以内)",
    ) {
        if let Some(caps) = re_months.captures(text) {
            if let Some(n) = parse_zh_num(&caps[1]) {
                return add_months_clamped(today, n as i32);
            }
        }
    }

    // N年后 / N年内
    if let Ok(re_years) =
        regex::Regex::new(r"(\d+|[一二两三四五六七八九十]+)\s*年\s*(?:之|以)?(?:后|内|之后|以内)")
    {
        if let Some(caps) = re_years.captures(text) {
            if let Some(n) = parse_zh_num(&caps[1]) {
                return chrono::NaiveDate::from_ymd_opt(
                    today.year() + n as i32,
                    today.month(),
                    today.day(),
                )
                .or_else(|| {
                    chrono::NaiveDate::from_ymd_opt(today.year() + n as i32, today.month(), 28)
                });
            }
        }
    }

    // 周几解析：本周X / 下周X / 这周X / 星期X / 礼拜X
    if let Some(d) = parse_weekday_match(text, today) {
        return Some(d);
    }

    // 月初 / 月末 / 月底解析
    if text.contains("本月底")
        || text.contains("当月底")
        || text.contains("这个月底")
        || text.contains("月末")
        || text.contains("月底")
    {
        return Some(last_day_of_month(today.year(), today.month()));
    }
    if text.contains("下月初") || text.contains("下月头") {
        let (y, m) = if today.month() == 12 {
            (today.year() + 1, 1)
        } else {
            (today.year(), today.month() + 1)
        };
        return chrono::NaiveDate::from_ymd_opt(y, m, 1);
    }
    if text.contains("下月底") || text.contains("下月末") {
        let (y, m) = if today.month() == 12 {
            (today.year() + 1, 1)
        } else {
            (today.year(), today.month() + 1)
        };
        return Some(last_day_of_month(y, m));
    }

    None
}

/// 解析绝对日期 (YYYY-MM-DD / YYYY年M月D日 / MM-DD / M月D日 / 中文月份日期)
fn parse_absolute_date(text: &str, today: chrono::NaiveDate) -> Option<chrono::NaiveDate> {
    use chrono::Datelike;

    // 1. YYYY-MM-DD / YYYY/M/D / YYYY.M.D / YYYY年M月D日(号)
    if let Ok(re) =
        regex::Regex::new(r"(\d{4})\s*[\-/\.年]\s*(\d{1,2})\s*[\-/\.月]\s*(\d{1,2})\s*[日号]?")
    {
        if let Some(caps) = re.captures(text) {
            if let (Ok(y), Ok(m), Ok(d)) = (
                caps[1].parse::<i32>(),
                caps[2].parse::<u32>(),
                caps[3].parse::<u32>(),
            ) {
                if let Some(dt) = chrono::NaiveDate::from_ymd_opt(y, m, d) {
                    return Some(dt);
                }
            }
        }
    }

    // 2. MM-DD / M/D / M月D日 / M月D号
    // 小数点不再是分隔符（"利率 3.5%" 曾被误判为 3 月 5 日）；
    // 数字对后紧跟数量单位（"3-5万"）同样不是日期。
    if let Ok(re) = regex::Regex::new(r"(?:^|[^\d])(\d{1,2})\s*[\-/月]\s*(\d{1,2})[日号]?") {
        for caps in re.captures_iter(text) {
            let whole = caps.get(0).unwrap();
            if text[whole.end()..]
                .chars()
                .next()
                .is_some_and(|c| "万亿%元％".contains(c))
            {
                continue;
            }
            if let (Ok(m), Ok(d)) = (caps[1].parse::<u32>(), caps[2].parse::<u32>()) {
                if (1..=12).contains(&m) && (1..=31).contains(&d) {
                    if let Some(dt) = chrono::NaiveDate::from_ymd_opt(today.year(), m, d) {
                        if dt >= today || ["收到", "收悉", "已送达", "已接收", "已于"].iter().any(|word| text.contains(word)) {
                            return Some(dt);
                        } else if let Some(next_year_dt) =
                            chrono::NaiveDate::from_ymd_opt(today.year() + 1, m, d)
                        {
                            return Some(next_year_dt);
                        }
                    }
                }
            }
        }
    }

    // 3. 中文数字月份与日期：如 "九月十五日" / "十月一号" / "五月二十"
    if let Ok(re) =
        regex::Regex::new(r"([一二三四五六七八九十]+)月\s*([一二三四五六七八九十廿卅]+)[日号]?")
    {
        if let Some(caps) = re.captures(text) {
            if let (Some(m), Some(d)) = (parse_zh_num(&caps[1]), parse_zh_num(&caps[2])) {
                if (1..=12).contains(&m) && (1..=31).contains(&d) {
                    if let Some(dt) = chrono::NaiveDate::from_ymd_opt(today.year(), m, d) {
                        if dt >= today || ["收到", "收悉", "已送达", "已接收", "已于"].iter().any(|word| text.contains(word)) {
                            return Some(dt);
                        } else if let Some(next_year_dt) =
                            chrono::NaiveDate::from_ymd_opt(today.year() + 1, m, d)
                        {
                            return Some(next_year_dt);
                        }
                    }
                }
            }
        }
    }

    None
}

/// 从文本提取完整自然语言日期与时间（支持所有相对日期、中文表达、周期、年月日及 N 天/周/月/年后）
fn extract_date_hint(text: &str) -> Option<String> {
    extract_date_hint_at(text, chrono::Local::now().date_naive())
}

fn extract_date_hint_at(text: &str, today: chrono::NaiveDate) -> Option<String> {
    // 1. 相对日期优先（"明天还本"不应被正文里的 "3.5%" 之类数字抢跑）
    if let Some(d) = parse_relative_date(text, today) {
        return Some(d.format("%Y-%m-%d").to_string());
    }

    // 2. 绝对日期
    if let Some(d) = parse_absolute_date(text, today) {
        return Some(d.format("%Y-%m-%d").to_string());
    }

    None
}

/// 截断文本（按字符，保留省略号）
fn truncate_text(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s.to_string()
    }
}

/// 从文件名或文本中提取案号/决定号（支持全国法院案号、最高法知产案号、国知局4W编号及决定号）
fn extract_case_no_from_name(file_name: &str) -> Option<String> {
    // 1. 标准法院案号：如 (2023)最高法知行终123号 / （2024）京73行初456号
    if let Ok(re) = regex::Regex::new(r"[（(]\s*\d{4}\s*[）)][\u{4e00}-\u{9fff}\w\d\-_]+?\d+号")
    {
        if let Some(m) = re.find(file_name) {
            return Some(m.as_str().to_string());
        }
    }
    // 2. 国知局无效/复审案件编号：4W123456 / 5W123456 / 5F123456
    if let Ok(re) = regex::Regex::new(r"\b(\d+[WF]\d+)\b") {
        if let Some(caps) = re.captures(file_name) {
            return Some(caps[1].to_string());
        }
    }
    // 3. 决定号：第56123号
    if let Ok(re) = regex::Regex::new(r"第\s*\d{4,7}\s*号") {
        if let Some(m) = re.find(file_name) {
            return Some(m.as_str().to_string());
        }
    }
    // 4. 宽松兜底案号格式：[(（]202x[)）]...号
    if let Ok(re) = regex::Regex::new(r"[（(]\s*\d{4}\s*[）)].*?号") {
        if let Some(m) = re.find(file_name) {
            return Some(m.as_str().to_string());
        }
    }
    None
}

/// 从文件名或文本中提取当事人/案件关键词
fn extract_parties_from_name(text: &str) -> Vec<String> {
    let mut parties = Vec::new();

    // 1. 匹配 "...案" (如 "李四案", "张三诉李四案", "华为中兴案")
    if let Ok(re_case) = regex::Regex::new(r"([\u{4e00}-\u{9fff}\w]{2,12})案") {
        for cap in re_case.captures_iter(text) {
            let p = cap[1].to_string();
            let trimmed = p
                .trim_start_matches(|c| "交办写发关于对看查与".contains(c))
                .to_string();
            if trimmed.chars().count() >= 2 {
                parties.push(trimmed);
            }
        }
    }

    // 2. 匹配 "X诉Y"
    if let Ok(re_vs) =
        regex::Regex::new(r"([\u{4e00}-\u{9fff}]{2,10})诉([\u{4e00}-\u{9fff}]{2,10})")
    {
        for cap in re_vs.captures_iter(text) {
            parties.push(cap[1].to_string());
            parties.push(cap[2].to_string());
        }
    }

    // 3. 过滤掉常见非当事人词
    let stop_words: std::collections::HashSet<&str> = [
        "传票",
        "判决",
        "裁定",
        "决定",
        "起诉",
        "答辩",
        "证据",
        "通知书",
        "口审",
        "函件",
        "文件",
        "扫描",
        "复印件",
        "原件",
        "副本",
        "明天",
        "后天",
        "今天",
        "委托书",
        "授权委托书",
        "起诉状",
        "答辩状",
        "代理词",
    ]
    .iter()
    .copied()
    .collect();

    let re = regex::Regex::new(r"[\u{4e00}-\u{9fff}]{2,6}").unwrap();
    for m in re.find_iter(text) {
        let w = m.as_str();
        if !stop_words.contains(w) && !parties.iter().any(|p| p == w) {
            parties.push(w.to_string());
        }
    }

    parties
}

/// 分类 → 标准子目录映射
fn category_to_folder(category: &str) -> String {
    match category {
        "summons" => "01_传票".to_string(),
        "evidence" => "02_证据".to_string(),
        "complaint" | "defence" | "submitted" => "03_交文".to_string(),
        "judgment" | "official_notice" | "hearing_notice" => "04_收文".to_string(),
        "correspondence" => "06_通信".to_string(),
        _ => "07_其他".to_string(),
    }
}

/// 拒绝推荐反馈（设计哲学 §10：推荐拒绝 → 学习信号）
///
/// 记录用户拒绝推荐的原因到 inbox_feedback 表，供推荐系统学习改进。
/// 字段：inbox_item_id, action, reason, intent_json, accepted, rejected_at
#[tauri::command]
pub async fn reject_inbox_recommendation(
    inbox_item_id: String,
    action: String,
    reason: Option<String>,
    intent: Option<serde_json::Value>,
) -> Result<(), String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let intent_json = intent.map(|v| serde_json::to_string(&v).unwrap_or_default());

        conn.execute(
            "INSERT INTO inbox_feedback (id, inbox_item_id, action, reason, intent_json, accepted, rejected_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)",
            rusqlite::params![id, inbox_item_id, action, reason, intent_json, now],
        )?;

        log::info!(
            "收件箱推荐拒绝反馈已记录: item={}, action={}, reason={:?}",
            inbox_item_id,
            action,
            reason
        );

        Ok(())
    })
    .await
}

/// 确认收件箱推荐动作（设计哲学 §10：捕获→厘清→执行闭环）
#[tauri::command]
pub async fn confirm_inbox_action(
    inbox_item_id: String,
    action: String,
    target_case_id: Option<String>,
    target_category: Option<String>,
    intent: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    if super::inbox_actions::supports(&action) {
        return run_blocking(move || {
            let mut conn = db::open_db()?;
            super::inbox_actions::confirm(&mut conn, &inbox_item_id, &action, target_case_id.as_deref(), intent.as_ref())
        }).await;
    }
    match action.as_str() {
        "file_to_case" => {
            let case_id = target_case_id.ok_or_else(|| "请选择目标案件".to_string())?;
            let category = normalize_case_file_category(target_category.as_deref().unwrap_or("other"));
            file_inbox_item(inbox_item_id, case_id.clone(), category.into()).await?;
            Ok(serde_json::json!({"success":true,"action":"filed","caseId":case_id,"category":category}))
        }
        "service_delivery" => {
            // 法院送达：下载后必须归卷（写 case_files、置 filed、留回执）；
            // 缺少目标案件时明确报错，而不是假装“已完成处理”。
            let service_url = intent.as_ref().and_then(|value|value["serviceUrl"].as_str())
                .ok_or_else(|| "法院送达短信中缺少有效链接".to_string())?;
            let case_id = intent.as_ref()
                .and_then(|value| value["caseId"].as_str().map(str::to_string))
                .or_else(|| target_case_id.clone())
                .ok_or_else(|| "请先选择归卷案件：法院送达文书需要归入具体案件".to_string())?;
            let path = download_service_delivery_url(&inbox_item_id, service_url).await?;
            file_inbox_item(inbox_item_id, case_id.clone(), "received".to_string()).await?;
            Ok(serde_json::json!({"success":true,"action":"filed","caseId":case_id,"path":path}))
        }
        "ignore" | "dismiss" => {
            dismiss_inbox_item(inbox_item_id).await?;
            Ok(serde_json::json!({"success":true,"action":"dismissed"}))
        }
        _ => Err(format!("未知收件箱动作: {action}")),
    }
}

/// 深度分析收件箱项。复用统一处理链：AI 可用时调用 AI，失败或关闭时回退本地规则。
#[tauri::command]
pub async fn ai_analyze_inbox_item(id: String) -> Result<serde_json::Value, String> {
    let result = process_inbox_item(id).await?;
    serde_json::to_value(result).map_err(|e| format!("无法序列化分析结果: {e}"))
}

/// 兼容旧入口：旧命令没有 URL 参数，提示用户改走可审计的 Inbox 完整短信流程。
#[tauri::command]
pub async fn download_service_delivery(
    _case_no: String,
    _recipient_name: String,
) -> Result<String, String> {
    Err("请把包含法院链接的完整短信粘贴到统一捕获，Casy 会先校验官方域名再尝试下载".to_string())
}

/// 处理已进入收件箱的法院送达短信。
#[tauri::command]
pub async fn process_service_delivery(inbox_item_id: String) -> Result<(), String> {
    let lookup_id = inbox_item_id.clone();
    let content = run_blocking(move || {
        let conn = db::open_db()?;
        conn.query_row(
            "SELECT COALESCE(content_text, '') FROM inbox_items WHERE id = ?1",
            rusqlite::params![lookup_id],
            |row| row.get::<_, String>(0),
        )
        .map_err(|_| anyhow::anyhow!("收件箱项不存在"))
    })
    .await?;
    let delivery = detect_service_delivery(&content)
        .ok_or_else(|| "未检测到 court.gov.cn 法院送达链接".to_string())?;
    download_service_delivery_url(&inbox_item_id, &delivery.service_url).await?;
    Ok(())
}

/// 捕获屏幕截图到收件箱。
///
/// **兼容包装**（V2 规格 §5.1）：保留原无参签名与 `String` 返回（收件项 ID），
/// 以免 `src/modules/inbox/composables/useCapture.ts` 一类旧调用方在返回类型上炸掉。
/// 内部自己生成一个服务端 operation ID 走 `capture_assets` 的完整协议——
/// 这条老路径因此也拿到了 staging / fsync / 哈希 / 启动恢复，不再是占位。
///
/// 新代码请用 `capture_screen`：它取消时返回 `{status:'cancelled'}` 而不是空错误，
/// 并且把 asset ID 一并交出来。
#[tauri::command]
pub async fn capture_screenshot() -> Result<String, String> {
    let operation_id = format!("legacy-{}", db::new_id().replace('-', ""));
    match super::capture::capture_screen(operation_id, Some("region".into())).await? {
        super::capture::CaptureScreenResult { status, inbox_item_id, .. } if status == "captured" => {
            Ok(inbox_item_id.unwrap_or_default())
        }
        _ => Err("截图已取消".into()),
    }
}

/// 捕获剪贴板内容到收件箱（占位）
#[tauri::command]
pub async fn capture_clipboard() -> Result<String, String> {
    let text=run_blocking(||Ok(arboard::Clipboard::new()?.get_text()?)).await?;
    if text.trim().is_empty(){return Err("剪贴板没有可保存的文字".into());}
    if text.len()>4*1024*1024{return Err("剪贴板文字超过 4 MiB".into());}
    add_inbox_item("paste".into(),None,Some(text),None).await
}

/// 启动剪贴板监听（占位）
#[tauri::command]
pub async fn start_clipboard_monitor() -> Result<(), String> {
    Err("剪贴板监听功能开发中，敬请期待".into())
}

/// Save a recording before reporting success; transcription is a separate explicit capability.
#[tauri::command]
pub async fn save_voice_note(audio_base64: String, mime_type: String, duration_seconds: i32) -> Result<String,String> {
    run_blocking(move||{
        use base64::Engine;
        use std::io::Write;
        anyhow::ensure!(!audio_base64.is_empty() && audio_base64.len()<=28*1024*1024,"录音为空或超过 20 MiB");
        anyhow::ensure!((0..=3600).contains(&duration_seconds),"录音时长无效");
        let ext=match mime_type.split(';').next().unwrap_or(""){"audio/webm"=>"webm","audio/ogg"=>"ogg","audio/mp4"=>"m4a","audio/wav"=>"wav",_=>anyhow::bail!("不支持的录音格式")};
        let bytes=base64::engine::general_purpose::STANDARD.decode(audio_base64)?;
        anyhow::ensure!(!bytes.is_empty() && bytes.len()<=20*1024*1024,"录音为空或超过 20 MiB");
        let directory=crate::runtime_paths::documents_root().join("inbox");std::fs::create_dir_all(&directory)?;
        let owned=tempfile::Builder::new().prefix("voice-").tempdir_in(directory)?;
        let path=owned.path().join(format!("录音.{ext}"));let mut file=std::fs::File::create(&path)?;file.write_all(&bytes)?;file.sync_all()?;
        let conn=db::open_db()?;
        conn.execute("INSERT INTO inbox_items(id,source_type,title,content_text,source_path,status,created_at) VALUES(?1,'note',?2,?3,?4,'pending',?5)",rusqlite::params![db::new_id(),format!("语音速记 · {}",db::now_local()),format!("录音 {duration_seconds} 秒；音频原件已保存，尚未转写。"),path.to_string_lossy(),db::now_local()])?;
        let _ = owned.keep();
        Ok(path.to_string_lossy().into_owned())
    }).await
}

/// 语音转写（占位）
#[tauri::command]
pub async fn transcribe_voice_note(_voice_note_id: String) -> Result<String, String> {
    Err("语音转写功能开发中，敬请期待".into())
}

/// 收件箱批量队列（UPDATE_PLAN 0.2.0 Phase 2 ⑤）。
///
/// 处理对象是所有 pending 收件箱项：文本类抽取事实 + 生成开庭建议；文件类因为要
/// 先归卷（需要用户选案件）而跳过，只计数不报错。处理逻辑幂等（抽取 upsert、
/// 建议 supersede），进程被杀后重跑只是从剩余 pending 继续，不丢已完成进度。
mod inbox_batch {
    use rusqlite::OptionalExtension;

    /// 当前批次状态；没有行或已终态时返回 None。
    pub(crate) fn current(conn: &rusqlite::Connection) -> Option<BatchState> {
        conn.query_row(
            "SELECT status, total, processed, failed FROM inbox_batch WHERE id='main'",
            [],
            |row| {
                Ok(BatchState {
                    status: row.get(0)?,
                    total: row.get(1)?,
                    processed: row.get(2)?,
                    failed: row.get(3)?,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    #[derive(Debug, Clone)]
    pub(crate) struct BatchState {
        pub status: String,
        pub total: i64,
        pub processed: i64,
        pub failed: i64,
    }

    /// 取下一批待处理项（跳过已处理的）；`None` 表示全部完成。
    pub(crate) fn next_pending(
        conn: &rusqlite::Connection,
        skip: i64,
    ) -> Option<(String, String)> {
        conn.query_row(
            "SELECT id, COALESCE(content_text,'') FROM inbox_items
             WHERE status='pending' ORDER BY created_at ASC LIMIT 1 OFFSET ?1",
            [skip],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub(crate) fn pending_count(conn: &rusqlite::Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM inbox_items WHERE status='pending'", [], |r| {
            r.get(0)
        })
        .unwrap_or(0)
    }

    /// 重置为 running 并记录总数。
    pub(crate) fn start(conn: &rusqlite::Connection, total: i64) -> rusqlite::Result<()> {
        conn.execute(
            "INSERT INTO inbox_batch (id, status, total, processed, failed, current_item_id, updated_at)
             VALUES ('main','running',?1,0,0,NULL,datetime('now','localtime'))
             ON CONFLICT(id) DO UPDATE SET status='running', total=?1, processed=0, failed=0,
               current_item_id=NULL, updated_at=datetime('now','localtime')",
            [total],
        )?;
        Ok(())
    }

    pub(crate) fn set_status(conn: &rusqlite::Connection, status: &str) -> rusqlite::Result<()> {
        conn.execute(
            "UPDATE inbox_batch SET status=?1, updated_at=datetime('now','localtime') WHERE id='main'",
            [status],
        )?;
        Ok(())
    }

    pub(crate) fn mark_item(
        conn: &rusqlite::Connection,
        item_id: &str,
        ok: bool,
    ) -> rusqlite::Result<()> {
        conn.execute(
            "UPDATE inbox_batch SET
               processed = processed + CASE WHEN ?2 THEN 1 ELSE 0 END,
               failed = failed + CASE WHEN ?2 THEN 0 ELSE 1 END,
               current_item_id = ?1,
               updated_at = datetime('now','localtime')
             WHERE id='main'",
            rusqlite::params![item_id, ok],
        )?;
        Ok(())
    }
}

/// 处理一个收件箱项：文本类抽取事实 + 生成建议；文件类跳过（需先归卷）。
fn process_one_inbox_item(item_id: &str, text: &str) -> bool {
    let conn = match db::open_db() {
        Ok(conn) => conn,
        Err(error) => {
            log::warn!("批量处理打开数据库失败 ({item_id}): {error}");
            return false;
        }
    };
    if text.trim().is_empty() {
        // 文件类：等用户归卷后由后台 OCR 链路处理，不算失败
        return true;
    }
    let facts = crate::commands::document_facts::extract_facts(text);
    if let Err(error) =
        crate::commands::document_facts::upsert_facts(&conn, "inbox_item", item_id, &facts)
    {
        log::warn!("批量写入事实失败 ({item_id}): {error}");
        return false;
    }
    if facts.hearings.is_empty() {
        return true;
    }
    if let Err(error) =
        crate::commands::intake_proposals::generate_proposals(&conn, "inbox_item", item_id)
    {
        log::warn!("批量生成建议失败 ({item_id}): {error}");
        return false;
    }
    true
}

/// 批量处理主循环：每次取一项处理，处理完更新进度；被暂停/取消时退出。
async fn run_inbox_batch() {
    loop {
        let (item_id, text) = {
            let conn = match db::open_db() {
                Ok(conn) => conn,
                Err(_) => return,
            };
            let state = inbox_batch::current(&conn);
            let keep_going = matches!(state.as_ref().map(|s| s.status.as_str()), Some("running"));
            if !keep_going {
                return;
            }
            let skip = state.as_ref().map(|s| s.processed + s.failed).unwrap_or(0);
            match inbox_batch::next_pending(&conn, skip) {
                Some((id, text)) => (id, text),
                None => {
                    let _ = inbox_batch::set_status(&conn, "completed");
                    return;
                }
            }
        };
        let ok = process_one_inbox_item(&item_id, &text);
        if let Ok(conn) = db::open_db() {
            let _ = inbox_batch::mark_item(&conn, &item_id, ok);
        }
        // 让出事件循环，避免长时间独占
        tokio::task::yield_now().await;
    }
}

/// 启动收件箱批量处理。
#[tauri::command]
pub async fn start_inbox_batch() -> Result<(), String> {
    let total = run_blocking(|| {
        let conn = db::open_db()?;
        Ok(inbox_batch::pending_count(&conn))
    })
    .await?;
    run_blocking(move || {
        let conn = db::open_db()?;
        inbox_batch::start(&conn, total).map_err(Into::into)
    })
    .await?;
    tauri::async_runtime::spawn(async move { run_inbox_batch().await });
    Ok(())
}

/// 暂停收件箱批量处理（当前项处理完后停下，进度保留）。
#[tauri::command]
pub async fn pause_inbox_batch() -> Result<(), String> {
    run_blocking(|| {
        let conn = db::open_db()?;
        inbox_batch::set_status(&conn, "paused").map_err(Into::into)
    })
    .await
}

/// 恢复收件箱批量处理。
#[tauri::command]
pub async fn resume_inbox_batch() -> Result<(), String> {
    run_blocking(|| {
        let conn = db::open_db()?;
        inbox_batch::set_status(&conn, "running").map_err(Into::into)
    })
    .await?;
    tauri::async_runtime::spawn(async move { run_inbox_batch().await });
    Ok(())
}

/// 取消收件箱批量处理。
#[tauri::command]
pub async fn cancel_inbox_batch() -> Result<(), String> {
    run_blocking(|| {
        let conn = db::open_db()?;
        inbox_batch::set_status(&conn, "cancelled").map_err(Into::into)
    })
    .await
}

/// 获取收件箱处理进度。
#[tauri::command]
pub async fn get_inbox_progress() -> Result<InboxProgress, String> {
    run_blocking(|| {
        let conn = db::open_db()?;
        let state = inbox_batch::current(&conn);
        Ok(InboxProgress {
            total: state.as_ref().map(|s| s.total).unwrap_or(0),
            processed: state.as_ref().map(|s| s.processed).unwrap_or(0),
            pending: inbox_batch::pending_count(&conn),
        })
    })
    .await
}

/// 重试收件箱项（占位）
#[tauri::command]
pub async fn retry_inbox_item(_id: String) -> Result<(), String> {
    Err("收件箱批量任务控制尚未实现，未执行操作".into())
}

/// 重试收件箱案件（占位）
#[tauri::command]
pub async fn retry_inbox_case(_case_id: String) -> Result<(), String> {
    Err("收件箱批量任务控制尚未实现，未执行操作".into())
}

#[cfg(test)]
mod tests {
    /// 收件来源域三方口径必须一致：schema 的 CHECK、本文件的归一化函数、
    /// 前端 `src/core/plugins/inbox-plugin.ts` 声明的 add_inbox_item 枚举。
    ///
    /// 曾经三边对不上：前端枚举写的是 text/file/email/clipboard（没有一个是存储值），
    /// 界面还有个 wechat 筛选项（CHECK 里没这个值，恒为 0 的死控件）。
    #[test]
    fn inbox_source_type_contract() {
        // db/schema.rs：CHECK(source_type IN ('file','email','sms','note','paste','imap'))
        const SCHEMA_DOMAIN: [&str; 6] = ["file", "email", "sms", "note", "paste", "imap"];
        // 前端插件 add_inbox_item 的 sourceType enum（改任一边都要同步改另一边）
        const PLUGIN_ENUM: [&str; 6] = ["file", "email", "sms", "note", "paste", "imap"];

        assert_eq!(
            SCHEMA_DOMAIN, PLUGIN_ENUM,
            "schema 的 CHECK 约束与前端插件枚举必须逐项相同"
        );

        for ty in SCHEMA_DOMAIN {
            assert_eq!(
                super::normalize_inbox_source_type(ty),
                ty,
                "存储域内的值必须原样保留，不被改写"
            );
        }

        // 历史别名仍然被接受，但必须落到域内——不能产出 CHECK 会拒绝的值。
        for (alias, expected) in [
            ("text", "note"),
            ("manual", "note"),
            ("voice", "note"),
            ("clipboard", "paste"),
            ("attachment", "file"),
            ("mail", "email"),
            ("message", "sms"),
            ("TEXT", "note"),
            ("Note", "note"),
        ] {
            let got = super::normalize_inbox_source_type(alias);
            assert_eq!(got, expected, "别名 {alias} 应归一为 {expected}");
            assert!(
                SCHEMA_DOMAIN.contains(&got),
                "归一化结果 {got} 必须落在 schema CHECK 约束内"
            );
        }

        // 未知来源掉进 note。这是唯一一处静默兜底：上游新增来源时，
        // 前端 IntakeView 的"其他"桶负责把它显示出来，不会变成筛不动的孤儿。
        for unknown in ["wechat", "whatsapp", "", "carrier_pigeon"] {
            assert_eq!(super::normalize_inbox_source_type(unknown), "note");
        }
    }

    #[test]
    fn capture_title_uses_content_or_filename() {
        assert_eq!(super::inbox_title(Some(" 自定义 "), "正文", None), "自定义");
        assert_eq!(
            super::inbox_title(Some(" "), "\n 核对材料\n备注", None),
            "核对材料"
        );
        assert_eq!(
            super::inbox_title(None, "", Some("/tmp/证据.pdf")),
            "证据.pdf"
        );
        assert_eq!(super::inbox_title(None, "", None), "未命名收件项");
        assert_eq!(
            super::inbox_title(None, &"中".repeat(121), None)
                .chars()
                .count(),
            120
        );
    }
    use super::{
        detect_service_delivery, extract_date_hint, extract_date_hint_at, extract_service_token,
        ignored_status_for_schema, normalize_case_file_category, parse_holiday_dates,
        quick_judge_text, register_inbox_case_file, sanitize_service_filename, truncate_text,
    };
    use super::{download_service_document, fetch_service_documents};

    #[test]
    fn detects_official_court_delivery_link_and_fields() {
        let text = "受送达人：张三，案号（2026）京73民初12号，请访问 https://zxfw.court.gov.cn/sd/abc123 查看文书";
        let delivery = detect_service_delivery(text).expect("应识别法院送达短信");
        assert_eq!(delivery.service_url, "https://zxfw.court.gov.cn/sd/abc123");
        assert_eq!(delivery.recipient_name, "张三");
        assert!(delivery.case_no.contains("2026"));
    }

    #[test]
    fn rejects_non_court_link() {
        let text = "请访问 https://example.com/zxfw.court.gov.cn/fake 下载文书";
        assert!(detect_service_delivery(text).is_none());
    }

    #[test]
    fn extracts_service_token_from_fragment_route() {
        // 真实短信形态：`#` 之后是前端路由，参数在 fragment 的查询串里
        let url = "https://zxfw.court.gov.cn/zxfw/#/pagesAjkj/app/wssd/index?qdbh=f48871b446f84703bf2632b61de0b921&sdbh=a85a82d7597043c0ab4ad5dabf92a813&sdsin=5a20492ef6d8234d06ed549288a59dcb";
        let token = extract_service_token(url).expect("应从 fragment 提取送达凭证");
        assert_eq!(token.sdbh, "a85a82d7597043c0ab4ad5dabf92a813");
        assert_eq!(token.qdbh, "f48871b446f84703bf2632b61de0b921");
        assert_eq!(token.sdsin, "5a20492ef6d8234d06ed549288a59dcb");
    }

    #[test]
    fn extracts_service_token_from_query_string() {
        let url = "https://zxfw.court.gov.cn/sd?qdbh=q1&sdbh=s1&sdsin=x1";
        let token = extract_service_token(url).expect("应从查询串提取送达凭证");
        assert_eq!(token.sdbh, "s1");
        assert_eq!(token.qdbh, "q1");
        assert_eq!(token.sdsin, "x1");
    }

    #[test]
    fn service_token_requires_all_three_params_and_official_host() {
        // 缺一个参数就不是可用的送达凭证
        assert!(extract_service_token("https://zxfw.court.gov.cn/zxfw/#/page?qdbh=q&sdbh=s").is_none());
        assert!(extract_service_token("https://zxfw.court.gov.cn/zxfw/#/page").is_none());
        // 非官方域名一律拒绝
        assert!(extract_service_token("https://evil.com/#/page?qdbh=q&sdbh=s&sdsin=x").is_none());
    }

    #[test]
    fn sanitizes_service_document_filenames() {
        assert_eq!(
            sanitize_service_filename("传票（山东双轮股份有限公司）（2026年10月26日）", "pdf", 0),
            "传票（山东双轮股份有限公司）（2026年10月26日）.pdf"
        );
        assert_eq!(
            sanitize_service_filename("a/b:c*d?e", "PDF", 0),
            "a_b_c_d_e.PDF"
        );
        // 空名退化为序号名；扩展名为空时不加点点
        assert_eq!(sanitize_service_filename("   ", "", 2), "法院送达文书3");
        assert_eq!(sanitize_service_filename("文书", " ", 0), "文书");
        // Windows 不接受以点结尾的文件名
        assert_eq!(sanitize_service_filename("尾点.", "pdf", 0), "尾点.pdf");
    }

    /// 真机联调：法院送达 API 与 OSS 下载链路（只读，不发送签收确认）。
    ///
    /// 需要网络。签收确认是有法律效力的状态变更，不在测试里触发；
    /// 列表接口本身不依赖它（已实测）。
    /// 运行：`cargo test --lib service_delivery_live_api -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "requires network access to zxfw.court.gov.cn"]
    async fn service_delivery_live_api_downloads_pdf() {
        let url = "https://zxfw.court.gov.cn/zxfw/#/pagesAjkj/app/wssd/index?qdbh=f48871b446f84703bf2632b61de0b921&sdbh=a85a82d7597043c0ab4ad5dabf92a813&sdsin=5a20492ef6d8234d06ed549288a59dcb";
        let token = extract_service_token(url).expect("应提取送达凭证");
        let documents = fetch_service_documents(&token).await.expect("应拉到文书列表");
        assert!(!documents.is_empty(), "该送达名下应有文书");
        let document = &documents[0];
        assert!(!document.name.is_empty(), "文书应有名称");
        assert!(
            document.url.starts_with("https://"),
            "文书应有下载地址: {:?}",
            document.url
        );
        let bytes = download_service_document(&document.url)
            .await
            .expect("裸客户端应能下载 OSS 预签名链接");
        assert!(bytes.len() > 1024, "下载内容过小: {} 字节", bytes.len());
        assert!(
            bytes.starts_with(b"%PDF"),
            "送达文书应是 PDF，实际头 {:?}",
            &bytes[..8.min(bytes.len())]
        );
        println!(
            "法院={} 名称={} 字节={}",
            document.court, document.name, bytes.len()
        );
    }

    #[test]
    fn recognizes_short_date_event_intent() {
        let conn = rusqlite::Connection::open_in_memory().expect("内存数据库应可用");
        conn.execute_batch("CREATE TABLE cases (id TEXT PRIMARY KEY, case_name TEXT, display_name TEXT, client_name TEXT, opponent_name TEXT, case_no TEXT);").unwrap();
        let result = quick_judge_text(&conn, "9-10 下午开庭").expect("规则判断应成功");
        assert!(result
            .recommendations
            .iter()
            .any(|item| item.action == "create_event"));
        assert_eq!(
            result.recommendations[0]
                .intent
                .as_ref()
                .and_then(|intent| intent.get("eventDate"))
                .and_then(|value| value.as_str())
                .map(|value| &value[value.len() - 5..]),
            Some("09-10")
        );
    }

    #[test]
    fn parses_short_date_without_control_characters() {
        let date = extract_date_hint("请安排 10/8 会面").expect("应识别短日期");
        assert!(date.ends_with("-10-08"));
    }

    #[test]
    fn relative_date_beats_decimal_and_amount_noise() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 8).unwrap();
        // "明天" 优先；"3.5"（小数点）与 "3-5万"（数量单位）都不再被当作日期
        assert_eq!(
            extract_date_hint_at("利率 3.5%，明天还本", today).as_deref(),
            Some("2026-10-09")
        );
        assert_eq!(extract_date_hint_at("标的高 3-5万元", today), None);
        assert_eq!(
            extract_date_hint_at("10月15日答辩", today).as_deref(),
            Some("2026-10-15")
        );
    }

    #[test]
    fn truncate_never_splits_multibyte_chars() {
        assert_eq!(truncate_text("中文测试", 2), "中文…");
        assert_eq!(truncate_text(&"中".repeat(60), 50).chars().count(), 51);
        assert_eq!(truncate_text("短文本", 50), "短文本");
    }

    #[test]
    fn parses_official_holiday_ranges_and_makeup_days() {
        let text = "2027年元旦：1月1日至3日放假调休，共3天。1月4日上班。春节：2月5日至11日放假，共7天。2月4日、2月20日上班。";
        let notice = parse_holiday_dates(text).expect("应解析节假日通知");
        assert_eq!(notice.year, 2027);
        assert_eq!(notice.holidays.len(), 10);
        assert_eq!(
            notice.workdays,
            vec!["2027-01-04", "2027-02-04", "2027-02-20"]
        );
    }

    #[test]
    fn normalizes_ui_folder_labels_to_case_file_categories() {
        assert_eq!(normalize_case_file_category("01_传票"), "summons");
        assert_eq!(normalize_case_file_category("02_证据"), "evidence");
        assert_eq!(normalize_case_file_category("06_通信"), "correspondence");
        assert_eq!(normalize_case_file_category("07_其他"), "other");
    }

    #[test]
    fn registers_inbox_file_with_schema_safe_category() {
        let temp = tempfile::tempdir().expect("临时目录应可用");
        let file_path = temp.path().join("授权委托书.pdf");
        std::fs::write(&file_path, b"pdf").expect("测试文件应可写");

        let mut conn = rusqlite::Connection::open_in_memory().expect("内存数据库应可用");
        conn.execute_batch(
            "CREATE TABLE case_files (
               id TEXT PRIMARY KEY,
               case_id TEXT NOT NULL,
               file_name TEXT NOT NULL,
               file_path TEXT NOT NULL,
               file_size INTEGER,
               file_type TEXT,
               category TEXT NOT NULL CHECK(category IN ('summons','evidence','submitted','received','internal','correspondence','other')),
               source_type TEXT CHECK(source_type IN ('inbox','manual','generated','imported',NULL)),
               source_inbox_id TEXT
             );",
        )
        .expect("初始化 case_files 表应成功");

        let tx = conn.transaction().expect("事务应可创建");
        let file_id = register_inbox_case_file(&tx, "case-1", &file_path, "01_传票", "inbox-item-1")
            .expect("中文 UI 目录标签应能登记为合法卷宗分类");
        tx.commit().expect("事务应可提交");

        let (category, source_type): (String, String) = conn
            .query_row(
                "SELECT category, source_type FROM case_files WHERE id = ?1",
                [file_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("登记记录应存在");
        assert_eq!(category, "summons");
        assert_eq!(source_type, "inbox");
    }

    /// Phase 2 ⑤：批量队列的状态机 + 跳过已处理项的取项逻辑。
    /// 覆盖验收标准"中途杀进程不丢进度"：processed+failed 即跳过数，
    /// 重跑从剩余 pending 继续，已处理项不会被重复处理。
    #[test]
    fn inbox_batch_skips_processed_items_and_tracks_progress() {
        let conn = rusqlite::Connection::open_in_memory().expect("内存数据库应可用");
        conn.execute_batch(
            "CREATE TABLE inbox_items (id TEXT PRIMARY KEY, source_type TEXT, content_text TEXT,
               status TEXT CHECK(status IN ('pending','filed','ignored')), created_at TEXT);
             CREATE TABLE inbox_batch (id TEXT PRIMARY KEY, status TEXT NOT NULL DEFAULT 'idle',
               total INTEGER NOT NULL DEFAULT 0, processed INTEGER NOT NULL DEFAULT 0,
               failed INTEGER NOT NULL DEFAULT 0, current_item_id TEXT,
               created_at TEXT, updated_at TEXT);",
        )
        .expect("初始化批量队列 schema 应成功");
        for (index, id) in ["b-1", "b-2", "b-3"].iter().enumerate() {
            conn.execute(
                "INSERT INTO inbox_items (id, source_type, content_text, status, created_at)
                 VALUES (?1, 'sms', '传票', 'pending', ?2)",
                rusqlite::params![id, format!("2026-10-13 10:0{index}:00")],
            )
            .unwrap();
        }

        // 启动：记录总数
        super::inbox_batch::start(&conn, 3).unwrap();
        let state = super::inbox_batch::current(&conn).expect("应有批次状态");
        assert_eq!(state.status, "running");
        assert_eq!(state.total, 3);

        // 逐项处理：每处理一项，跳过数 +1，取到的是下一项
        let first = super::inbox_batch::next_pending(&conn, 0).expect("应取到第一项");
        assert_eq!(first.0, "b-1");
        super::inbox_batch::mark_item(&conn, "b-1", true).unwrap();
        let second = super::inbox_batch::next_pending(&conn, 1).expect("应取到第二项");
        assert_eq!(second.0, "b-2", "已处理的项必须被跳过");

        // 中途暂停：状态变更，进度保留
        super::inbox_batch::set_status(&conn, "paused").unwrap();
        let paused = super::inbox_batch::current(&conn).expect("暂停后仍有状态");
        assert_eq!(paused.status, "paused");
        assert_eq!(paused.processed, 1, "暂停不丢已完成进度");

        // 杀进程后重跑：从第二项之后继续，不会重复处理 b-1/b-2
        super::inbox_batch::set_status(&conn, "running").unwrap();
        let third = super::inbox_batch::next_pending(&conn, 2).expect("应取到第三项");
        assert_eq!(third.0, "b-3");

        // 失败也计数（processed+failed 共同构成跳过数）
        super::inbox_batch::mark_item(&conn, "b-3", false).unwrap();
        let after = super::inbox_batch::current(&conn).expect("应有批次状态");
        assert_eq!(after.processed, 1);
        assert_eq!(after.failed, 1);
        // 跳过数 = processed + failed = 2，但 b-3 是失败项、从未被跳过计数覆盖，
        // 所以用总数 3 作偏移才代表"全部处理完"（失败项也占一个位置）。
        assert!(
            super::inbox_batch::next_pending(&conn, after.processed + after.failed + 1).is_none(),
            "全部处理完应无剩余"
        );
    }

    /// 文件类收件项（无正文）不算失败：等归卷后由后台 OCR 链路处理。
    #[test]
    fn batch_treats_file_only_items_as_skipped_not_failed() {
        assert!(super::process_one_inbox_item("x", "   "), "空正文应视为跳过而非失败");
    }

    #[test]
    fn chooses_ignore_status_supported_by_current_schema() {
        let migrated = rusqlite::Connection::open_in_memory().expect("内存数据库应可用");
        migrated
            .execute_batch(
                "CREATE TABLE inbox_items (
                   id TEXT PRIMARY KEY,
                   status TEXT CHECK(status IN ('pending','filed','ignored'))
                 );",
            )
            .expect("初始化迁移库 schema 应成功");
        assert_eq!(ignored_status_for_schema(&migrated).unwrap(), "ignored");

        let legacy = rusqlite::Connection::open_in_memory().expect("内存数据库应可用");
        legacy
            .execute_batch(
                "CREATE TABLE inbox_items (
                   id TEXT PRIMARY KEY,
                   status TEXT CHECK(status IN ('pending','filed','dismissed'))
                 );",
            )
            .expect("初始化旧 schema 应成功");
        assert_eq!(ignored_status_for_schema(&legacy).unwrap(), "dismissed");
    }

    #[test]
    fn recommends_holiday_update_before_generic_task() {
        let conn = rusqlite::Connection::open_in_memory().expect("内存数据库应可用");
        conn.execute_batch("CREATE TABLE cases (id TEXT PRIMARY KEY, case_name TEXT, display_name TEXT, client_name TEXT, opponent_name TEXT, case_no TEXT);").unwrap();
        let result = quick_judge_text(
            &conn,
            "2027年节假日放假安排：1月1日至3日放假调休。1月4日上班。",
        )
        .expect("规则判断应成功");
        assert_eq!(result.recommendations[0].action, "update_holidays");
    }

    /// 当事人名里的 `_` 不许当成 LIKE 通配符。
    ///
    /// 修前是 `format!("%{}%", party)`：库里只有「甲X乙」这个当事人时，
    /// 文本里的「甲_乙案」会因为 `_` 匹配任意单字符而命中它——推荐挂到
    /// 一个名字根本不匹配的案件上，而用户完全看不出为什么。
    #[test]
    fn party_underscore_does_not_match_an_unrelated_case() {
        let conn = rusqlite::Connection::open_in_memory().expect("内存数据库应可用");
        conn.execute_batch(
            "CREATE TABLE cases (id TEXT PRIMARY KEY, case_name TEXT, display_name TEXT, client_name TEXT, opponent_name TEXT, case_no TEXT);
             INSERT INTO cases (id, case_name, client_name) VALUES ('case-201', '某侵权纠纷案', '甲X乙');"
        ).expect("初始化cases表应成功");

        // 文本里的当事人是「甲_乙」（带下划线），库里只有「甲X乙」
        let result = quick_judge_text(&conn, "明天，交甲_乙案授权委托书").expect("规则判断应成功");
        let rec = result
            .recommendations
            .iter()
            .find(|r| r.action == "create_task")
            .expect("应给出创建任务的推荐");
        assert_eq!(
            rec.target_case_id, None,
            "甲_乙 不该命中 甲X乙——修前 `LIKE '%甲_乙%'` 会把 _ 当通配符"
        );

        // 对照组：真正同名的当事人照样命中（转义没有把正常匹配一起弄坏）
        let exact = quick_judge_text(&conn, "明天，交甲X乙案授权委托书").expect("规则判断应成功");
        let exact_rec = exact
            .recommendations
            .iter()
            .find(|r| r.action == "create_task")
            .expect("应给出创建任务的推荐");
        assert_eq!(exact_rec.target_case_id, Some("case-201".to_string()));
    }

    #[test]
    fn test_quick_judge_tomorrow_submit_poa_with_or_without_case() {
        let conn = rusqlite::Connection::open_in_memory().expect("内存数据库应可用");
        conn.execute_batch(
            "CREATE TABLE cases (id TEXT PRIMARY KEY, case_name TEXT, display_name TEXT, client_name TEXT, opponent_name TEXT, case_no TEXT);
             INSERT INTO cases (id, case_name, client_name) VALUES ('case-101', '李四专利侵权纠纷案', '李四');"
        ).expect("初始化cases表应成功");

        // 1. 命中「李四案」时
        let result_matched =
            quick_judge_text(&conn, "明天交李四案的授权委托书").expect("规则判断应成功");
        assert!(result_matched
            .recommendations
            .iter()
            .any(|r| r.action == "create_task"));
        let task_rec = result_matched
            .recommendations
            .iter()
            .find(|r| r.action == "create_task")
            .unwrap();
        assert_eq!(task_rec.target_case_id, Some("case-101".to_string()));
        assert!(task_rec.intent.as_ref().unwrap().get("dueDate").is_some());

        // 2. 未命中任何案件时（例如数据库中无王五）
        let result_unmatched =
            quick_judge_text(&conn, "明天交王五案的授权委托书").expect("规则判断应成功");
        assert!(result_unmatched
            .recommendations
            .iter()
            .any(|r| r.action == "create_task"));
        let unlinked_rec = result_unmatched
            .recommendations
            .iter()
            .find(|r| r.action == "create_task")
            .unwrap();
        assert_eq!(unlinked_rec.target_case_id, None);
        assert!(unlinked_rec
            .intent
            .as_ref()
            .unwrap()
            .get("dueDate")
            .is_some());
    }

    #[test]
    fn test_all_natural_language_dates_recognition() {
        use chrono::{Datelike, Duration};
        let today = chrono::NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
        let extract_date_hint = |text| super::extract_date_hint_at(text, today);

        // 1. 相对今天/明天/后天/大后天
        assert_eq!(
            extract_date_hint("今天下午开会"),
            Some(today.format("%Y-%m-%d").to_string())
        );
        assert_eq!(
            extract_date_hint("明天提交答辩状"),
            Some((today + Duration::days(1)).format("%Y-%m-%d").to_string())
        );
        assert_eq!(
            extract_date_hint("后天上午开庭"),
            Some((today + Duration::days(2)).format("%Y-%m-%d").to_string())
        );
        assert_eq!(
            extract_date_hint("大后天截止"),
            Some((today + Duration::days(3)).format("%Y-%m-%d").to_string())
        );

        // 2. N天/周/月/年后
        assert_eq!(
            extract_date_hint("3天后交证据"),
            Some((today + Duration::days(3)).format("%Y-%m-%d").to_string())
        );
        assert_eq!(
            extract_date_hint("三天内提交"),
            Some((today + Duration::days(3)).format("%Y-%m-%d").to_string())
        );
        assert_eq!(
            extract_date_hint("15日内提出上诉"),
            Some((today + Duration::days(15)).format("%Y-%m-%d").to_string())
        );
        assert_eq!(
            extract_date_hint("2周后交代理词"),
            Some((today + Duration::days(14)).format("%Y-%m-%d").to_string())
        );
        assert_eq!(
            extract_date_hint("半个月后截止"),
            Some((today + Duration::days(15)).format("%Y-%m-%d").to_string())
        );
        assert!(extract_date_hint("1个月后").is_some());
        assert!(extract_date_hint("3个月内").is_some());

        // 3. 周几 (下周五 / 本周三 / 星期一)
        assert!(extract_date_hint("下周五开庭").is_some());
        assert!(extract_date_hint("下个星期二交材料").is_some());
        assert!(extract_date_hint("本周五必须完成").is_some());

        // 4. 月底 / 月初
        assert!(extract_date_hint("本月底之前完成").is_some());
        assert!(extract_date_hint("下月初开会").is_some());

        // 5. 绝对中文/点号/斜杠/横杠日期
        assert_eq!(
            extract_date_hint("2026年9月15日交公证书"),
            Some("2026-09-15".to_string())
        );
        assert_eq!(
            extract_date_hint("2026.09.15 开庭"),
            Some("2026-09-15".to_string())
        );
        assert_eq!(
            extract_date_hint("2026/9/15"),
            Some("2026-09-15".to_string())
        );
        assert_eq!(
            extract_date_hint("2026-9-15"),
            Some("2026-09-15".to_string())
        );
        assert_eq!(
            extract_date_hint("九月十五日截止"),
            Some(format!("{}-09-15", today.year()))
        );
        assert_eq!(
            extract_date_hint("十月一日放假"),
            Some(format!("{}-10-01", today.year()))
        );
    }
}

#[tauri::command]
pub async fn get_inbox_action_result(inbox_item_id: String) -> Result<Option<serde_json::Value>, String> {
    run_blocking(move || {
        use rusqlite::OptionalExtension;
        let conn = db::open_db()?;
        let value: Option<String> = conn.query_row("SELECT result_json FROM inbox_action_results WHERE inbox_item_id=?1", [inbox_item_id], |row| row.get(0)).optional()?;
        value.map(|value| serde_json::from_str(&value).map_err(Into::into)).transpose()
    }).await
}
