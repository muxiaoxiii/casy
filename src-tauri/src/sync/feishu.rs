//! 飞书双向同步模块
//!
//! - FeishuAuth: tenant_access_token 获取与自动刷新
//! - RateLimiter: 令牌桶限流 + 429 Retry-After
//! - sync_feishu_pull / sync_feishu_push: 双向同步逻辑

use anyhow::{Context, Result};
use reqwest::Client;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use crate::db::{new_id, now_local};

/// 推送失败达此次数后写 push_failed（进入 24 小时重试队列，而非永久丢弃）。
pub(crate) const FEISHU_PUSH_MAX_ATTEMPTS: i64 = 5;

/// 推送退避窗口（分钟）：1,2,4,8,16,32,60，封顶 60。
fn push_backoff_minutes(attempts: i64) -> i64 {
    (1i64 << attempts.clamp(0, 6)).min(60)
}

/// 失败项是否仍在退避窗口内（窗口内不重复 PUT，避免每次同步都打飞书）。
fn in_push_backoff(attempts: i64, last_attempt_at: Option<&str>) -> bool {
    if attempts <= 0 {
        return false;
    }
    let Some(last) = last_attempt_at
        .and_then(|s| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok())
    else {
        return false;
    };
    last + chrono::Duration::minutes(push_backoff_minutes(attempts)) > chrono::Local::now().naive_local()
}

// ============================================================
// Keychain 存储
// ============================================================

const KEYCHAIN_SERVICE: &str = "com.casy.feishu";
const KEY_APP_ID: &str = "app_id";
const KEY_APP_SECRET: &str = "app_secret";

/// 保存飞书凭证。
///
/// app_secret 走 `secure_settings_secret`：SQLite 里只留 `keychain:v1:<account>`
/// 引用，明文只进系统钥匙串。
///
/// app_id 不是机密，仍按原样明文存放（前端要回显它）。
///
/// 这里原来是"双重保障"——keychain 写一份，再把**明文** secret 写进 settings 表。
/// 后果不只是难看：
///   * `feishu_app_secret` 已是 `settings_secret_type` 登记的凭据键，于是
///     `get_settings` 会回 `feishu_app_secret_needs_migration = true` 且永远为真；
///   * 备份把整个加密库推到 WebDAV，明文 secret 跟着走一遍"云同步"，
///     而产品对外承诺的是密钥在系统钥匙串；
///   * 与 smtp_pass / caldav_pass / webdav_password / ocr.api_key 的写法不一致，
///     后来人容易照着这条路径再加新的明文凭据。
pub fn save_feishu_credentials(app_id: &str, app_secret: &str) -> Result<()> {
    let clean_id = app_id.trim();
    let clean_secret = app_secret.trim();

    // 1. 继续写入 OS Keychain：老版本只认这两个 keyring 条目，
    //    load_feishu_credentials 也优先从这里读，删掉会让升级用户掉登录录。
    if let Ok(entry_id) = keyring::Entry::new(KEYCHAIN_SERVICE, KEY_APP_ID) {
        let _ = entry_id.set_password(clean_id);
    }
    if let Ok(entry_secret) = keyring::Entry::new(KEYCHAIN_SERVICE, KEY_APP_SECRET) {
        let _ = entry_secret.set_password(clean_secret);
    }

    // 2. 持久化到本地加密 SQLite 设置（secret 只存引用）
    let conn = crate::db::open_db()?;
    let stored_secret = crate::credentials::secure_settings_secret("feishu_app_secret", clean_secret)?;
    crate::db::set_setting(&conn, "feishu_app_id", clean_id)?;
    crate::db::set_setting(&conn, "feishu_app_secret", &stored_secret)?;
    Ok(())
}

/// 读取飞书凭证（优先 Keychain，优雅降级 SQLite 设置）
pub fn load_feishu_credentials() -> Result<(String, String)> {
    // 1. 尝试从 Keychain 读取
    let id_from_keychain = keyring::Entry::new(KEYCHAIN_SERVICE, KEY_APP_ID)
        .ok()
        .and_then(|e| e.get_password().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let secret_from_keychain = keyring::Entry::new(KEYCHAIN_SERVICE, KEY_APP_SECRET)
        .ok()
        .and_then(|e| e.get_password().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let (Some(id), Some(secret)) = (id_from_keychain, secret_from_keychain) {
        return Ok((id, secret));
    }

    // 2. 降级从 SQLite settings 读取。resolve_settings_secret 会解出
    //    `keychain:v1:` 引用；老版本留下的明文值也照原样可用（legacy 分支）。
    if let Ok(conn) = crate::db::open_db() {
        let id_from_db = crate::db::get_setting(&conn, "feishu_app_id")
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let secret_from_db = crate::credentials::resolve_settings_secret(&conn, "feishu_app_secret")
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if let (Some(id), Some(secret)) = (id_from_db, secret_from_db) {
            return Ok((id, secret));
        }
    }

    anyhow::bail!("读取 app_id 失败，请先输入并保存飞书 App ID 与 App Secret")
}

// ============================================================
// FeishuAuth — Token 管理
// ============================================================

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FeishuTokenInfo {
    pub tenant_access_token: String,
    pub expire_at: u64, // Unix 时间戳（秒）
}

pub struct FeishuAuth {
    client: Client,
    token: Option<FeishuTokenInfo>,
}

impl Default for FeishuAuth {
    fn default() -> Self {
        Self::new()
    }
}

impl FeishuAuth {
    pub fn new() -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .build()
            .expect("创建 HTTP client 失败");
        Self {
            client,
            token: None,
        }
    }

    /// 获取 tenant_access_token（自动刷新）
    pub async fn get_token(&mut self) -> Result<String> {
        // 检查缓存是否有效（提前 60 秒刷新）
        if let Some(ref info) = self.token {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs();
            if now + 60 < info.expire_at {
                return Ok(info.tenant_access_token.clone());
            }
        }

        // 从 keychain 读取凭证
        let (app_id, app_secret) = load_feishu_credentials()?;

        // 请求新 token
        let resp = self
            .client
            .post("https://open.feishu.cn/open-apis/auth/v3/tenant_access_token/internal")
            .json(&serde_json::json!({
                "app_id": app_id,
                "app_secret": app_secret,
            }))
            .send()
            .await
            .context("请求 tenant_access_token 失败")?;

        let body: serde_json::Value = resp.json().await.context("解析 token 响应失败")?;

        if body["code"].as_i64().unwrap_or(-1) != 0 {
            let msg = body["msg"].as_str().unwrap_or("未知错误");
            anyhow::bail!("获取 token 失败: {}", msg);
        }

        let token_str = body["tenant_access_token"]
            .as_str()
            .context("响应中无 tenant_access_token")?
            .to_string();
        let expire = body["expire"].as_u64().unwrap_or(7200);

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();

        self.token = Some(FeishuTokenInfo {
            tenant_access_token: token_str.clone(),
            expire_at: now + expire,
        });

        Ok(token_str)
    }
}

// ============================================================
// RateLimiter — 令牌桶 + 429 处理
// ============================================================

pub struct RateLimiter {
    tokens: f64,
    max_tokens: f64,
    refill_rate: f64, // tokens per second
    last_refill: Instant,
    retry_after: Option<Instant>,
}

impl RateLimiter {
    pub fn new(max_per_second: f64) -> Self {
        Self {
            tokens: max_per_second,
            max_tokens: max_per_second,
            refill_rate: max_per_second,
            last_refill: Instant::now(),
            retry_after: None,
        }
    }

    /// 等待直到有可用 token
    pub async fn acquire(&mut self) {
        // 冷却期等待
        if let Some(retry_at) = self.retry_after {
            let now = Instant::now();
            if now < retry_at {
                tokio::time::sleep(retry_at - now).await;
            }
            self.retry_after = None;
        }

        loop {
            self.refill();
            if self.tokens >= 1.0 {
                self.tokens -= 1.0;
                return;
            }
            // 等待一个 token 填充的时间
            let wait = Duration::from_secs_f64(1.0 / self.refill_rate);
            tokio::time::sleep(wait).await;
        }
    }

    fn refill(&mut self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_refill).as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.refill_rate).min(self.max_tokens);
        self.last_refill = now;
    }

    /// 处理 429 响应
    pub fn handle_429(&mut self, retry_after_secs: u64) {
        self.retry_after = Some(Instant::now() + Duration::from_secs(retry_after_secs));
    }
}

// ============================================================
// 飞书 API 调用封装
// ============================================================

/// HTTP 方法
enum HttpMethod {
    Get,
    Post,
    Put,
}

/// 带限流和 429 重试的飞书 API 调用
async fn call_feishu_api(
    client: &Client,
    limiter: &mut RateLimiter,
    method: HttpMethod,
    url: &str,
    token: &str,
    body: Option<&serde_json::Value>,
) -> Result<serde_json::Value> {
    for _ in 0..3 {
        limiter.acquire().await;

        let response = match method {
            HttpMethod::Get => {
                client
                    .get(url)
                    .header("Authorization", format!("Bearer {}", token))
                    .send()
                    .await?
            }
            HttpMethod::Post => {
                let mut req = client
                    .post(url)
                    .header("Authorization", format!("Bearer {}", token));
                if let Some(b) = body {
                    req = req.json(b);
                }
                req.send().await?
            }
            HttpMethod::Put => {
                let mut req = client
                    .put(url)
                    .header("Authorization", format!("Bearer {}", token));
                if let Some(b) = body {
                    req = req.json(b);
                }
                req.send().await?
            }
        };

        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry_after = response
                .headers()
                .get("Retry-After")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(5);
            limiter.handle_429(retry_after);
            continue;
        }

        let status = response.status();
        let resp_body: serde_json::Value = response.json().await?;

        if !status.is_success() {
            anyhow::bail!("飞书 API 错误 ({}): {}", status, resp_body);
        }

        // 飞书的业务错误码是**HTTP 200 + body.code != 0**：字段被改名/删除、
        // 权限不足、单元格取值校验失败，全都是这个形状。原来只有读取类助手
        // 各自检查 code，两条写入路径（更新记录、创建记录）直接 `Ok(_) =>`
        // 当成成功——于是 sync_map 被标成 'synced'、attempts 归零、界面弹
        // "推送完成"，而数据一个字节都没进多维表格，再也不会被重试。
        // 收在这里，所有调用方一起生效。
        let code = resp_body["code"].as_i64().unwrap_or(0);
        if code != 0 {
            let msg = resp_body["msg"].as_str().unwrap_or("未知错误");
            anyhow::bail!("飞书 API 业务错误 [{}]: {}", code, msg);
        }

        return Ok(resp_body);
    }
    anyhow::bail!("飞书 API 调用超过最大重试次数")
}

// ============================================================
// 通用 Bitable API — 表结构发现 (v3.0)
// ============================================================

/// 飞书表信息
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BitableTableInfo {
    pub table_id: String,
    pub name: String,
    pub revision: Option<i64>,
}

/// 飞书字段信息
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BitableFieldInfo {
    pub field_id: String,
    pub field_name: String,
    #[serde(rename = "type")]
    pub field_type: i32,
    #[serde(rename = "ui_type")]
    pub ui_type: Option<String>,
    pub is_primary: Option<bool>,
    pub property: Option<serde_json::Value>,
    pub description: Option<serde_json::Value>,
}

/// 飞书记录信息
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BitableRecordInfo {
    pub record_id: String,
    pub fields: serde_json::Value,
    pub created_by: Option<serde_json::Value>,
    pub last_modified_by: Option<serde_json::Value>,
    pub created_time: Option<i64>,
    pub last_modified_time: Option<i64>,
}

/// 分页记录结果
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BitableRecordsPage {
    pub items: Vec<BitableRecordInfo>,
    pub has_more: bool,
    pub page_token: Option<String>,
    pub total: Option<i64>,
}

/// 获取多维表格中所有表的列表
pub async fn list_bitable_tables(app_token: &str) -> Result<Vec<BitableTableInfo>> {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0);
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()?;
    let token = auth.get_token().await?;

    let url = format!(
        "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables",
        app_token
    );
    let body = call_feishu_api(&client, &mut limiter, HttpMethod::Get, &url, &token, None).await?;

    if body["code"].as_i64().unwrap_or(-1) != 0 {
        let msg = body["msg"].as_str().unwrap_or("未知错误");
        anyhow::bail!("获取表列表失败: {}", msg);
    }

    let items = body["data"]["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    let tables: Vec<BitableTableInfo> = items
        .iter()
        .filter_map(|item| {
            Some(BitableTableInfo {
                table_id: item["table_id"].as_str()?.to_string(),
                name: item["name"].as_str().unwrap_or("").to_string(),
                revision: item["revision"].as_i64(),
            })
        })
        .collect();

    Ok(tables)
}

/// 获取指定表的所有字段定义
pub async fn list_bitable_fields(app_token: &str, table_id: &str) -> Result<Vec<BitableFieldInfo>> {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0);
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()?;
    let token = auth.get_token().await?;

    let url = format!(
        "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables/{}/fields",
        app_token, table_id
    );
    let body = call_feishu_api(&client, &mut limiter, HttpMethod::Get, &url, &token, None).await?;

    if body["code"].as_i64().unwrap_or(-1) != 0 {
        let msg = body["msg"].as_str().unwrap_or("未知错误");
        anyhow::bail!("获取字段列表失败: {}", msg);
    }

    let items = body["data"]["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    let fields: Vec<BitableFieldInfo> = items
        .iter()
        .filter_map(|item| {
            Some(BitableFieldInfo {
                field_id: item["field_id"].as_str()?.to_string(),
                field_name: item["field_name"].as_str().unwrap_or("").to_string(),
                field_type: item["type"].as_i64().unwrap_or(1) as i32,
                ui_type: item["ui_type"].as_str().map(|s| s.to_string()),
                is_primary: item["is_primary"].as_bool(),
                property: item.get("property").cloned(),
                description: item.get("description").cloned(),
            })
        })
        .collect();

    Ok(fields)
}

/// 获取指定表的记录（分页）
/// page_token 为空字符串时从第一页开始
pub async fn list_bitable_records(
    app_token: &str,
    table_id: &str,
    page_token: &str,
) -> Result<BitableRecordsPage> {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0);
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()?;
    let token = auth.get_token().await?;

    let mut url = format!(
        "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables/{}/records?page_size=500",
        app_token, table_id
    );
    if !page_token.is_empty() {
        url.push_str(&format!("&page_token={}", page_token));
    }

    let body = call_feishu_api(&client, &mut limiter, HttpMethod::Get, &url, &token, None).await?;

    if body["code"].as_i64().unwrap_or(-1) != 0 {
        let msg = body["msg"].as_str().unwrap_or("未知错误");
        anyhow::bail!("获取记录失败: {}", msg);
    }

    let items = body["data"]["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    let records: Vec<BitableRecordInfo> = items
        .iter()
        .filter_map(|item| {
            Some(BitableRecordInfo {
                record_id: item["record_id"].as_str()?.to_string(),
                fields: item.get("fields")?.clone(),
                created_by: item.get("created_by").cloned(),
                last_modified_by: item.get("last_modified_by").cloned(),
                created_time: item["created_time"].as_i64(),
                last_modified_time: item["last_modified_time"].as_i64(),
            })
        })
        .collect();

    Ok(BitableRecordsPage {
        items: records,
        has_more: body["data"]["has_more"].as_bool().unwrap_or(false),
        page_token: body["data"]["page_token"].as_str().map(|s| s.to_string()),
        total: body["data"]["total"].as_i64(),
    })
}

/// 一页响应里与分页有关的部分。
///
/// 抽成结构体是为了让翻页决策不依赖 HTTP：`list_bitable_records` 给的是
/// `BitableRecordsPage`，两个同步路径给的是原始 `body`，两者都能归一到这里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PageCursor {
    pub has_more: bool,
    pub page_token: Option<String>,
}

impl PageCursor {
    /// 从原始响应体读游标（两个同步路径用）。
    pub(crate) fn from_body(body: &serde_json::Value) -> Self {
        Self {
            has_more: body["data"]["has_more"].as_bool().unwrap_or(false),
            page_token: body["data"]["page_token"].as_str().map(|s| s.to_owned()),
        }
    }
}

/// 翻页决策：本页之后还有没有下一页，有的话用哪个令牌。
///
/// - `Ok(None)`：`has_more = false`，正常拉完，可以收工。
/// - `Ok(Some(token))`：用这个令牌拉下一页。
/// - `Err(...)`：**分页不完整**。调用方必须当失败处理，绝不能静默收工——
///   残缺的拉取算成成功，界面会显示"上次拉取：刚刚"而数据只搬了一半。
///
/// 三种不完整的情况：
/// 1. `has_more = true` 却没有 `page_token`：下一轮 URL 不带这个参数，
///    等于把第 1 页重新拉一遍，同一批记录被重复计入（sync_feishu_pull_inner
///    里还会全部 "skipped"），直到翻页上限耗尽。
/// 2. `page_token` 是空串：同上。
/// 3. `page_token` 是刚刚用过的那一个：翻页原地打转，永远到不了最后一页。
///    上游的令牌是单调推进的，重复只可能是响应被复用或串了页。
pub(crate) fn next_page_token(cursor: &PageCursor, used_tokens: &[String]) -> Result<Option<String>> {
    if !cursor.has_more {
        return Ok(None);
    }
    let token = cursor
        .page_token
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!("飞书响应标记 has_more=true 却没有 page_token，分页不完整")
        })?;
    if used_tokens.iter().any(|seen| seen == token) {
        anyhow::bail!("飞书返回了重复的 page_token，分页在原地打转，已中止");
    }
    Ok(Some(token.to_owned()))
}

/// 翻页决策在**同步路径**上的落地。
///
/// 返回 `true` 表示可以继续拉下一页（并把新令牌写回 `page_token`）；
/// 返回 `false` 表示到此为止。分页不完整时**必须写进 `errors`**——
/// 同步路径的约定是"有失败就不刷新成功时间戳"（见 `record_pull_outcome`），
/// 所以写进 errors 同时办成了两件事：用户看得到，时间戳不会撒谎。
/// 静默 `break` 是这条路径上原来的写法，也是它把残缺拉取算成成功的原因。
pub(crate) fn advance_sync_page(
    body: &serde_json::Value,
    page_token: &mut Option<String>,
    used_tokens: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> bool {
    match next_page_token(&PageCursor::from_body(body), used_tokens) {
        Ok(Some(token)) => {
            used_tokens.push(token.clone());
            *page_token = Some(token);
            true
        }
        Ok(None) => false,
        Err(error) => {
            log::warn!("飞书分页不完整，停止翻页: {error}");
            errors.push(format!("{error}"));
            false
        }
    }
}

/// 同步翻页的硬上限。
///
/// 两个同步路径原来是裸 `loop {}`：上游只要一直给 `has_more=true` 就永远
/// 停不下来。翻页决策本身已经会因缺令牌/重复令牌报错，这里再兜一层底——
/// 空页也继续翻页之后，这一层就是唯一的终止保证了。
const MAX_SYNC_PAGES: usize = 1000;

/// 同步成功后刷新状态。**有任何失败就不刷新时间戳**。
///
/// 原来无条件写 `feishu_last_pull_at`，于是 50 条里挂 40 条也显示
/// "上次拉取：刚刚 / 拉取记录数 10"，用户据此认为两边已经一致。
/// 抽成函数是为了让这条不变量在两个同步路径上只有一份实现，也能被直接测。
fn record_pull_outcome(conn: &Connection, report: &FeishuSyncReport) -> Result<()> {
    update_sync_metadata(conn, "feishu_last_pull_count", &report.pulled.to_string())?;
    if report.errors.is_empty() {
        update_sync_metadata(conn, "feishu_last_pull_at", &report.synced_at)?;
    }
    Ok(())
}

/// 自动翻页拉完全部记录（最多 `max_pages` 页）。
///
/// **分页不完整时返回 `Err`，绝不返回残缺列表**：调用方拿到一个短列表
/// 无法知道它少了多少，只会当成"这个表就这么点记录"。
/// 空页不是终止条件——`has_more=true` 且带着有效令牌时继续翻页。
async fn paginate<T, F, Fut>(max_pages: usize, mut fetch: F) -> Result<Vec<T>>
where
    F: FnMut(&str) -> Fut,
    Fut: std::future::Future<Output = Result<(Vec<T>, PageCursor)>>,
{
    let mut all = Vec::new();
    let mut page_token = String::new();
    let mut used_tokens: Vec<String> = Vec::new();
    for _ in 0..max_pages {
        let (items, cursor) = fetch(&page_token).await?;
        all.extend(items);
        match next_page_token(&cursor, &used_tokens)? {
            Some(token) => {
                used_tokens.push(token.clone());
                page_token = token;
            }
            None => break,
        }
    }
    Ok(all)
}

/// 获取所有记录（自动分页，最多获取 max_pages 页）
pub async fn list_all_bitable_records(
    app_token: &str,
    table_id: &str,
    max_pages: usize,
) -> Result<Vec<BitableRecordInfo>> {
    paginate(max_pages, |page_token: &str| {
        // 令牌必须归 async 块所有：闭包的入参借自调用点，直接搬进 async move
        // 会让返回的 future 带上借用的生命周期，与 `FnMut(&str) -> Fut` 的
        // 单类型约束对不上。
        let page_token = page_token.to_owned();
        async move {
            let page = list_bitable_records(app_token, table_id, &page_token).await?;
            Ok((
                page.items,
                PageCursor {
                    has_more: page.has_more,
                    page_token: page.page_token,
                },
            ))
        }
    })
    .await
}

/// 飞书字段类型码 → 类型名
pub fn feishu_type_name(type_code: i32) -> &'static str {
    match type_code {
        1 => "Text",
        2 => "Number",
        3 => "SingleSelect",
        4 => "MultiSelect",
        5 => "DateTime",
        7 => "Checkbox",
        11 => "User",
        13 => "Phone",
        15 => "Url",
        17 => "Attachment",
        18 => "SingleLink",
        19 => "Lookup",
        20 => "Formula",
        21 => "DuplexLink",
        22 => "Location",
        23 => "GroupChat",
        1001 => "CreatedTime",
        1002 => "ModifiedTime",
        1003 => "CreatedUser",
        1004 => "ModifiedUser",
        1005 => "AutoNumber",
        3001 => "Button",
        _ => "Unknown",
    }
}

/// 飞书字段类型码 → 本地 SQLite 类型
pub fn feishu_type_to_sqlite(type_code: i32) -> &'static str {
    match type_code {
        1 => "TEXT",
        2 => "REAL",
        3 => "TEXT",
        4 => "TEXT",
        5 => "TEXT",
        7 => "INTEGER",
        11 => "TEXT",
        13 => "TEXT",
        15 => "TEXT",
        17 => "TEXT",
        18 => "TEXT",
        19 => "TEXT",
        20 => "TEXT",
        21 => "TEXT",
        22 => "TEXT",
        23 => "TEXT",
        1001 => "TEXT",
        1002 => "TEXT",
        1003 => "TEXT",
        1004 => "TEXT",
        1005 => "TEXT",
        _ => "TEXT",
    }
}

/// 飞书字段是否可推送（Formula/Lookup/Button/CreatedTime/ModifiedTime 不可推送）
#[allow(dead_code)]
pub fn feishu_type_pushable(type_code: i32) -> bool {
    !matches!(type_code, 19 | 20 | 3001 | 1001 | 1002 | 1003 | 1004 | 1005)
}

/// 从飞书记录中提取字段值为字符串
pub fn extract_field_value_as_string(value: &serde_json::Value, field_type: i32) -> Option<String> {
    match field_type {
        // Text, Phone, Url → 直接取字符串
        1 | 13 | 15 => value.as_str().map(|s| s.to_string()),
        // Number → 转字符串
        2 => value.as_f64().map(|n| n.to_string()),
        // SingleSelect
        3 => extract_single_select(value),
        // MultiSelect → JSON array
        4 => extract_multi_select_json(value),
        // DateTime → YYYY-MM-DD
        5 => extract_datetime(value),
        // Checkbox → 0/1
        7 => value
            .as_bool()
            .map(|b| if b { "1".to_string() } else { "0".to_string() }),
        // User, Attachment, SingleLink, DuplexLink, Location, GroupChat → JSON
        11 | 17 | 18 | 21 | 22 | 23 => {
            if value.is_null() {
                None
            } else {
                Some(value.to_string())
            }
        }
        // Formula → as string
        20 => match value {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            serde_json::Value::Bool(b) => Some(b.to_string()),
            serde_json::Value::Array(arr) => {
                // Formula arrays are usually text segments
                let text: String = arr
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join("");
                if text.is_empty() {
                    None
                } else {
                    Some(text)
                }
            }
            _ => None,
        },
        // Lookup → typically array, take as JSON
        19 => {
            if value.is_null() || value.as_array().is_some_and(|a| a.is_empty()) {
                None
            } else {
                Some(value.to_string())
            }
        }
        // AutoNumber → string
        1005 => value.as_str().map(|s| s.to_string()),
        // CreatedTime/ModifiedTime → datetime
        1001 | 1002 => {
            if let Some(ms) = value.as_i64() {
                let dt = chrono::DateTime::from_timestamp_millis(ms)?.naive_utc();
                Some(dt.format("%Y-%m-%d %H:%M:%S").to_string())
            } else {
                value.as_str().map(|s| s.to_string())
            }
        }
        // CreatedUser/ModifiedUser → JSON
        1003 | 1004 => {
            if value.is_null() {
                None
            } else {
                Some(value.to_string())
            }
        }
        // Unknown → as string
        _ => {
            if value.is_null() {
                None
            } else {
                match value {
                    serde_json::Value::String(s) => Some(s.clone()),
                    serde_json::Value::Number(n) => Some(n.to_string()),
                    serde_json::Value::Bool(b) => Some(b.to_string()),
                    _ => Some(value.to_string()),
                }
            }
        }
    }
}

/// 本地值字符串 → 飞书字段值
pub fn local_value_to_feishu(value: &str, field_type: i32) -> serde_json::Value {
    let v = value.trim();
    match field_type {
        // Text, Phone, Url
        1 | 13 | 15 => serde_json::json!(v),
        // Number
        2 => {
            if let Ok(n) = v.parse::<f64>() {
                serde_json::json!(n)
            } else {
                serde_json::json!(v)
            }
        }
        // SingleSelect
        3 => serde_json::json!(v),
        // MultiSelect
        4 => {
            if let Ok(arr) = serde_json::from_str::<Vec<String>>(v) {
                serde_json::json!(arr)
            } else {
                serde_json::json!([v])
            }
        }
        // DateTime → milliseconds timestamp
        5 => {
            if let Ok(dt) = chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d") {
                let ts = dt
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp_millis();
                serde_json::json!(ts)
            } else if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S") {
                serde_json::json!(dt.and_utc().timestamp_millis())
            } else {
                serde_json::json!(v)
            }
        }
        // Checkbox
        7 => serde_json::json!(v == "1" || v.to_lowercase() == "true"),
        // JSON-based fields
        11 | 17 | 18 | 19 | 21 | 22 | 23 => {
            serde_json::from_str(v).unwrap_or_else(|_| serde_json::json!(v))
        }
        // Formula → don't push
        20 => serde_json::Value::Null,
        // Everything else as string
        _ => serde_json::json!(v),
    }
}

// ============================================================
// 字段映射：Casy ↔ 飞书
// ============================================================

/// Casy DB 列名 → 飞书字段名
pub const FIELD_MAP: &[(&str, &str)] = &[
    ("case_name", "案件信息"),
    ("case_no", "案号"),
    ("internal_no", "内部卷号"),
    ("cause_action", "案由"),
    ("client_name", "客户名称"),
    ("our_role", "我方诉讼地位"),
    ("opponent_name", "对方名称"),
    ("opponent_role", "诉讼地位"),
    ("opponent_firm", "对方代理律所"),
    ("opponent_agent", "对方代理人"),
    ("court", "审理机关"),
    ("judge_panel", "合议庭"),
    ("clerk", "书记员"),
    ("attorneys", "代理人"),
    ("case_level", "审级"),
    ("case_progress", "案件进展"),
    ("case_result", "案件结果"),
    ("patent_name", "专利名称"),
    ("patent_app_no", "专利申请号"),
    ("procedure_type", "诉讼程序"),
    ("filing_date", "立案"),
    ("complaint_received_date", "收到起诉状时间"),
    ("trial_date", "开庭|口审"),
    ("trial2_date", "二次开庭|口审"),
    ("trial3_date", "三次开庭丨口审"),
    ("verdict_type", "收到判决/裁定/决定类型"),
    ("verdict_date", "收到判决/裁定/决定时间"),
    ("notes", "备注"),
];

/// 从飞书记录提取单选值
fn extract_single_select(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        }
        serde_json::Value::Array(arr) => {
            arr.first().and_then(|v| v.as_str()).map(|s| s.to_string())
        }
        serde_json::Value::Object(obj) => obj
            .get("text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        _ => None,
    }
}

/// 从飞书记录提取日期时间（毫秒时间戳 → YYYY-MM-DD）
fn extract_datetime(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Number(n) => {
            let ms = n.as_i64()?;
            if ms == 0 {
                return None;
            }
            let dt = chrono::DateTime::from_timestamp_millis(ms)?.naive_utc();
            Some(dt.format("%Y-%m-%d").to_string())
        }
        serde_json::Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        }
        _ => None,
    }
}

/// 从飞书多选字段提取 JSON 数组字符串
fn extract_multi_select_json(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Array(arr) => {
            let items: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect();
            if items.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string()))
            }
        }
        serde_json::Value::String(s) => {
            if s.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&[s]).unwrap_or_else(|_| "[]".to_string()))
            }
        }
        _ => None,
    }
}

/// 本地日期字符串 → 飞书毫秒时间戳
fn date_to_feishu_ms(value: &Option<String>) -> Option<serde_json::Value> {
    let s = value.as_ref()?;
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let dt = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    let ts = dt.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis();
    Some(serde_json::json!(ts))
}

/// 本地 JSON 数组字符串 → 飞书多选值
fn json_array_to_feishu_multi(value: &Option<String>) -> Option<serde_json::Value> {
    let s = value.as_ref()?;
    let arr: Vec<String> = serde_json::from_str(s).ok()?;
    if arr.is_empty() {
        None
    } else {
        Some(serde_json::json!(arr))
    }
}

// ============================================================
// Sync Report
// ============================================================

#[derive(Debug, Serialize, Deserialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FeishuSyncReport {
    pub pulled: usize,
    pub pushed: usize,
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub synced_at: String,
}

// ============================================================
// PULL：从飞书拉取到本地
// ============================================================

pub async fn sync_feishu_pull_inner(app_token: &str, table_id: &str) -> Result<FeishuSyncReport> {
    crate::processing::tracked("sync","飞书拉取",async {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0); // 保守限流
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()?;

    let mut report = FeishuSyncReport {
        pulled: 0,
        pushed: 0,
        created: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
        synced_at: now_local(),
    };

    let conn = crate::db::open_db()?;
    let mut page_token: Option<String> = None;
    let mut used_tokens: Vec<String> = Vec::new();

    for page_index in 0..MAX_SYNC_PAGES {
        let token = auth.get_token().await?;

        // 构建请求 URL
        let mut url = format!(
            "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables/{}/records?page_size=200",
            app_token, table_id
        );
        if let Some(ref pt) = page_token {
            url.push_str(&format!("&page_token={}", pt));
        }

        let body =
            call_feishu_api(&client, &mut limiter, HttpMethod::Get, &url, &token, None).await?;

        if body["code"].as_i64().unwrap_or(-1) != 0 {
            let msg = body["msg"].as_str().unwrap_or("未知错误");
            anyhow::bail!("获取记录失败: {}", msg);
        }

        let items = body["data"]["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        // 空页不再是"停止翻页"的理由：has_more=true 却给空页时下面跟着令牌
        // 继续走，只有 has_more=false 才是真的拉完了。原来无条件 break，
        // 于是一次空页就把一次还没拉完的同步静默收尾、还刷上成功时间戳。
        // items 为空时下面的 for 自然是空转，不需要额外的分支。
        for item in &items {
            match pull_one_record(&conn, item) {
                Ok(action) => {
                    report.pulled += 1;
                    match action.as_str() {
                        "created" => report.created += 1,
                        "updated" => report.updated += 1,
                        _ => report.skipped += 1,
                    }
                }
                Err(e) => {
                    report.errors.push(format!("{}", e));
                }
            }
        }

        // 翻页。has_more=true 却没有 page_token（或令牌重复）时，advance_sync_page
        // 会把"分页不完整"写进 report.errors——于是时间戳不会被刷新，
        // 用户在界面上看得到这次同步没做完。静默 break 是原来的写法。
        if !advance_sync_page(&body, &mut page_token, &mut used_tokens, &mut report.errors) {
            break;
        }

        // 限流间隔
        tokio::time::sleep(Duration::from_millis(200)).await;
        if page_index + 1 == MAX_SYNC_PAGES {
            log::warn!("飞书拉取达到单次翻页上限 {MAX_SYNC_PAGES} 页，本次同步可能不完整");
        }
    }

    record_pull_outcome(&conn, &report)?;

    Ok(report)

    }).await
}

/// 处理单条飞书记录的 pull
fn remote_record_version(item: &serde_json::Value) -> Result<String> {
    for key in ["last_modified_time", "created_time"] {
        let value = &item[key];
        if let Some(timestamp) = value.as_i64() {
            return Ok(timestamp.to_string());
        }
        if let Some(timestamp) = value.as_str().filter(|value| !value.is_empty()) {
            return Ok(timestamp.to_owned());
        }
    }
    anyhow::bail!("飞书记录缺少有效更新时间，未覆盖本地数据")
}

fn pull_one_record(conn: &Connection, item: &serde_json::Value) -> Result<String> {
    let tx = conn.unchecked_transaction()?;
    let conn = &tx;
    let record_id = item["record_id"].as_str().context("记录缺少 record_id")?;
    let fields = &item["fields"];

    // 查 sync_map。**必须带 local_table**：sync_map 的唯一键是
    // (local_table, local_id, remote_source)，remote_id 本身不唯一。少了这个条件，
    // 同一张飞书表先按本地表 cases 导入、再改成 tasks 导入第二次时，
    // tasks 这一轮会解析到 cases 的映射，然后把用户的案件行改掉。
    // 这条 pull 路径写死是 cases（下面就是 update_local_case / insert_case_from_feishu）。
    let existing: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT local_id, sync_status, remote_updated FROM sync_map
             WHERE remote_id = ?1 AND remote_source = 'feishu' AND local_table = 'cases'",
            params![record_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;

    if let Some((local_id, _status, old_remote_updated)) = existing {
        // 已有映射 — 检查飞书端是否更新
        let new_remote_updated = remote_record_version(item)?;

        if old_remote_updated.as_deref() == Some(new_remote_updated.as_str())
            && !new_remote_updated.is_empty()
        {
            return Ok("skipped".to_string());
        }

        let locally_changed: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM cases c JOIN sync_map sm ON sm.local_id=c.id
             WHERE sm.remote_id=?1 AND sm.remote_source='feishu' AND sm.local_table='cases'
             AND (c.updated_at >= COALESCE(sm.last_synced_at,'') OR sm.sync_status != 'synced'))",
            [record_id], |row| row.get(0),
        )?;
        anyhow::ensure!(!locally_changed, "飞书记录 {record_id} 与本地修改冲突，请先核对，未覆盖本地数据");

        // 飞书更新了 → 更新本地
        update_local_case(conn, &local_id, fields)?;

        conn.execute(
            "UPDATE sync_map SET remote_updated = ?1, sync_status = 'synced',
             last_synced_at = ?2 WHERE remote_id = ?3 AND remote_source = 'feishu' AND local_table = 'cases'",
            params![new_remote_updated, now_local(), record_id],
        )?;

        tx.commit()?;
        Ok("updated".to_string())
    } else {
        // 新记录 → INSERT
        let local_id = insert_case_from_feishu(conn, fields)?;

        let remote_updated = remote_record_version(item)?;

        conn.execute(
            "INSERT INTO sync_map (id, local_table, local_id, remote_id, remote_source,
             remote_updated, sync_status, last_synced_at)
             VALUES (?1, 'cases', ?2, ?3, 'feishu', ?4, 'synced', ?5)",
            params![new_id(), local_id, record_id, remote_updated, now_local()],
        )?;

        tx.commit()?;
        Ok("created".to_string())
    }
}

/// 从飞书字段创建本地案件
fn insert_case_from_feishu(conn: &Connection, fields: &serde_json::Value) -> Result<String> {
    let case_name = fields["案件信息"].as_str().unwrap_or("").trim();
    if case_name.is_empty() {
        anyhow::bail!("案件名称为空");
    }

    let local_id = new_id();
    let track = match extract_single_select(&fields["案由"]).as_deref() {
        Some("专利无效") => "patent_invalidation",
        Some(
            "专利侵权" | "技术秘密" | "著作权权属" | "专利权属" | "外观侵权" | "恶意诉讼不正当竞争",
        ) => "civil_tort",
        Some("专利行政" | "商标行政") => "admin_litigation",
        _ => "other",
    };

    conn.execute(
        "INSERT INTO cases (id, track, case_name, case_no, internal_no, cause_action,
         client_name, our_role, opponent_name, opponent_role, opponent_firm, opponent_agent,
         court, judge_panel, clerk, attorneys, case_level, case_progress, case_result,
         patent_name, patent_app_no, procedure_type,
         filing_date, complaint_received_date, trial_date, trial2_date, trial3_date,
         verdict_type, verdict_date, notes, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,
                 ?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32)",
        params![
            local_id,
            track,
            case_name,
            fields["案号"].as_str().unwrap_or(""),
            fields["内部卷号"].as_str().unwrap_or(""),
            extract_single_select(&fields["案由"]).unwrap_or_default(),
            fields["客户名称"].as_str().unwrap_or(""),
            fields["我方诉讼地位"].as_str().unwrap_or(""),
            fields["对方名称"].as_str().unwrap_or(""),
            extract_single_select(&fields["诉讼地位"]).unwrap_or_default(),
            fields["对方代理律所"].as_str().unwrap_or(""),
            fields["对方代理人"].as_str().unwrap_or(""),
            extract_single_select(&fields["审理机关"]).unwrap_or_default(),
            fields["合议庭"].as_str().unwrap_or(""),
            fields["书记员"].as_str().unwrap_or(""),
            extract_multi_select_json(&fields["代理人"]),
            extract_single_select(&fields["审级"]).unwrap_or_default(),
            extract_single_select(&fields["案件进展"]).unwrap_or_default(),
            extract_single_select(&fields["案件结果"]).unwrap_or_default(),
            fields["专利名称"].as_str().unwrap_or(""),
            fields["专利申请号"].as_str().unwrap_or(""),
            extract_single_select(&fields["诉讼程序"]).unwrap_or_default(),
            extract_datetime(&fields["立案"]),
            extract_datetime(&fields["收到起诉状时间"]),
            extract_datetime(&fields["开庭|口审"]),
            extract_datetime(&fields["二次开庭|口审"]),
            extract_datetime(&fields["三次开庭丨口审"]),
            extract_single_select(&fields["收到判决/裁定/决定类型"]),
            extract_datetime(&fields["收到判决/裁定/决定时间"]),
            fields["备注"].as_str().unwrap_or(""),
            now_local(),
            now_local(),
        ],
    )?;

    Ok(local_id)
}

/// 更新本地案件（从飞书数据）
fn update_local_case(conn: &Connection, local_id: &str, fields: &serde_json::Value) -> Result<()> {
    let mut sql = String::from("UPDATE cases SET updated_at = datetime('now','localtime')");
    let mut param_idx = 1;
    let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    // 文本字段
    let text_fields = [
        ("案件信息", "case_name"),
        ("案号", "case_no"),
        ("内部卷号", "internal_no"),
        ("客户名称", "client_name"),
        ("我方诉讼地位", "our_role"),
        ("对方名称", "opponent_name"),
        ("对方代理律所", "opponent_firm"),
        ("对方代理人", "opponent_agent"),
        ("合议庭", "judge_panel"),
        ("书记员", "clerk"),
        ("专利名称", "patent_name"),
        ("专利申请号", "patent_app_no"),
        ("备注", "notes"),
    ];

    for (feishu_key, db_col) in &text_fields {
        if let Some(val) = fields[*feishu_key].as_str() {
            sql.push_str(&format!(", {} = ?{}", db_col, param_idx));
            params_vec.push(Box::new(val.to_string()));
            param_idx += 1;
        }
    }

    // 单选字段
    let select_fields = [
        ("案由", "cause_action"),
        ("诉讼地位", "opponent_role"),
        ("审理机关", "court"),
        ("审级", "case_level"),
        ("案件进展", "case_progress"),
        ("案件结果", "case_result"),
        ("诉讼程序", "procedure_type"),
        ("收到判决/裁定/决定类型", "verdict_type"),
    ];

    for (feishu_key, db_col) in &select_fields {
        if let Some(val) = extract_single_select(&fields[*feishu_key]) {
            sql.push_str(&format!(", {} = ?{}", db_col, param_idx));
            params_vec.push(Box::new(val));
            param_idx += 1;
        }
    }

    // 多选字段
    if let Some(val) = extract_multi_select_json(&fields["代理人"]) {
        sql.push_str(&format!(", attorneys = ?{}", param_idx));
        params_vec.push(Box::new(val));
        param_idx += 1;
    }

    // 日期字段
    let date_fields = [
        ("立案", "filing_date"),
        ("收到起诉状时间", "complaint_received_date"),
        ("开庭|口审", "trial_date"),
        ("二次开庭|口审", "trial2_date"),
        ("三次开庭丨口审", "trial3_date"),
        ("收到判决/裁定/决定时间", "verdict_date"),
    ];

    for (feishu_key, db_col) in &date_fields {
        if let Some(val) = extract_datetime(&fields[*feishu_key]) {
            sql.push_str(&format!(", {} = ?{}", db_col, param_idx));
            params_vec.push(Box::new(val));
            param_idx += 1;
        }
    }

    sql.push_str(&format!(" WHERE id = ?{}", param_idx));
    params_vec.push(Box::new(local_id.to_string()));

    let param_refs: Vec<&dyn rusqlite::types::ToSql> =
        params_vec.iter().map(|p| p.as_ref()).collect();
    conn.execute(&sql, param_refs.as_slice())?;

    Ok(())
}

// ============================================================
// PUSH：本地推送到飞书
// ============================================================

pub async fn sync_feishu_push_inner(app_token: &str, table_id: &str) -> Result<FeishuSyncReport> {
    crate::processing::tracked("sync","飞书推送",async {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0);
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()?;

    let mut report = FeishuSyncReport {
        pulled: 0,
        pushed: 0,
        created: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
        synced_at: now_local(),
    };

    let conn = crate::db::open_db()?;

    // 查询需要 push 的记录：local_newer 或没有映射的新记录
    let push_items = get_push_items(&conn)?;

    for item in push_items {
        let token = auth.get_token().await?;

        let fields_json = build_feishu_fields(&conn, &item.local_id)?;

        if let Some(ref remote_id) = item.remote_id {
            // 更新已有记录
            let url = format!(
                "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables/{}/records/{}",
                app_token, table_id, remote_id
            );
            let put_body = serde_json::json!({ "fields": fields_json });
            match call_feishu_api(
                &client,
                &mut limiter,
                HttpMethod::Put,
                &url,
                &token,
                Some(&put_body),
            )
            .await
            {
                Ok(_) => {
                    conn.execute(
                        "UPDATE sync_map SET sync_status = 'synced', last_synced_at = ?1,
                         local_updated = ?2, attempts = 0, last_attempt_at = NULL WHERE id = ?3",
                        params![now_local(), now_local(), item.map_id],
                    )?;
                    report.pushed += 1;
                    report.updated += 1;
                }
                Err(e) => {
                    let attempts = item.attempts + 1;
                    let status = if attempts >= FEISHU_PUSH_MAX_ATTEMPTS {
                        "push_failed"
                    } else {
                        "local_newer"
                    };
                    conn.execute(
                        "UPDATE sync_map SET sync_status = ?1, attempts = ?2, last_attempt_at = ?3,
                         last_synced_at = ?4 WHERE id = ?5",
                        params![status, attempts, now_local(), now_local(), item.map_id],
                    )?;
                    report
                        .errors
                        .push(format!("推送失败 ({}): {}", item.local_id, e));
                }
            }
        } else {
            // 创建新记录
            let url = format!(
                "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables/{}/records",
                app_token, table_id
            );
            let post_body = serde_json::json!({ "fields": fields_json });
            match call_feishu_api(
                &client,
                &mut limiter,
                HttpMethod::Post,
                &url,
                &token,
                Some(&post_body),
            )
            .await
            {
                Ok(body) => {
                    // 创建成功但没有 record_id 时不能写空串：`remote_id = ''`
                    // 是 Some("") 而不是 None，下一次推送会走 PUT
                    // `.../records/` 这条路，永远失败；而 get_push_items 的
                    // `updated_at > last_synced_at` 也不会再选中这一行。
                    // 宁可报错走 attempts/backoff，让用户看到"创建失败"。
                    let new_remote_id = body["data"]["record"]["record_id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .ok_or_else(|| {
                            anyhow::anyhow!("飞书创建响应缺少 record_id：{}", body)
                        })?;
                    conn.execute(
                        "UPDATE sync_map SET remote_id = ?1, sync_status = 'synced',
                         last_synced_at = ?2, local_updated = ?3, attempts = 0,
                         last_attempt_at = NULL WHERE id = ?4",
                        params![new_remote_id, now_local(), now_local(), item.map_id],
                    )?;
                    report.pushed += 1;
                    report.created += 1;
                }
                Err(e) => {
                    let attempts = item.attempts + 1;
                    let status = if attempts >= FEISHU_PUSH_MAX_ATTEMPTS {
                        "push_failed"
                    } else {
                        "local_newer"
                    };
                    conn.execute(
                        "UPDATE sync_map SET sync_status = ?1, attempts = ?2, last_attempt_at = ?3,
                         last_synced_at = ?4 WHERE id = ?5",
                        params![status, attempts, now_local(), now_local(), item.map_id],
                    )?;
                    report
                        .errors
                        .push(format!("创建失败 ({}): {}", item.local_id, e));
                }
            }
        }

        // 限流间隔
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // 更新同步状态。同样：有失败就不刷新，别让"推送完成"掩盖 40 条失败。
    if report.errors.is_empty() {
        update_sync_metadata(&conn, "feishu_last_push_at", &report.synced_at)?;
        update_sync_metadata(&conn, "feishu_last_push_count", &report.pushed.to_string())?;
    }

    Ok(report)

    }).await
}

/// Push 待处理项
struct PushItem {
    map_id: String,
    local_id: String,
    remote_id: Option<String>,
    attempts: i64,
    last_attempt_at: Option<String>,
}

/// 获取需要 push 的记录（含退避窗口过滤与 push_failed 每日重试）
fn get_push_items(conn: &Connection) -> Result<Vec<PushItem>> {
    let mut stmt = conn.prepare(
        "SELECT id, local_id, remote_id, attempts, last_attempt_at FROM sync_map
         WHERE remote_source = 'feishu' AND (
             sync_status = 'local_newer'
             OR (sync_status = 'push_failed' AND COALESCE(last_attempt_at, '1970-01-01 00:00:00') <= datetime('now','localtime','-24 hours'))
         )
         UNION ALL
         SELECT sm.id, sm.local_id, sm.remote_id, sm.attempts, sm.last_attempt_at
         FROM sync_map sm
         JOIN cases c ON c.id = sm.local_id
         WHERE sm.remote_source = 'feishu' AND sm.sync_status = 'synced'
           AND c.updated_at > COALESCE(sm.last_synced_at, '1970-01-01')",
    )?;

    let items = stmt
        .query_map([], |row| {
            Ok(PushItem {
                map_id: row.get(0)?,
                local_id: row.get(1)?,
                remote_id: row.get(2)?,
                attempts: row.get(3)?,
                last_attempt_at: row.get(4)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|item| !in_push_backoff(item.attempts, item.last_attempt_at.as_deref()))
        .collect();

    Ok(items)
}

/// 从本地案件构建飞书字段 JSON
fn build_feishu_fields(conn: &Connection, local_id: &str) -> Result<serde_json::Value> {
    let mut stmt = conn.prepare("SELECT * FROM cases WHERE id = ?1")?;
    let case = stmt.query_row(params![local_id], |row| {
        Ok(serde_json::json!({
            "case_name": row.get::<_, Option<String>>("case_name")?,
            "case_no": row.get::<_, Option<String>>("case_no")?,
            "internal_no": row.get::<_, Option<String>>("internal_no")?,
            "cause_action": row.get::<_, Option<String>>("cause_action")?,
            "client_name": row.get::<_, Option<String>>("client_name")?,
            "our_role": row.get::<_, Option<String>>("our_role")?,
            "opponent_name": row.get::<_, Option<String>>("opponent_name")?,
            "opponent_role": row.get::<_, Option<String>>("opponent_role")?,
            "opponent_firm": row.get::<_, Option<String>>("opponent_firm")?,
            "opponent_agent": row.get::<_, Option<String>>("opponent_agent")?,
            "court": row.get::<_, Option<String>>("court")?,
            "judge_panel": row.get::<_, Option<String>>("judge_panel")?,
            "clerk": row.get::<_, Option<String>>("clerk")?,
            "attorneys": row.get::<_, Option<String>>("attorneys")?,
            "case_level": row.get::<_, Option<String>>("case_level")?,
            "case_progress": row.get::<_, Option<String>>("case_progress")?,
            "case_result": row.get::<_, Option<String>>("case_result")?,
            "patent_name": row.get::<_, Option<String>>("patent_name")?,
            "patent_app_no": row.get::<_, Option<String>>("patent_app_no")?,
            "procedure_type": row.get::<_, Option<String>>("procedure_type")?,
            "filing_date": row.get::<_, Option<String>>("filing_date")?,
            "complaint_received_date": row.get::<_, Option<String>>("complaint_received_date")?,
            "trial_date": row.get::<_, Option<String>>("trial_date")?,
            "trial2_date": row.get::<_, Option<String>>("trial2_date")?,
            "trial3_date": row.get::<_, Option<String>>("trial3_date")?,
            "verdict_type": row.get::<_, Option<String>>("verdict_type")?,
            "verdict_date": row.get::<_, Option<String>>("verdict_date")?,
            "notes": row.get::<_, Option<String>>("notes")?,
        }))
    })?;

    // 转换为飞书字段格式
    let mut fields = serde_json::Map::new();

    for &(db_col, feishu_key) in FIELD_MAP {
        if let Some(val) = case.get(db_col) {
            match val {
                serde_json::Value::String(s) if !s.is_empty() => {
                    // 日期字段需要转为毫秒时间戳
                    let date_fields = [
                        "filing_date",
                        "complaint_received_date",
                        "trial_date",
                        "trial2_date",
                        "trial3_date",
                        "verdict_date",
                    ];
                    if date_fields.contains(&db_col) {
                        if let Some(ms) = date_to_feishu_ms(&Some(s.clone())) {
                            fields.insert(feishu_key.to_string(), ms);
                        }
                    }
                    // 多选字段
                    else if db_col == "attorneys" {
                        if let Some(arr) = json_array_to_feishu_multi(&Some(s.clone())) {
                            fields.insert(feishu_key.to_string(), arr);
                        }
                    }
                    // 单选/文本字段
                    else {
                        fields.insert(feishu_key.to_string(), serde_json::json!(s));
                    }
                }
                _ => {}
            }
        }
    }

    Ok(serde_json::Value::Object(fields))
}

// ============================================================
// 同步元数据辅助
// =================================================/// 读取同步元数据
pub fn get_sync_metadata(conn: &Connection, key: &str) -> Result<Option<String>> {
    let result = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get::<_, String>(0),
        )
        .ok();
    Ok(result)
}

/// 更新同步元数据
pub fn update_sync_metadata(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![key, value],
    )?;
    Ok(())
}

/// 测试飞书连通性（支持直接传入临时 App ID / Secret 或读取已持久化凭据）
pub async fn test_feishu_connection_inner(
    app_id_opt: Option<String>,
    app_secret_opt: Option<String>,
) -> Result<String> {
    let (app_id, app_secret) = match (app_id_opt, app_secret_opt) {
        (Some(id), Some(secret)) if !id.trim().is_empty() && !secret.trim().is_empty() => {
            (id.trim().to_string(), secret.trim().to_string())
        }
        _ => load_feishu_credentials()?,
    };

    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(20))
        .build()?;

    let resp = client
        .post("https://open.feishu.cn/open-apis/auth/v3/tenant_access_token/internal")
        .json(&serde_json::json!({
            "app_id": app_id,
            "app_secret": app_secret,
        }))
        .send()
        .await
        .context("无法连接飞书开放平台服务器，请检查网络")?;

    let body: serde_json::Value = resp.json().await.context("解析飞书鉴权响应失败")?;

    let code = body["code"].as_i64().unwrap_or(-1);
    if code != 0 {
        let msg = body["msg"].as_str().unwrap_or("未知错误");
        anyhow::bail!("飞书鉴权失败 [错误码 {}]: {}", code, msg);
    }

    Ok("飞书自建应用鉴权成功！".to_string())
}

/// Passive status checks must not unlock Keychain. Credentials saved by Casy have
/// a copy in the encrypted database; legacy Keychain-only entries are discovered
/// when the user explicitly tests or starts a sync.
pub fn feishu_configuration(conn: &Connection) -> Result<(bool, Option<String>)> {
    let id = crate::db::get_setting(conn, "feishu_app_id")?
        .map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let has_secret = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key='feishu_app_secret' AND length(trim(value)) > 0)",
        [], |row| row.get::<_, bool>(0),
    )?;
    Ok((id.is_some() && has_secret, id))
}

/// 检查本地配置是否齐全，不验证或读取系统凭据。
pub fn is_feishu_configured() -> bool {
    crate::db::open_db().and_then(|conn| feishu_configuration(&conn)).map(|s| s.0).unwrap_or(false)
}

/// Only allow SQL identifiers that are real columns of a known local table.
/// Prevents IPC-controlled `local_table`/`local_column` from becoming SQL injection.
pub(crate) fn validate_sync_identifier(conn: &rusqlite::Connection, table: &str, column: Option<&str>) -> Result<()> {
    anyhow::ensure!(
        !table.is_empty()
            && table.len() <= 64
            && table.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "非法本地表名"
    );
    let allowed_tables = ["cases", "tasks", "hearings", "case_logs", "knowledge_items", "drafts", "projects", "persons"];
    anyhow::ensure!(allowed_tables.contains(&table), "不允许同步到表 {table}");
    if let Some(column) = column {
        anyhow::ensure!(
            !column.is_empty()
                && column.len() <= 64
                && column.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "非法本地列名"
        );
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let exists = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|name| name == column);
        anyhow::ensure!(exists, "表 {table} 不存在列 {column}");
    }
    Ok(())
}

// ============================================================
// 通用同步引擎 (v3.0) — 基于映射配置的 Pull/Push
// ============================================================

/// 通用映射条目（从 commands/sync.rs 传入）
pub struct SyncMappingEntry {
    pub feishu_field_name: String,
    pub feishu_field_type: i32,
    pub local_column: String,
    pub sync_direction: String,
    pub is_formula: bool,
    pub is_link: bool,
}

/// 通用 Pull：从飞书拉取变更到本地表（基于映射配置）
pub async fn sync_table_pull(
    app_token: &str,
    table_id: &str,
    local_table: &str,
    mappings: &[SyncMappingEntry],
) -> Result<FeishuSyncReport> {
    crate::processing::tracked("sync","飞书关联表拉取",async {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0);
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()?;

    let mut report = FeishuSyncReport {
        pulled: 0,
        pushed: 0,
        created: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
        synced_at: now_local(),
    };

    let conn = crate::db::open_db()?;
    validate_sync_identifier(&conn, local_table, None)?;
    for mapping in mappings {
        validate_sync_identifier(&conn, local_table, Some(&mapping.local_column))?;
    }
    let mut page_token: Option<String> = None;
    let mut used_tokens: Vec<String> = Vec::new();

    for page_index in 0..MAX_SYNC_PAGES {
        let token = auth.get_token().await?;

        let mut url = format!(
            "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables/{}/records?page_size=500",
            app_token, table_id
        );
        if let Some(ref pt) = page_token {
            url.push_str(&format!("&page_token={}", pt));
        }

        let body =
            call_feishu_api(&client, &mut limiter, HttpMethod::Get, &url, &token, None).await?;

        if body["code"].as_i64().unwrap_or(-1) != 0 {
            let msg = body["msg"].as_str().unwrap_or("未知错误");
            anyhow::bail!("获取记录失败: {}", msg);
        }

        let items = body["data"]["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        // 空页不再是"停止翻页"的理由，理由同 sync_feishu_pull_inner：
        // has_more=true 却给空页时下面跟着令牌继续走，只有 has_more=false
        // 才收工。items 为空时下面的 for 自然是空转，不需要额外的分支。
        for item in &items {
            let record_id = item["record_id"].as_str().unwrap_or("").to_string();
            if record_id.is_empty() {
                continue;
            }

            let fields = &item["fields"];
            let last_modified = item["last_modified_time"]
                .as_i64()
                .map(|t| t.to_string())
                .unwrap_or_default();

            // 提取字段值
            let mut col_values: Vec<(String, String)> = Vec::new();
            for mapping in mappings {
                if mapping.sync_direction == "push_only" || mapping.sync_direction == "none" {
                    continue;
                }
                if mapping.is_link {
                    continue;
                }

                if let Some(val) = fields.get(&mapping.feishu_field_name) {
                    if !val.is_null() {
                        if let Some(sv) =
                            extract_field_value_as_string(val, mapping.feishu_field_type)
                        {
                            col_values.push((mapping.local_column.clone(), sv));
                        }
                    }
                }
            }

            // 查找已有映射
            let existing: Option<String> = conn
                .query_row(
                    "SELECT local_id FROM sync_map WHERE remote_id = ?1 AND remote_source = 'feishu' AND local_table = ?2",
                    params![record_id, local_table],
                    |row| row.get(0),
                )
                .ok();

            if let Some(local_id) = existing {
                // 更新
                let old_remote: Option<String> = conn
                    .query_row(
                        "SELECT remote_updated FROM sync_map WHERE remote_id = ?1 AND remote_source = 'feishu' AND local_table = ?2",
                        params![record_id, local_table],
                        |row| row.get(0),
                    )
                    .ok()
                    .flatten();

                if old_remote.as_deref() == Some(last_modified.as_str()) && !last_modified.is_empty() {
                    report.skipped += 1;
                    continue;
                }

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
                    let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = col_values
                        .iter()
                        .map(|(_, v)| Box::new(v.clone()) as Box<dyn rusqlite::types::ToSql>)
                        .collect();
                    params_vec.push(Box::new(local_id.clone()));
                    let param_refs: Vec<&dyn rusqlite::types::ToSql> =
                        params_vec.iter().map(|p| p.as_ref()).collect();
                    if let Err(e) = conn.execute(&sql, param_refs.as_slice()) {
                        report
                            .errors
                            .push(format!("更新失败 ({}): {}", record_id, e));
                        continue;
                    }
                }

                conn.execute(
                    "UPDATE sync_map SET remote_updated = ?1, sync_status = 'synced',
                     last_synced_at = ?2 WHERE remote_id = ?3 AND remote_source = 'feishu' AND local_table = ?4",
                    params![last_modified, now_local(), record_id, local_table],
                )?;

                report.pulled += 1;
                report.updated += 1;
            } else {
                // 新建
                let local_id = new_id();

                // 检查 feishu_record_id 列是否存在
                let has_feishu_col = {
                    let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", local_table))?;
                    let col_names: Vec<String> = stmt
                        .query_map([], |row| row.get::<_, String>(1))?
                        .filter_map(|r| r.ok())
                        .collect();
                    col_names.iter().any(|name| name == "feishu_record_id")
                };

                if has_feishu_col {
                    let all_cols: Vec<String> = col_values.iter().map(|(c, _)| c.clone()).collect();
                    let col_str = format!(
                        "id, feishu_record_id, {}, created_at, updated_at",
                        all_cols.join(", ")
                    );
                    let placeholders: Vec<String> = (1..=all_cols.len() + 4)
                        .map(|i| format!("?{}", i))
                        .collect();
                    let sql = format!(
                        "INSERT INTO {} ({}) VALUES ({})",
                        local_table,
                        col_str,
                        placeholders.join(", ")
                    );
                    let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
                    params_vec.push(Box::new(local_id.clone()));
                    params_vec.push(Box::new(record_id.clone()));
                    for (_, v) in &col_values {
                        params_vec.push(Box::new(v.clone()));
                    }
                    params_vec.push(Box::new(now_local()));
                    params_vec.push(Box::new(now_local()));
                    let param_refs: Vec<&dyn rusqlite::types::ToSql> =
                        params_vec.iter().map(|p| p.as_ref()).collect();
                    if let Err(e) = conn.execute(&sql, param_refs.as_slice()) {
                        report
                            .errors
                            .push(format!("插入失败 ({}): {}", record_id, e));
                        continue;
                    }
                } else {
                    // 没有 feishu_record_id 列，只插入映射字段
                    if !col_values.is_empty() {
                        let all_cols: Vec<String> = ["id"]
                            .iter()
                            .map(|s| s.to_string())
                            .chain(col_values.iter().map(|(c, _)| c.clone()))
                            .chain(
                                ["created_at".to_string(), "updated_at".to_string()]
                                    .iter()
                                    .cloned(),
                            )
                            .collect();
                        let placeholders: Vec<String> =
                            (1..=all_cols.len()).map(|i| format!("?{}", i)).collect();
                        let sql = format!(
                            "INSERT INTO {} ({}) VALUES ({})",
                            local_table,
                            all_cols.join(", "),
                            placeholders.join(", ")
                        );
                        let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
                        params_vec.push(Box::new(local_id.clone()));
                        for (_, v) in &col_values {
                            params_vec.push(Box::new(v.clone()));
                        }
                        params_vec.push(Box::new(now_local()));
                        params_vec.push(Box::new(now_local()));
                        let param_refs: Vec<&dyn rusqlite::types::ToSql> =
                            params_vec.iter().map(|p| p.as_ref()).collect();
                        if let Err(e) = conn.execute(&sql, param_refs.as_slice()) {
                            report
                                .errors
                                .push(format!("插入失败 ({}): {}", record_id, e));
                            continue;
                        }
                    } else {
                        continue;
                    }
                }

                conn.execute(
                    "INSERT INTO sync_map (id, local_table, local_id, remote_id, remote_source,
                     remote_updated, sync_status, last_synced_at)
                     VALUES (?1, ?2, ?3, ?4, 'feishu', ?5, 'synced', ?6)",
                    params![
                        new_id(),
                        local_table,
                        local_id,
                        record_id,
                        last_modified,
                        now_local()
                    ],
                )?;

                report.pulled += 1;
                report.created += 1;
            }
        }

        // 翻页。与 sync_feishu_pull_inner 同一套判定：缺令牌/重复令牌都写进
        // report.errors，于是成功时间戳不会被刷新——静默 break 会把残缺的
        // 拉取显示成"上次拉取：刚刚"。
        if !advance_sync_page(&body, &mut page_token, &mut used_tokens, &mut report.errors) {
            break;
        }

        tokio::time::sleep(Duration::from_millis(200)).await;
        if page_index + 1 == MAX_SYNC_PAGES {
            log::warn!("飞书关联表拉取达到单次翻页上限 {MAX_SYNC_PAGES} 页，本次同步可能不完整");
        }
    }

    record_pull_outcome(&conn, &report)?;

    Ok(report)

    }).await
}

/// 通用 Push：将本地变更推送到飞书（基于映射配置）
pub async fn sync_table_push(
    app_token: &str,
    table_id: &str,
    local_table: &str,
    mappings: &[SyncMappingEntry],
) -> Result<FeishuSyncReport> {
    crate::processing::tracked("sync","飞书关联表推送",async {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0);
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()?;

    let mut report = FeishuSyncReport {
        pulled: 0,
        pushed: 0,
        created: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
        synced_at: now_local(),
    };

    let conn = crate::db::open_db()?;
    validate_sync_identifier(&conn, local_table, None)?;
    for mapping in mappings {
        validate_sync_identifier(&conn, local_table, Some(&mapping.local_column))?;
    }

    // 查询需要 push 的记录（与案件推送同一退避与 24 小时重试语义）
    let push_items = {
        let sql = format!(
            "SELECT sm.id, sm.local_id, sm.remote_id, sm.attempts, sm.last_attempt_at
             FROM sync_map sm
             JOIN {} c ON c.id = sm.local_id
             WHERE sm.remote_source = 'feishu' AND sm.local_table = ?1
               AND (sm.sync_status = 'local_newer'
                    OR (sm.sync_status = 'push_failed' AND COALESCE(sm.last_attempt_at, '1970-01-01 00:00:00') <= datetime('now','localtime','-24 hours'))
                    OR (sm.sync_status = 'synced'
                        AND c.updated_at > COALESCE(sm.last_synced_at, '1970-01-01')))",
            local_table
        );
        let mut stmt = conn.prepare(&sql)?;
        let items: Vec<PushItem> = stmt
            .query_map(params![local_table], |row| {
                Ok(PushItem {
                    map_id: row.get(0)?,
                    local_id: row.get(1)?,
                    remote_id: row.get(2)?,
                    attempts: row.get(3)?,
                    last_attempt_at: row.get(4)?,
                })
            })?
            .filter_map(|r| r.ok())
            .filter(|item| !in_push_backoff(item.attempts, item.last_attempt_at.as_deref()))
            .collect();
        items
    };

    for item in push_items {
        let token = auth.get_token().await?;

        // 构建飞书字段 JSON
        let mut fields = serde_json::Map::new();
        for mapping in mappings {
            if mapping.sync_direction == "pull_only" || mapping.sync_direction == "none" {
                continue;
            }
            if mapping.is_formula || mapping.is_link {
                continue;
            }

            // 读取本地值
            let sql = format!(
                "SELECT {} FROM {} WHERE id = ?1",
                mapping.local_column, local_table
            );
            let local_val: Option<String> = conn
                .query_row(&sql, params![item.local_id], |row| row.get(0))
                .ok();

            if let Some(v) = local_val {
                if !v.is_empty() {
                    let feishu_val = local_value_to_feishu(&v, mapping.feishu_field_type);
                    if !feishu_val.is_null() {
                        fields.insert(mapping.feishu_field_name.clone(), feishu_val);
                    }
                }
            }
        }

        if fields.is_empty() {
            report.skipped += 1;
            continue;
        }

        let fields_json = serde_json::Value::Object(fields);

        if let Some(ref remote_id) = item.remote_id {
            // 更新已有记录
            let url = format!(
                "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables/{}/records/{}",
                app_token, table_id, remote_id
            );
            let put_body = serde_json::json!({ "fields": fields_json });
            match call_feishu_api(
                &client,
                &mut limiter,
                HttpMethod::Put,
                &url,
                &token,
                Some(&put_body),
            )
            .await
            {
                Ok(_) => {
                    conn.execute(
                        "UPDATE sync_map SET sync_status = 'synced', last_synced_at = ?1,
                         local_updated = ?2, attempts = 0, last_attempt_at = NULL WHERE id = ?3",
                        params![now_local(), now_local(), item.map_id],
                    )?;
                    report.pushed += 1;
                    report.updated += 1;
                }
                Err(e) => {
                    let attempts = item.attempts + 1;
                    let status = if attempts >= FEISHU_PUSH_MAX_ATTEMPTS {
                        "push_failed"
                    } else {
                        "local_newer"
                    };
                    conn.execute(
                        "UPDATE sync_map SET sync_status = ?1, attempts = ?2, last_attempt_at = ?3,
                         last_synced_at = ?4 WHERE id = ?5",
                        params![status, attempts, now_local(), now_local(), item.map_id],
                    )?;
                    report
                        .errors
                        .push(format!("推送失败 ({}): {}", item.local_id, e));
                }
            }
        } else {
            // 创建新记录
            let url = format!(
                "https://open.feishu.cn/open-apis/bitable/v1/apps/{}/tables/{}/records",
                app_token, table_id
            );
            let post_body = serde_json::json!({ "fields": fields_json });
            match call_feishu_api(
                &client,
                &mut limiter,
                HttpMethod::Post,
                &url,
                &token,
                Some(&post_body),
            )
            .await
            {
                Ok(body) => {
                    // 创建成功但没有 record_id 时不能写空串：`remote_id = ''`
                    // 是 Some("") 而不是 None，下一次推送会走 PUT
                    // `.../records/` 这条路，永远失败；而 get_push_items 的
                    // `updated_at > last_synced_at` 也不会再选中这一行。
                    // 宁可报错走 attempts/backoff，让用户看到"创建失败"。
                    let new_remote_id = body["data"]["record"]["record_id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .ok_or_else(|| {
                            anyhow::anyhow!("飞书创建响应缺少 record_id：{}", body)
                        })?;
                    conn.execute(
                        "UPDATE sync_map SET remote_id = ?1, sync_status = 'synced',
                         last_synced_at = ?2, local_updated = ?3, attempts = 0,
                         last_attempt_at = NULL WHERE id = ?4",
                        params![new_remote_id, now_local(), now_local(), item.map_id],
                    )?;
                    report.pushed += 1;
                    report.created += 1;
                }
                Err(e) => {
                    let attempts = item.attempts + 1;
                    let status = if attempts >= FEISHU_PUSH_MAX_ATTEMPTS {
                        "push_failed"
                    } else {
                        "local_newer"
                    };
                    conn.execute(
                        "UPDATE sync_map SET sync_status = ?1, attempts = ?2, last_attempt_at = ?3,
                         last_synced_at = ?4 WHERE id = ?5",
                        params![status, attempts, now_local(), now_local(), item.map_id],
                    )?;
                    report
                        .errors
                        .push(format!("创建失败 ({}): {}", item.local_id, e));
                }
            }
        }

        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    if report.errors.is_empty() {
        update_sync_metadata(&conn, "feishu_last_push_at", &report.synced_at)?;
        update_sync_metadata(&conn, "feishu_last_push_count", &report.pushed.to_string())?;
    }

    Ok(report)

    }).await
}

// ============================================================
// 自动推送管理器（watch 通道 + 5 秒防抖）
// ============================================================

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::watch;

/// 自动推送管理器
///
/// 使用 `tokio::sync::watch` 通道通知数据变更，
/// 后台 task 接收信号后执行 5 秒防抖再推送。
pub struct AutoPushManager {
    /// 变更通知发送端（每次 notify_change 递增计数器）
    tx: watch::Sender<u64>,
    /// 是否启用自动推送
    enabled: Arc<AtomicBool>,
    /// 变更计数器（由 tx 驱动）
    change_counter: Arc<std::sync::atomic::AtomicU64>,
}

impl Default for AutoPushManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoPushManager {
    pub fn new() -> Self {
        let (tx, _rx) = watch::channel(0u64);
        Self {
            tx,
            enabled: Arc::new(AtomicBool::new(false)),
            change_counter: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    /// 启用/禁用自动推送
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
        crate::processing::service("feishu","飞书自动推送",if enabled{"waiting"}else{"disabled"},"启用后等待案件变更，防抖 5 秒再推送",None);
        log::info!(
            "飞书自动推送: {}",
            if enabled { "已启用" } else { "已禁用" }
        );
    }

    /// 通知有数据变更（通过 watch 通道触发 5 秒防抖推送）
    pub fn notify_change(&self) {
        if !self.enabled.load(Ordering::SeqCst) {
            return;
        }
        if !is_feishu_configured() {
            return;
        }

        let new_count = self.change_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(new_count);
        log::debug!("飞书自动推送: 检测到变更 #{}", new_count);
    }

    /// 获取当前状态
    pub fn get_status_sync(&self) -> serde_json::Value {
        let enabled = self.enabled.load(Ordering::SeqCst);
        serde_json::json!({
            "enabled": enabled,
            "configured": is_feishu_configured(),
        })
    }
}

/// 全局自动推送管理器
static AUTO_PUSH_MANAGER: std::sync::OnceLock<Arc<AutoPushManager>> = std::sync::OnceLock::new();

/// 获取全局自动推送管理器
pub fn get_auto_push_manager() -> &'static Arc<AutoPushManager> {
    AUTO_PUSH_MANAGER.get_or_init(|| Arc::new(AutoPushManager::new()))
}

/// 启动飞书自动推送后台监听 task
///
/// 在 `lib.rs` 的 `setup` 中调用，启动一个永久运行的后台 task：
/// 1. 通过 `watch::Receiver` 监听数据变更信号
/// 2. 收到信号后等待 5 秒（防抖）
/// 3. 5 秒内再次收到信号则重新计时
/// 4. 防抖结束后执行 push
pub fn start_auto_push_watcher() {
    let manager = get_auto_push_manager();
    let mut rx = manager.tx.subscribe();
    let enabled = manager.enabled.clone();

    tauri::async_runtime::spawn(async move {
        log::info!("飞书自动推送 watcher 已启动");
        crate::processing::service("feishu","飞书自动推送",if enabled.load(Ordering::SeqCst){"waiting"}else{"disabled"},"启用后等待案件变更，防抖 5 秒再推送",None);

        loop {
            // 等待变更信号
            if rx.changed().await.is_err() {
                log::warn!("飞书自动推送 watcher: 发送端已关闭，退出");
                break;
            }

            if !enabled.load(Ordering::SeqCst) {
                continue;
            }

            // 5 秒防抖：持续等待直到 5 秒内无新变更
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;

                // 检查防抖期间是否有新变更
                if rx.has_changed().unwrap_or(false) {
                    // 有新变更，重新计时
                    log::debug!("飞书自动推送: 防抖期间收到新变更，重新计时");
                    // 消费掉当前值，继续等待
                    let _ = *rx.borrow_and_update();
                    continue;
                }

                // 5 秒内无新变更，可以执行推送
                break;
            }

            // 再次检查启用状态
            if !enabled.load(Ordering::SeqCst) {
                continue;
            }

            if !is_feishu_configured() {
                log::debug!("飞书自动推送: 凭证未配置，跳过");
                continue;
            }

            // 执行推送
            log::info!("飞书自动推送: 防抖结束，开始执行推送");
            match execute_auto_push().await {
                Ok(report) => {
                    log::info!(
                        "飞书自动推送完成: 推送 {} 条, 新建 {} 条, 更新 {} 条",
                        report.pushed,
                        report.created,
                        report.updated
                    );
                }
                Err(e) => {
                    log::warn!("飞书自动推送失败: {}", e);
                }
            }
        }
    });
}

/// 执行自动推送
async fn execute_auto_push() -> Result<FeishuSyncReport> {
    // 从 settings 读取飞书表格配置
    let conn = crate::db::open_db()?;
    let app_token = get_sync_metadata(&conn, "feishu_app_token")?.unwrap_or_default();
    let table_id = get_sync_metadata(&conn, "feishu_table_id")?.unwrap_or_default();

    if app_token.is_empty() || table_id.is_empty() {
        anyhow::bail!("飞书表格未配置");
    }

    sync_feishu_push_inner(&app_token, &table_id).await
}

// ============================================================
// 飞书消息 & 任务 API（提醒通道）
// ============================================================

/// 发送飞书消息（Bot 消息卡片）
/// receive_id_type: "open_id" | "user_id" | "union_id" | "email" | "chat_id"
#[allow(dead_code)]
pub async fn send_feishu_message(
    receive_id: &str,
    receive_id_type: &str,
    content: &serde_json::Value,
) -> Result<()> {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0);
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()?;
    let token = auth.get_token().await?;

    let url = format!(
        "https://open.feishu.cn/open-apis/im/v1/messages?receive_id_type={}",
        receive_id_type
    );

    let body = serde_json::json!({
        "receive_id": receive_id,
        "msg_type": content["msg_type"].as_str().unwrap_or("interactive"),
        "content": content["card"].to_string(),
    });

    let resp = call_feishu_api(
        &client,
        &mut limiter,
        HttpMethod::Post,
        &url,
        &token,
        Some(&body),
    )
    .await?;

    if resp["code"].as_i64().unwrap_or(-1) != 0 {
        let msg = resp["msg"].as_str().unwrap_or("未知错误");
        anyhow::bail!("发送飞书消息失败: {}", msg);
    }

    log::info!("飞书消息发送成功: receive_id={}", receive_id);
    Ok(())
}

/// 创建飞书任务
/// members: 飞书用户 open_id 列表
#[allow(dead_code)]
pub async fn create_feishu_task(
    summary: &str,
    description: &str,
    due_date: &str,
    members: &[String],
) -> Result<String> {
    let mut auth = FeishuAuth::new();
    let mut limiter = RateLimiter::new(5.0);
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()?;
    let token = auth.get_token().await?;

    let url = "https://open.feishu.cn/open-apis/task/v2/tasks";

    // 解析截止日期为 Unix 时间戳（秒）
    let due_timestamp = if !due_date.is_empty() {
        chrono::NaiveDate::parse_from_str(due_date, "%Y-%m-%d")
            .ok()
            .map(|d| d.and_hms_opt(23, 59, 59).unwrap().and_utc().timestamp())
    } else {
        None
    };

    let mut task_body = serde_json::json!({
        "summary": summary,
        "description": description,
    });

    if let Some(ts) = due_timestamp {
        task_body["due"] = serde_json::json!({
            "timestamp": ts.to_string(),
            "is_all_day": true,
        });
    }

    if !members.is_empty() {
        let members_arr: Vec<serde_json::Value> = members
            .iter()
            .map(|m| serde_json::json!({"id": m, "type": "user"}))
            .collect();
        task_body["members"] = serde_json::json!(members_arr);
    }

    let resp = call_feishu_api(
        &client,
        &mut limiter,
        HttpMethod::Post,
        url,
        &token,
        Some(&task_body),
    )
    .await?;

    if resp["code"].as_i64().unwrap_or(-1) != 0 {
        let msg = resp["msg"].as_str().unwrap_or("未知错误");
        anyhow::bail!("创建飞书任务失败: {}", msg);
    }

    let task_id = resp["data"]["task"]["id"]
        .as_str()
        .unwrap_or("")
        .to_string();

    log::info!("飞书任务创建成功: id={}", task_id);
    Ok(task_id)
}

#[cfg(test)]
mod pull_integrity_tests {
    use super::*;
    #[test]
    fn numeric_remote_version_preserves_local_changes_and_rejects_conflicts() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        let item = serde_json::json!({"record_id":"r", "last_modified_time":1720000000000_i64, "fields":{"案件信息":"Remote", "客户名称":"Client"}});
        assert_eq!(pull_one_record(&conn, &item).unwrap(), "created");
        conn.execute("UPDATE cases SET case_name='Local edit',updated_at='2099-01-01 00:00:00'", []).unwrap();
        assert_eq!(pull_one_record(&conn, &item).unwrap(), "skipped");
        conn.execute("UPDATE sync_map SET sync_status='local_newer' WHERE remote_id='r'", []).unwrap();
        let mut changed = item.clone(); changed["last_modified_time"] = serde_json::json!(1720000000001_i64);
        assert!(pull_one_record(&conn, &changed).unwrap_err().to_string().contains("冲突"));
        assert_eq!(conn.query_row("SELECT case_name FROM cases", [], |row| row.get::<_,String>(0)).unwrap(), "Local edit");
        assert!(remote_record_version(&serde_json::json!({})).is_err());
        assert_eq!(remote_record_version(&serde_json::json!({"last_modified_time":"123"})).unwrap(), "123");
    }
}

#[cfg(test)]
mod push_backoff_tests {
    use super::*;

    #[test]
    fn backoff_window_grows_and_caps() {
        assert_eq!(push_backoff_minutes(0), 1);
        assert_eq!(push_backoff_minutes(1), 2);
        assert_eq!(push_backoff_minutes(3), 8);
        assert_eq!(push_backoff_minutes(9), 60);
        // attempts<=0 或时间不可解析时不在退避窗口内
        assert!(!in_push_backoff(0, Some("2099-01-01 00:00:00")));
        assert!(!in_push_backoff(3, Some("not-a-time")));
        assert!(in_push_backoff(1, Some("2099-01-01 00:00:00")));
        assert!(!in_push_backoff(1, Some("2000-01-01 00:00:00")));
    }

    #[test]
    fn push_items_skip_backoff_and_retry_failed_after_a_day() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn.execute(
            "INSERT INTO cases (id, case_name, client_name, updated_at) VALUES ('c1','案件一','客户一','2099-01-01 00:00:00')",
            [],
        )
        .unwrap();
        let insert = |id: &str, status: &str, attempts: i64, last: Option<&str>| {
            conn.execute(
                "INSERT INTO sync_map (id, local_table, local_id, remote_source, sync_status, attempts, last_attempt_at)
                 VALUES (?1,'cases',?2,'feishu',?3,?4,?5)",
                params![id, format!("case-{id}"), status, attempts, last],
            )
            .unwrap();
        };
        // 待推送（无失败记录）
        insert("m1", "local_newer", 0, None);
        // 退避窗口内：1 次失败、1 分钟前 → 跳过
        insert("m2", "local_newer", 1, Some(&now_local()));
        // 退避已过：2 次失败、1 小时前 → 入选
        insert("m3", "local_newer", 2, Some("2000-01-01 00:00:00"));
        // push_failed 且超过 24 小时 → 入选（每日重试）
        insert("m4", "push_failed", 5, Some("2000-01-01 00:00:00"));
        // push_failed 且刚失败 → 跳过
        insert("m5", "push_failed", 5, Some(&now_local()));

        let items = get_push_items(&conn).unwrap();
        let ids: Vec<&str> = items.iter().map(|i| i.map_id.as_str()).collect();
        assert_eq!(ids, vec!["m1", "m3", "m4"]);
        assert_eq!(items.iter().find(|i| i.map_id == "m4").unwrap().attempts, 5);
    }
}

#[cfg(test)]
mod credential_storage_tests {
    use super::*;

    fn isolated_profile() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        // 隔离资料库会让 secure_settings_secret 主动拒绝写系统凭据，
        // 于是"保存失败"这条路是可复现的——正好用来钉住错误传播。
        std::env::set_var("CASY_TEST_DATA_DIR", dir.path());
        crate::db::enable_test_mode();
        dir
    }

    fn settings_table(conn: &Connection) {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)",
        )
        .unwrap();
    }

    /// 凭据写不进去时必须报错。
    /// 旧实现两条写入都是 `let _ =`，DB 不可用也返回 Ok，
    /// 前端据此弹「飞书凭证已保存」——一个撒谎的成功提示。
    #[test]
    fn saving_credentials_reports_failure_instead_of_claiming_success() {
        let _profile = isolated_profile();
        assert!(
            save_feishu_credentials("cli-app", "super-secret").is_err(),
            "隔离资料库下写不了系统凭据，必须向上传播而不是假装成功"
        );
    }

    /// 升级兼容：老版本在 settings 表里留的是明文 secret。改动之后
    /// `load_feishu_credentials` 的降级分支改走 `resolve_settings_secret`，
    /// 它的 legacy 分支必须原样返回明文，否则老用户保存一次配置后同步直接断。
    #[test]
    fn legacy_plaintext_rows_still_resolve_after_the_change() {
        let _profile = isolated_profile();
        // 用内存库，别走 db::open_db() 的连接池：ManagedConnection 还持着句柄时
        // 再开一条连接就是 "database is locked"。
        let conn = Connection::open_in_memory().unwrap();
        settings_table(&conn);
        conn.execute("INSERT INTO settings VALUES('feishu_app_secret','legacy-plaintext')", [])
            .unwrap();
        let resolved =
            crate::credentials::resolve_settings_secret(&conn, "feishu_app_secret").unwrap();
        assert_eq!(resolved.as_deref(), Some("legacy-plaintext"));
    }

    /// `keychain:v1:` 引用在隔离资料库下必须报错，而不能把引用串本身当成密码用——
    /// 否则同步会拿着 "keychain:v1:settings-xxxx" 去请求 tenant_access_token。
    #[test]
    fn keychain_reference_in_an_isolated_profile_is_an_error_not_a_password() {
        let _profile = isolated_profile();
        let conn = Connection::open_in_memory().unwrap();
        settings_table(&conn);
        conn.execute(
            "INSERT INTO settings VALUES('feishu_app_secret','keychain:v1:settings-abc')",
            [],
        )
        .unwrap();
        assert!(
            crate::credentials::resolve_settings_secret(&conn, "feishu_app_secret").is_err(),
            "隔离资料库不能读系统凭据，必须显式失败"
        );
    }
}

#[cfg(test)]
mod api_error_code_tests {
    use super::*;

    /// 只回一次响应的 fixture：状态码 + body 都可配。
    async fn one_shot(status: u16, body: &'static str) -> (String, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\r\n\r\n") {
                header.push(socket.read_u8().await.unwrap());
            }
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        (url, handle)
    }

    async fn call(url: &str) -> Result<serde_json::Value> {
        let client = Client::builder().build().unwrap();
        let mut limiter = RateLimiter::new(100.0);
        call_feishu_api(&client, &mut limiter, HttpMethod::Put, url, "token", None).await
    }

    /// 核心回归：飞书的业务错误是 **HTTP 200 + body.code != 0**（字段被改名/删除、
    /// 权限不足、单元格取值校验失败）。原来 `call_feishu_api` 只看 HTTP 状态就
    /// `return Ok(resp_body)`，于是两条写入路径（更新记录、创建记录）的
    /// `Ok(_) =>` 分支把它当成成功：sync_map 被标成 'synced'、attempts 归零、
    /// 界面弹"推送完成"，而数据一个字节都没进多维表格，再也不会被重试。
    #[tokio::test]
    async fn a_business_error_under_http_200_is_an_error_not_a_success() {
        let (url, server) = one_shot(
            200,
            r#"{"code":1254045,"msg":"FieldNotFoundError","data":{}}"#,
        )
        .await;
        let error = call(&url).await.unwrap_err().to_string();
        assert!(error.contains("1254045"), "错误里要带飞书的业务码：{error}");
        assert!(error.contains("FieldNotFoundError"), "错误里要带飞书的说明：{error}");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_clean_response_still_succeeds() {
        let (url, server) = one_shot(200, r#"{"code":0,"msg":"success","data":{"ok":true}}"#).await;
        let body = call(&url).await.unwrap();
        assert_eq!(body["data"]["ok"], serde_json::json!(true));
        server.await.unwrap();
    }

    /// 没有 code 字段的老样式响应不能被打成错误（向后兼容）。
    #[tokio::test]
    async fn a_response_without_a_code_field_is_not_an_error() {
        let (url, server) = one_shot(200, r#"{"data":{"record":{"record_id":"rec1"}}}"#).await;
        assert!(call(&url).await.is_ok());
        server.await.unwrap();
    }

    /// HTTP 层错误仍然优先：不能因为 body 里没 code 就把 500 当成功。
    #[tokio::test]
    async fn an_http_error_is_still_an_error() {
        let (url, server) = one_shot(500, r#"{"msg":"boom"}"#).await;
        assert!(call(&url).await.is_err());
        server.await.unwrap();
    }
}

/// 翻页完整性（P1：残缺拉取被当成成功）
///
/// 这一族测试钉住的是同一件事：**分页没走完就不许收工**。修前的三个翻页点
/// 都是"有 has_more 却没有 page_token 就静默 break"，于是残缺的拉取算成成功
/// ——界面显示"上次拉取：刚刚"，而数据只搬过来了前几页。
#[cfg(test)]
mod pagination_integrity_tests {
    use super::*;

    fn cursor(has_more: bool, token: Option<&str>) -> PageCursor {
        PageCursor {
            has_more,
            page_token: token.map(|t| t.to_owned()),
        }
    }

    /// 一页响应体。`page_token` 传 None 表示这个键**不存在**，传 Some("")
    /// 表示存在但为空串——两者都必须算"没有令牌"。
    fn body(has_more: bool, token: Option<&str>, items: usize) -> serde_json::Value {
        let mut data = serde_json::json!({ "has_more": has_more, "items": vec![serde_json::json!({}); items] });
        if let Some(token) = token {
            data["page_token"] = serde_json::json!(token);
        }
        serde_json::json!({ "code": 0, "data": data })
    }

    fn report_with(errors: Vec<String>) -> FeishuSyncReport {
        FeishuSyncReport {
            pulled: 7,
            pushed: 0,
            created: 0,
            updated: 0,
            skipped: 0,
            errors,
            synced_at: "2026-11-15 10:00:00".to_owned(),
        }
    }

    fn settings_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)",
        )
        .unwrap();
        conn
    }

    fn setting(conn: &Connection, key: &str) -> Option<String> {
        conn.query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
        .flatten()
    }

    // ── next_page_token：翻页决策本身 ─────────────────────────────────

    #[test]
    fn no_more_pages_is_a_clean_finish_not_an_error() {
        // 有令牌也给 false 时也要收工，不能反过来被令牌牵着走
        assert_eq!(next_page_token(&cursor(false, Some("t1")), &[]).unwrap(), None);
        assert_eq!(next_page_token(&cursor(false, None), &[]).unwrap(), None);
    }

    #[test]
    fn a_valid_token_advances_to_the_next_page() {
        assert_eq!(
            next_page_token(&cursor(true, Some("t1")), &[]).unwrap(),
            Some("t1".to_owned())
        );
    }

    /// 核心回归：has_more=true 却没有 page_token 时必须是错误。
    /// 修前是静默 break——下一轮 URL 不带 page_token，等于把第 1 页重新拉一遍，
    /// 同一批记录被重复计入（sync_feishu_pull_inner 里还会全部 "skipped"）。
    #[test]
    fn a_missing_page_token_is_a_pagination_error_not_a_silent_stop() {
        for token in [None, Some("")] {
            let error = next_page_token(&cursor(true, token), &[]).unwrap_err();
            assert!(
                error.to_string().contains("分页不完整"),
                "错误必须说清分页没走完：{error}"
            );
        }
    }

    /// 重复令牌：拿到刚刚用过的那一个，翻页原地打转，永远到不了最后一页。
    #[test]
    fn a_repeated_page_token_is_a_pagination_error() {
        let used = vec!["t1".to_owned(), "t2".to_owned()];
        let error = next_page_token(&cursor(true, Some("t2")), &used).unwrap_err();
        assert!(error.to_string().contains("重复"), "{error}");
        // 没用过的令牌照常放行
        assert_eq!(
            next_page_token(&cursor(true, Some("t3")), &used).unwrap(),
            Some("t3".to_owned())
        );
    }

    // ── advance_sync_page：同步路径上的落地 ───────────────────────────

    #[test]
    fn a_clean_page_advances_the_token_without_touching_errors() {
        let mut page_token = None;
        let mut used = Vec::new();
        let mut errors = Vec::new();
        assert!(advance_sync_page(
            &body(true, Some("t1"), 3),
            &mut page_token,
            &mut used,
            &mut errors
        ));
        assert_eq!(page_token.as_deref(), Some("t1"));
        assert_eq!(used, vec!["t1".to_owned()]);
        assert!(errors.is_empty(), "正常翻页不能凭空造一条失败");
    }

    #[test]
    fn the_last_page_stops_without_reporting_an_error() {
        let mut page_token = Some("t1".to_owned());
        let mut errors = Vec::new();
        assert!(!advance_sync_page(
            &body(false, None, 0),
            &mut page_token,
            &mut Vec::new(),
            &mut errors
        ));
        assert!(errors.is_empty(), "拉完了不是失败：{errors:?}");
    }

    /// 核心回归：分页不完整时，同步路径必须把它写进 report.errors。
    /// 写进去的同时成功时间戳就不会被刷新（见 record_pull_outcome 的测试）。
    #[test]
    fn an_incomplete_pagination_lands_in_report_errors() {
        for token in [None, Some("")] {
            let mut page_token = None;
            let mut errors = Vec::new();
            assert!(
                !advance_sync_page(
                    &body(true, token, 3),
                    &mut page_token,
                    &mut Vec::new(),
                    &mut errors
                ),
                "分页不完整必须停止翻页"
            );
            assert_eq!(errors.len(), 1, "必须记下这一条失败：{errors:?}");
            assert!(errors[0].contains("分页不完整"), "{:?}", errors);
            assert!(page_token.is_none(), "没有令牌就不该往前挪");
        }
    }

    #[test]
    fn a_repeated_token_lands_in_report_errors() {
        let mut page_token = Some("t1".to_owned());
        let mut used = vec!["t1".to_owned()];
        let mut errors = Vec::new();
        assert!(!advance_sync_page(
            &body(true, Some("t1"), 3),
            &mut page_token,
            &mut used,
            &mut errors
        ));
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("重复"), "{:?}", errors);
    }

    /// 空页 + has_more=true + 有效令牌：**继续翻页**，不当成拉完了。
    /// 修前同步路径是 `if items.is_empty() { break }`，一次空页就静默收尾。
    #[test]
    fn an_empty_page_with_a_valid_token_keeps_paging() {
        let mut page_token = None;
        let mut errors = Vec::new();
        assert!(advance_sync_page(
            &body(true, Some("t1"), 0),
            &mut page_token,
            &mut Vec::new(),
            &mut errors
        ));
        assert_eq!(page_token.as_deref(), Some("t1"));
        assert!(errors.is_empty(), "{errors:?}");
    }

    // ── paginate：列表路径（必须 Err，不能返回残缺列表）───────────────

    type ScriptedFut = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(Vec<String>, PageCursor)>> + Send>,
    >;

    /// 脚本化的取页器：按给定的游标序列依次返回。
    ///
    /// 交出装箱的 future 是为了与 `paginate` 的 `Fut` 泛型对齐——直接用
    /// `async move` 块会让闭包的返回类型带上借用的生命周期。
    fn scripted(pages: Vec<PageCursor>) -> impl FnMut(&str) -> ScriptedFut {
        let mut index = 0usize;
        move |_page_token: &str| {
            let cursor = pages[index.min(pages.len() - 1)].clone();
            index += 1;
            Box::pin(async move { Ok((vec![format!("item-{index}")], cursor)) }) as ScriptedFut
        }
    }

    #[tokio::test]
    async fn paging_walks_every_page_and_passes_the_token_forward() {
        let fetch = scripted(vec![
            cursor(true, Some("t1")),
            cursor(true, Some("t2")),
            cursor(false, None),
        ]);
        let items = paginate(20, fetch).await.unwrap();
        assert_eq!(items.len(), 3, "三页都要拿到");
    }

    /// 空页不是终止条件：has_more=true 且带着有效令牌时继续翻页成功。
    #[tokio::test]
    async fn an_empty_page_in_the_middle_still_finishes_the_walk() {
        let fetch = scripted(vec![
            cursor(true, Some("t1")),  // 空页
            cursor(true, Some("t2")),  // 空页
            cursor(false, None),       // 收尾
        ]);
        let items = paginate(20, fetch).await.unwrap();
        assert_eq!(items.len(), 3, "空页也要翻过去，不能提前收工");
    }

    /// 核心回归：列表路径缺令牌时必须返回 Err，不能把残缺列表当成功交出去。
    #[tokio::test]
    async fn the_list_path_errors_instead_of_returning_a_truncated_list() {
        for token in [None, Some("")] {
            let fetch = scripted(vec![cursor(true, token), cursor(false, None)]);
            let error = paginate(20, fetch).await.unwrap_err();
            assert!(error.to_string().contains("分页不完整"), "{error}");
        }
    }

    #[tokio::test]
    async fn the_list_path_errors_on_a_repeated_token() {
        let fetch = scripted(vec![
            cursor(true, Some("t1")),
            cursor(true, Some("t1")), // 上游把同一个令牌又给了一遍
            cursor(false, None),
        ]);
        let error = paginate(20, fetch).await.unwrap_err();
        assert!(error.to_string().contains("重复"), "{error}");
    }

    /// max_pages 用尽时如实返回已经拿到的部分（调用方自己给了上限，
    /// 这不是上游的分页不完整）。
    #[tokio::test]
    async fn exhausting_the_page_cap_returns_what_was_fetched() {
        let fetch = scripted(vec![cursor(true, Some("t1")), cursor(true, Some("t2"))]);
        let items = paginate(2, fetch).await.unwrap();
        assert_eq!(items.len(), 2);
    }

    // ── record_pull_outcome：有失败就不刷新成功时间戳 ─────────────────

    #[test]
    fn a_clean_sync_stamps_the_success_time() {
        let conn = settings_conn();
        record_pull_outcome(&conn, &report_with(Vec::new())).unwrap();
        assert_eq!(setting(&conn, "feishu_last_pull_at").as_deref(), Some("2026-11-15 10:00:00"));
        assert_eq!(setting(&conn, "feishu_last_pull_count").as_deref(), Some("7"));
    }

    /// 核心回归：分页不完整（或任何失败）时时间戳必须是空的。
    /// 否则界面显示"上次拉取：刚刚 / 拉取记录数 7"，用户据此认为两边已经一致。
    #[test]
    fn a_failed_sync_never_stamps_the_success_time() {
        let conn = settings_conn();
        record_pull_outcome(&conn, &report_with(vec!["飞书响应标记 has_more=true 却没有 page_token，分页不完整".to_owned()]))
            .unwrap();
        assert_eq!(
            setting(&conn, "feishu_last_pull_at"),
            None,
            "有失败就不能刷新成功时间戳"
        );
        assert_eq!(
            setting(&conn, "feishu_last_pull_count").as_deref(),
            Some("7"),
            "拉取条数仍然如实记下"
        );
    }
}
