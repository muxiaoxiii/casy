use crate::config::AppConfig;
use crate::db;
use anyhow::{anyhow, Result};
use chrono::{DateTime, FixedOffset, NaiveDate};
use reqwest::Client;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const DEFAULT_FEISHU_OPEN_API: &str = "https://open.feishu.cn";
// SHA-256 of the read-only legacy base token so source code never embeds the literal token.
const LEGACY_READONLY_TOKEN_SHA256: &str =
    "7e4a345782117a740b925bba5086f7acce65f46ce214f554225919a2d8f7e5a1";

const DEFAULT_CASES_TABLE_NAME: &str = "项目与案件";
const DEFAULT_NODES_TABLE_NAME: &str = "全量节点与WBS";
const DEFAULT_CONTACTS_TABLE_NAME: &str = "官方与外部联系人";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredFeishuConfig {
    #[serde(default)]
    app_id: String,
    #[serde(default)]
    app_secret: String,
    #[serde(default)]
    app_token: String,
    #[serde(default)]
    app_url: String,
}

#[derive(Debug, Clone)]
struct ResolvedFeishuCreds {
    app_id: String,
    app_secret: String,
    app_token: String,
    app_url: String,
    source: String,
    last_pull_at: String,
    last_push_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeishuConfigStatus {
    pub configured: bool,
    pub can_pull: bool,
    pub source: String,
    pub app_id: String,
    pub has_app_secret: bool,
    pub masked_secret: String,
    pub app_token: String,
    pub app_url: String,
    pub last_pull_at: String,
    pub last_push_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveFeishuConfigInput {
    pub app_id: String,
    #[serde(default)]
    pub app_secret: Option<String>,
    #[serde(default)]
    pub app_token_or_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeishuSyncResult {
    pub ok: bool,
    pub direction: String,
    pub app_token: String,
    pub app_url: String,
    pub matters_count: usize,
    pub nodes_count: usize,
    pub contacts_count: usize,
    pub created_matters: usize,
    pub updated_matters: usize,
    pub created_nodes: usize,
    pub updated_nodes: usize,
    pub backfilled_nodes: usize,
    pub synced_at: String,
}

fn casy_data_dir(config: &AppConfig) -> PathBuf {
    config.casy_data_dir.clone()
}

fn feishu_remote_disabled(config: &AppConfig) -> bool {
    config.sandbox_mode
        || matches!(
            std::env::var("CASY_DISABLE_FEISHU_REMOTE")
                .ok()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref(),
            Some("1" | "true" | "yes" | "on")
        )
}

fn ensure_feishu_remote_allowed(config: &AppConfig) -> Result<()> {
    if feishu_remote_disabled(config) {
        anyhow::bail!("沙盒演练模式下已物理隔离远程飞书多维表，禁止拉取、推送或配置变更");
    }
    Ok(())
}

fn feishu_config_path(config: &AppConfig) -> PathBuf {
    casy_data_dir(config).join("feishu_config.json")
}

/// Parse either a full Feishu/Lark Bitable URL (`https://.../base/<token>?...`) or a bare `app_token`.
pub fn parse_app_token_and_url(raw: &str) -> (String, String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }
    if let Some(pos) = trimmed.find("/base/") {
        let origin = trimmed[..pos].trim_end_matches('/');
        let base_origin = if origin.starts_with("http://") || origin.starts_with("https://") {
            origin
        } else {
            "https://my.feishu.cn"
        };
        let rest = &trimmed[pos + "/base/".len()..];
        let token = rest
            .split(|c| matches!(c, '?' | '#' | '/'))
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if token.is_empty() {
            return (String::new(), String::new());
        }
        return (token.clone(), format!("{base_origin}/base/{token}"));
    }
    let token = trimmed
        .split(|c| matches!(c, '?' | '#' | '/'))
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if token.is_empty() {
        (String::new(), String::new())
    } else {
        (token.clone(), format!("https://my.feishu.cn/base/{token}"))
    }
}

pub fn is_legacy_readonly_token(app_token: &str) -> bool {
    let trimmed = app_token.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut hasher = Sha256::new();
    hasher.update(trimmed.as_bytes());
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    hex == LEGACY_READONLY_TOKEN_SHA256
}

fn mask_secret(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return "••••".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("••••••••{tail}")
}

fn parse_dotenv_map(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(content) = fs::read_to_string(path) else {
        return map;
    };
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            map.insert(k.trim().to_string(), val);
        }
    }
    map
}

fn read_stored_config(path: &Path) -> StoredFeishuConfig {
    fs::read_to_string(path)
        .ok()
        .and_then(|txt| serde_json::from_str::<StoredFeishuConfig>(&txt).ok())
        .unwrap_or_default()
}

fn write_stored_config(path: &Path, cfg: &StoredFeishuConfig) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(cfg)?;
    fs::write(&tmp, format!("{body}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn read_sync_state(conn: &Connection, key: &str) -> String {
    conn.query_row(
        "SELECT value FROM sync_state WHERE key = ?1",
        params![key],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or_default()
}

fn write_sync_state(conn: &Connection, key: &str, value: &str, ts: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_state (key, value, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, ts],
    )?;
    Ok(())
}

fn resolve_credentials(config: &AppConfig) -> ResolvedFeishuCreds {
    if feishu_remote_disabled(config) {
        return ResolvedFeishuCreds {
            app_id: String::new(),
            app_secret: String::new(),
            app_token: String::new(),
            app_url: String::new(),
            source: "sandbox_isolated".to_string(),
            last_pull_at: String::new(),
            last_push_at: String::new(),
        };
    }
    let cfg_path = feishu_config_path(config);
    let stored = read_stored_config(&cfg_path);

    let env_app_id = std::env::var("FEISHU_APP_ID").unwrap_or_default();
    let env_app_secret = std::env::var("FEISHU_APP_SECRET").unwrap_or_default();
    let env_app_token = std::env::var("FEISHU_PEPIN_APP_TOKEN").unwrap_or_default();

    let pepin_env = parse_dotenv_map(&config.pepin_root.join(".env"));
    let pepin_json: Value = fs::read_to_string(config.pepin_root.join("pepin.config.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);

    let (db_app_token, db_app_url, last_pull_at, last_push_at) = if config.db_path.exists() {
        db::open_conn(&config.db_path)
            .map(|c| {
                (
                    read_sync_state(&c, "feishu_app_token"),
                    read_sync_state(&c, "feishu_app_url"),
                    read_sync_state(&c, "feishu_last_pull_at"),
                    read_sync_state(&c, "feishu_last_push_at"),
                )
            })
            .unwrap_or_default()
    } else {
        Default::default()
    };

    let has_casy_local = !stored.app_id.trim().is_empty()
        || !stored.app_secret.trim().is_empty()
        || !stored.app_token.trim().is_empty();

    let app_id = first_non_empty(&[
        stored.app_id.as_str(),
        env_app_id.as_str(),
        pepin_env.get("FEISHU_APP_ID").map(String::as_str).unwrap_or(""),
    ]);
    let app_secret = first_non_empty(&[
        stored.app_secret.as_str(),
        env_app_secret.as_str(),
        pepin_env
            .get("FEISHU_APP_SECRET")
            .map(String::as_str)
            .unwrap_or(""),
    ]);

    let pepin_json_token = pepin_json
        .get("app_token")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let pepin_json_url = pepin_json
        .get("app_url")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let raw_token = first_non_empty(&[
        stored.app_token.as_str(),
        env_app_token.as_str(),
        pepin_env
            .get("FEISHU_PEPIN_APP_TOKEN")
            .map(String::as_str)
            .unwrap_or(""),
        pepin_json_token,
        db_app_token.as_str(),
    ]);

    let (parsed_token, default_url) = parse_app_token_and_url(&raw_token);
    let app_url = first_non_empty(&[
        stored.app_url.as_str(),
        pepin_json_url,
        db_app_url.as_str(),
        default_url.as_str(),
    ]);

    let source = if has_casy_local {
        "casy_local"
    } else if !app_id.is_empty() || !app_secret.is_empty() || !parsed_token.is_empty() {
        "pepin_env"
    } else {
        "unconfigured"
    }
    .to_string();

    ResolvedFeishuCreds {
        app_id,
        app_secret,
        app_token: parsed_token,
        app_url,
        source,
        last_pull_at,
        last_push_at,
    }
}

fn first_non_empty(vals: &[&str]) -> String {
    for v in vals {
        let t = v.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    String::new()
}

impl From<ResolvedFeishuCreds> for FeishuConfigStatus {
    fn from(c: ResolvedFeishuCreds) -> Self {
        let configured = !c.app_id.is_empty() && !c.app_secret.is_empty();
        let can_pull = configured && !c.app_token.is_empty();
        let has_app_secret = !c.app_secret.is_empty();
        let masked_secret = mask_secret(&c.app_secret);
        Self {
            configured,
            can_pull,
            source: c.source,
            app_id: c.app_id,
            has_app_secret,
            masked_secret,
            app_token: c.app_token,
            app_url: c.app_url,
            last_pull_at: c.last_pull_at,
            last_push_at: c.last_push_at,
        }
    }
}

pub fn get_feishu_status(config: &AppConfig) -> FeishuConfigStatus {
    if feishu_remote_disabled(config) {
        return FeishuConfigStatus {
            configured: false,
            can_pull: false,
            source: "sandbox_isolated".to_string(),
            app_id: String::new(),
            has_app_secret: false,
            masked_secret: String::new(),
            app_token: String::new(),
            app_url: String::new(),
            last_pull_at: String::new(),
            last_push_at: String::new(),
        };
    }
    resolve_credentials(config).into()
}

pub fn save_feishu_config(
    config: &AppConfig,
    input: SaveFeishuConfigInput,
) -> Result<FeishuConfigStatus> {
    ensure_feishu_remote_allowed(config)?;
    let existing = resolve_credentials(config);
    let app_id = input.app_id.trim().to_string();
    let incoming_secret = input.app_secret.unwrap_or_default().trim().to_string();
    let app_secret = if incoming_secret.is_empty() || incoming_secret == "__KEEP__" {
        existing.app_secret
    } else {
        incoming_secret
    };
    let (app_token, app_url) = parse_app_token_and_url(&input.app_token_or_url);
    if is_legacy_readonly_token(&app_token) {
        anyhow::bail!("出于安全限制，不允许配置只读历史旧表作为同步目标。");
    }

    let stored = StoredFeishuConfig {
        app_id,
        app_secret,
        app_token,
        app_url,
    };
    write_stored_config(&feishu_config_path(config), &stored)?;
    Ok(resolve_credentials(config).into())
}

fn feishu_http_client() -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(35))
        .build()?)
}

async fn feishu_api(
    client: &Client,
    url: &str,
    method: reqwest::Method,
    token: Option<&str>,
    body: Option<&Value>,
) -> Result<Value> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        let mut req = client
            .request(method.clone(), url)
            .header("Content-Type", "application/json; charset=utf-8");
        if let Some(tok) = token {
            req = req.bearer_auth(tok);
        }
        if let Some(payload) = body {
            req = req.json(payload);
        }
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                if let Ok(parsed) = serde_json::from_str::<Value>(&txt) {
                    let code = parsed.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
                    if (status.as_u16() >= 500 || code == 1255002) && attempt < 2 {
                        tokio::time::sleep(Duration::from_secs((attempt + 1) as u64)).await;
                        continue;
                    }
                    if !status.is_success() {
                        let msg = parsed
                            .get("msg")
                            .and_then(|m| m.as_str())
                            .unwrap_or(&txt);
                        return Ok(json!({
                            "code": code,
                            "http_error": status.as_u16(),
                            "msg": msg,
                            "raw": parsed
                        }));
                    }
                    return Ok(parsed);
                }
                if status.as_u16() >= 500 && attempt < 2 {
                    tokio::time::sleep(Duration::from_secs((attempt + 1) as u64)).await;
                    continue;
                }
                anyhow::bail!("飞书接口返回异常 HTTP {}: {}", status.as_u16(), txt);
            }
            Err(err) => {
                last_err = err.to_string();
                if attempt < 2 {
                    tokio::time::sleep(Duration::from_secs((attempt + 1) as u64)).await;
                    continue;
                }
            }
        }
    }
    Err(anyhow!("飞书网络请求失败（已重试 3 次）: {last_err}"))
}

fn check_feishu_ok(resp: &Value, context_label: &str) -> Result<()> {
    let code = resp.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
    if code == 0 {
        return Ok(());
    }
    let http_err = resp.get("http_error").and_then(|v| v.as_u64());
    let msg = resp
        .get("msg")
        .and_then(|v| v.as_str())
        .unwrap_or("未知错误");
    let perm_hint = if matches!(http_err, Some(403)) || code == 1254302 || code == 91403 {
        "（请检查自建应用是否已开通 bitable:app 权限，并在飞书多维表右上角「... -> 添加文档应用」中授权该应用可编辑/可阅读权限）"
    } else {
        ""
    };
    anyhow::bail!("{context_label}失败 (code={code}): {msg}{perm_hint}");
}

async fn get_tenant_access_token(
    client: &Client,
    base_url: &str,
    creds: &ResolvedFeishuCreds,
) -> Result<String> {
    if creds.app_id.trim().is_empty() || creds.app_secret.trim().is_empty() {
        anyhow::bail!("尚未配置飞书 App ID / App Secret。请在「偏好设置 -> 飞书多维表同步」填写本地连接信息。");
    }
    let url = format!("{base_url}/open-apis/auth/v3/tenant_access_token/internal");
    let payload = json!({
        "app_id": creds.app_id,
        "app_secret": creds.app_secret,
    });
    let resp = feishu_api(client, &url, reqwest::Method::POST, None, Some(&payload)).await?;
    check_feishu_ok(&resp, "飞书身份认证")?;
    let tok = resp
        .get("tenant_access_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if tok.is_empty() {
        anyhow::bail!("飞书身份认证未返回 tenant_access_token");
    }
    Ok(tok)
}

pub fn date_to_ms(ymd: &str) -> Option<i64> {
    let trimmed = ymd.trim();
    if trimmed.len() < 10 {
        return None;
    }
    let norm = trimmed[..10].replace('/', "-");
    let d = NaiveDate::parse_from_str(&norm, "%Y-%m-%d").ok()?;
    Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis())
}

pub fn ms_to_date(val: &Value) -> String {
    let shanghai = FixedOffset::east_opt(8 * 3600).unwrap();
    if let Some(ms) = val.as_i64() {
        if let Some(dt) = DateTime::from_timestamp_millis(ms) {
            return dt.with_timezone(&shanghai).format("%Y-%m-%d").to_string();
        }
    } else if let Some(ms_f) = val.as_f64() {
        if ms_f.is_finite() {
            if let Some(dt) = DateTime::from_timestamp_millis(ms_f.round() as i64) {
                return dt.with_timezone(&shanghai).format("%Y-%m-%d").to_string();
            }
        }
    } else if let Some(s) = val.as_str() {
        let t = s.trim();
        if t.is_empty() {
            return String::new();
        }
        if t.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(ms) = t.parse::<i64>() {
                if let Some(dt) = DateTime::from_timestamp_millis(ms) {
                    return dt.with_timezone(&shanghai).format("%Y-%m-%d").to_string();
                }
            }
        }
        let norm = t.replace('/', "-");
        if norm.len() >= 10 {
            if let Ok(d) = NaiveDate::parse_from_str(&norm[..10], "%Y-%m-%d") {
                return d.format("%Y-%m-%d").to_string();
            }
        }
    }
    String::new()
}

fn json_text_val(val: &Value) -> String {
    match val {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => {
            if *b {
                "true".into()
            } else {
                String::new()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::Array(arr) => {
            let mut parts = Vec::new();
            for item in arr {
                if let Some(txt) = item.get("text").and_then(|v| v.as_str()) {
                    parts.push(txt.to_string());
                } else if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                    parts.push(name.to_string());
                } else if let Some(s) = item.as_str() {
                    parts.push(s.to_string());
                } else if !item.is_null() {
                    parts.push(json_text_val(item));
                }
            }
            parts.join("")
        }
        Value::Object(map) => {
            if let Some(txt) = map.get("text").and_then(|v| v.as_str()) {
                return txt.to_string();
            }
            if let Some(name) = map.get("name").and_then(|v| v.as_str()) {
                return name.to_string();
            }
            if let Some(arr) = map.get("value").and_then(|v| v.as_array()) {
                return json_text_val(&Value::Array(arr.clone()));
            }
            String::new()
        }
    }
}

fn json_bool_val(val: &Value) -> bool {
    if let Some(b) = val.as_bool() {
        return b;
    }
    if let Some(n) = val.as_i64() {
        return n != 0;
    }
    if let Some(s) = val.as_str() {
        return matches!(s.trim().to_lowercase().as_str(), "true" | "1" | "是" | "yes");
    }
    false
}

fn json_i64_val(val: &Value) -> i64 {
    if let Some(n) = val.as_i64() {
        return n;
    }
    if let Some(f) = val.as_f64() {
        return f.round() as i64;
    }
    if let Some(s) = val.as_str() {
        return s.trim().parse::<f64>().map(|f| f.round() as i64).unwrap_or(0);
    }
    0
}

fn json_f64_val(val: &Value) -> f64 {
    if let Some(f) = val.as_f64() {
        return f;
    }
    if let Some(n) = val.as_i64() {
        return n as f64;
    }
    if let Some(s) = val.as_str() {
        return s.trim().parse::<f64>().unwrap_or(0.0);
    }
    0.0
}

fn extract_linked_record_ids(val: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let push_obj = |map: &serde_json::Map<String, Value>, dst: &mut Vec<String>| {
        for key in ["link_record_ids", "record_ids"] {
            if let Some(arr) = map.get(key).and_then(|v| v.as_array()) {
                for x in arr {
                    if let Some(s) = x.as_str() {
                        if !s.trim().is_empty() {
                            dst.push(s.trim().to_string());
                        }
                    }
                }
            }
        }
    };
    match val {
        Value::Object(map) => push_obj(map, &mut out),
        Value::Array(arr) => {
            for item in arr {
                if let Value::Object(map) = item {
                    push_obj(map, &mut out);
                } else if let Some(s) = item.as_str() {
                    if !s.trim().is_empty() {
                        out.push(s.trim().to_string());
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn extract_matter_code(raw: &str) -> String {
    let txt = raw.trim();
    for sep in ['｜', '|'] {
        if let Some((left, _)) = txt.split_once(sep) {
            return left.trim().to_string();
        }
    }
    txt.to_string()
}

fn extract_matter_title(raw: &str) -> String {
    let txt = raw.trim();
    for sep in ['｜', '|'] {
        if let Some((_, right)) = txt.split_once(sep) {
            return right.trim().to_string();
        }
    }
    String::new()
}

fn next_feishu_node_code(existing_codes: &HashSet<String>, matter_code: &str) -> String {
    let mut idx = 1usize;
    loop {
        let cand = format!("{matter_code}-FS{idx:02}");
        if !existing_codes.contains(&cand) {
            return cand;
        }
        idx += 1;
    }
}

async fn list_tables(
    client: &Client,
    base_url: &str,
    token: &str,
    app_token: &str,
) -> Result<HashMap<String, String>> {
    let url = format!("{base_url}/open-apis/bitable/v1/apps/{app_token}/tables?page_size=100");
    let resp = feishu_api(client, &url, reqwest::Method::GET, Some(token), None).await?;
    check_feishu_ok(&resp, "读取多维表数据表清单")?;
    let mut out = HashMap::new();
    if let Some(items) = resp
        .get("data")
        .and_then(|d| d.get("items"))
        .and_then(|v| v.as_array())
    {
        for item in items {
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let tid = item.get("table_id").and_then(|v| v.as_str()).unwrap_or("");
            if !name.is_empty() && !tid.is_empty() {
                out.insert(name.to_string(), tid.to_string());
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct TableFieldMeta {
    field_id: String,
    field_name: String,
    field_type: i64,
    is_primary: bool,
}

async fn get_table_fields(
    client: &Client,
    base_url: &str,
    token: &str,
    app_token: &str,
    table_id: &str,
) -> Vec<TableFieldMeta> {
    let url = format!(
        "{base_url}/open-apis/bitable/v1/apps/{app_token}/tables/{table_id}/fields?page_size=100"
    );
    let Ok(resp) = feishu_api(client, &url, reqwest::Method::GET, Some(token), None).await else {
        return Vec::new();
    };
    if resp.get("code").and_then(|c| c.as_i64()) != Some(0) {
        return Vec::new();
    }
    resp.get("data")
        .and_then(|d| d.get("items"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|f| TableFieldMeta {
                    field_id: f
                        .get("field_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    field_name: f
                        .get("field_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    field_type: f.get("type").and_then(|v| v.as_i64()).unwrap_or(1),
                    is_primary: f
                        .get("is_primary")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn list_all_records(
    client: &Client,
    base_url: &str,
    token: &str,
    app_token: &str,
    table_id: &str,
) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    let mut page_token = String::new();
    loop {
        let qs = if page_token.is_empty() {
            "page_size=500".to_string()
        } else {
            format!("page_size=500&page_token={page_token}")
        };
        let url = format!(
            "{base_url}/open-apis/bitable/v1/apps/{app_token}/tables/{table_id}/records/search?{qs}"
        );
        let resp =
            feishu_api(client, &url, reqwest::Method::POST, Some(token), Some(&json!({}))).await?;
        check_feishu_ok(&resp, &format!("拉取数据表记录 ({table_id})"))?;
        let data = resp.get("data").unwrap_or(&Value::Null);
        if let Some(arr) = data.get("items").and_then(|v| v.as_array()) {
            items.extend(arr.iter().cloned());
        }
        let has_more = data
            .get("has_more")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !has_more {
            break;
        }
        page_token = data
            .get("page_token")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if page_token.is_empty() {
            break;
        }
    }
    Ok(items)
}

async fn create_table(
    client: &Client,
    base_url: &str,
    token: &str,
    app_token: &str,
    name: &str,
    fields: &[Value],
    default_view_name: &str,
) -> Result<String> {
    let url = format!("{base_url}/open-apis/bitable/v1/apps/{app_token}/tables");
    let body = json!({
        "table": {
            "name": name,
            "default_view_name": default_view_name,
            "fields": fields,
        }
    });
    let resp = feishu_api(client, &url, reqwest::Method::POST, Some(token), Some(&body)).await?;
    check_feishu_ok(&resp, &format!("创建飞书数据表「{name}」"))?;
    resp.get("data")
        .and_then(|d| d.get("table_id"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| anyhow!("创建表「{name}」未返回 table_id"))
}

async fn ensure_primary_field_name(
    client: &Client,
    base_url: &str,
    token: &str,
    app_token: &str,
    table_id: &str,
    desired_name: &str,
) -> String {
    let fields = get_table_fields(client, base_url, token, app_token, table_id).await;
    let Some(primary) = fields.into_iter().find(|f| f.is_primary) else {
        return desired_name.to_string();
    };
    if primary.field_name == desired_name {
        return desired_name.to_string();
    }
    let url = format!(
        "{base_url}/open-apis/bitable/v1/apps/{app_token}/tables/{table_id}/fields/{}",
        primary.field_id
    );
    let body = json!({
        "field_name": desired_name,
        "type": primary.field_type,
    });
    if let Ok(resp) = feishu_api(client, &url, reqwest::Method::PUT, Some(token), Some(&body)).await
    {
        if resp.get("code").and_then(|c| c.as_i64()) == Some(0) {
            return desired_name.to_string();
        }
    }
    primary.field_name
}

async fn ensure_table_fields(
    client: &Client,
    base_url: &str,
    token: &str,
    app_token: &str,
    table_id: &str,
    desired_fields: &[Value],
) {
    let items = get_table_fields(client, base_url, token, app_token, table_id).await;
    if items.is_empty() {
        return;
    }
    let existing: HashSet<String> = items.into_iter().map(|f| f.field_name).collect();
    let url = format!("{base_url}/open-apis/bitable/v1/apps/{app_token}/tables/{table_id}/fields");
    for fld in desired_fields {
        let Some(fname) = fld.get("field_name").and_then(|v| v.as_str()) else {
            continue;
        };
        if existing.contains(fname) {
            continue;
        }
        let _ = feishu_api(client, &url, reqwest::Method::POST, Some(token), Some(fld)).await;
    }
}

async fn upsert_batch(
    client: &Client,
    base_url: &str,
    token: &str,
    app_token: &str,
    table_id: &str,
    existing_by_key: &HashMap<String, String>,
    rows: &[(String, serde_json::Map<String, Value>)],
) -> Result<HashMap<String, String>> {
    let mut to_create: Vec<(&str, Value)> = Vec::new();
    let mut to_update: Vec<(&str, &str, Value)> = Vec::new();

    for (key, map) in rows {
        let mut clean = serde_json::Map::new();
        for (k, v) in map {
            if !v.is_null() {
                clean.insert(k.clone(), v.clone());
            }
        }
        if let Some(rid) = existing_by_key.get(key) {
            to_update.push((key.as_str(), rid.as_str(), Value::Object(clean)));
        } else {
            to_create.push((key.as_str(), Value::Object(clean)));
        }
    }

    let mut result_map = existing_by_key.clone();

    for chunk in to_create.chunks(100) {
        let records: Vec<Value> = chunk.iter().map(|(_, f)| json!({ "fields": f })).collect();
        let url = format!(
            "{base_url}/open-apis/bitable/v1/apps/{app_token}/tables/{table_id}/records/batch_create"
        );
        let resp = feishu_api(
            client,
            &url,
            reqwest::Method::POST,
            Some(token),
            Some(&json!({ "records": records })),
        )
        .await?;
        check_feishu_ok(&resp, &format!("批量写入飞书记录 ({table_id})"))?;
        if let Some(created_recs) = resp
            .get("data")
            .and_then(|d| d.get("records"))
            .and_then(|r| r.as_array())
        {
            for ((key, _), rec) in chunk.iter().zip(created_recs.iter()) {
                if let Some(rid) = rec.get("record_id").and_then(|v| v.as_str()) {
                    result_map.insert((*key).to_string(), rid.to_string());
                }
            }
        }
    }

    for chunk in to_update.chunks(100) {
        let records: Vec<Value> = chunk
            .iter()
            .map(|(_, rid, f)| json!({ "record_id": rid, "fields": f }))
            .collect();
        let url = format!(
            "{base_url}/open-apis/bitable/v1/apps/{app_token}/tables/{table_id}/records/batch_update"
        );
        let resp = feishu_api(
            client,
            &url,
            reqwest::Method::POST,
            Some(token),
            Some(&json!({ "records": records })),
        )
        .await?;
        check_feishu_ok(&resp, &format!("批量更新飞书记录 ({table_id})"))?;
    }

    Ok(result_map)
}

fn dynamic_client_options(client_groups: &[String]) -> Vec<Value> {
    let mut set = BTreeSet::new();
    for cg in client_groups {
        let t = cg.trim();
        if !t.is_empty() {
            set.insert(t.to_string());
        }
    }
    set.insert("其他".to_string());
    set.into_iter().map(|name| json!({ "name": name })).collect()
}

fn matters_schema(client_groups: &[String]) -> Vec<Value> {
    vec![
        json!({ "field_name": default_cases_primary(), "type": 1 }),
        json!({
            "field_name": "客户/项目组",
            "type": 3,
            "property": { "options": dynamic_client_options(client_groups) }
        }),
        json!({
            "field_name": "业务类型",
            "type": 3,
            "property": {
                "options": [
                    {"name": "民事诉讼"},
                    {"name": "行政诉讼"},
                    {"name": "行政裁决"},
                    {"name": "专利无效"},
                    {"name": "专利审查"},
                    {"name": "检测与诉前专项"},
                    {"name": "商标/著作权"},
                    {"name": "其他非诉"}
                ]
            }
        }),
        json!({ "field_name": "案件或专项名称", "type": 1 }),
        json!({ "field_name": "案号/编号", "type": 1 }),
        json!({ "field_name": "专利号/标的", "type": 1 }),
        json!({ "field_name": "审理机关/对接方", "type": 1 }),
        json!({ "field_name": "当事人/相对方", "type": 1 }),
        json!({
            "field_name": "总体状态灯",
            "type": 3,
            "property": {
                "options": [
                    {"name": "🟢 正常推进"},
                    {"name": "🟡 需关注或待确认"},
                    {"name": "🔴 临期或受阻"},
                    {"name": "⚪ 待通知"},
                    {"name": "✅ 已结案"}
                ]
            }
        }),
        json!({ "field_name": "当前阶段概述", "type": 1 }),
        json!({ "field_name": "主办律师", "type": 1 }),
        json!({ "field_name": "团队成员", "type": 1 }),
        json!({ "field_name": "对外汇报纳入", "type": 7 }),
        json!({ "field_name": "内部卷号", "type": 1 }),
        json!({ "field_name": "金助理案号", "type": 1 }),
        json!({ "field_name": "关联卷宗路径", "type": 1 }),
        json!({ "field_name": "后续步骤与备注", "type": 1 }),
    ]
}

const fn default_cases_primary() -> &'static str {
    "案件（编号｜名称）"
}

fn milestones_schema(
    matters_tid: &str,
    client_groups: &[String],
    include_link: bool,
) -> Vec<Value> {
    let mut fields = vec![json!({ "field_name": "节点事项", "type": 1 })];
    if include_link {
        fields.push(json!({
            "field_name": "所属事项",
            "type": 21,
            "property": {
                "table_id": matters_tid,
                "multiple": false,
                "back_field_name": "关联节点"
            }
        }));
    }
    fields.extend([
        json!({ "field_name": "系统节点编号", "type": 1 }),
        json!({ "field_name": "所属事项编号", "type": 1 }),
        json!({ "field_name": "父节点编号", "type": 1 }),
        json!({
            "field_name": "WBS层级",
            "type": 3,
            "property": {
                "options": [
                    {"name": "L1-阶段(Phase)"},
                    {"name": "L2-模块(Module)"},
                    {"name": "L3-工作项(WorkItem)"},
                    {"name": "独立节点"}
                ]
            }
        }),
        json!({ "field_name": "节点名称", "type": 1 }),
        json!({
            "field_name": "节点类型",
            "type": 3,
            "property": {
                "options": [
                    {"name": "工作包/阶段(WP)"},
                    {"name": "WBS工作项"},
                    {"name": "法定期限"},
                    {"name": "开庭/口审"},
                    {"name": "内部任务"},
                    {"name": "待客户决策"},
                    {"name": "待澄清事项"}
                ]
            }
        }),
        json!({
            "field_name": "日期口径",
            "type": 3,
            "property": {
                "options": [
                    {"name": "正式日期"},
                    {"name": "期限待核"},
                    {"name": "内部目标"},
                    {"name": "预计窗口"},
                    {"name": "待通知"}
                ]
            }
        }),
        json!({ "field_name": "开始日期", "type": 5, "property": {"date_formatter": "yyyy/MM/dd"} }),
        json!({ "field_name": "截止/节点日期", "type": 5, "property": {"date_formatter": "yyyy/MM/dd"} }),
        json!({ "field_name": "预计窗口说明", "type": 1 }),
        json!({
            "field_name": "状态",
            "type": 3,
            "property": {
                "options": [
                    {"name": "待核验"},
                    {"name": "待通知"},
                    {"name": "未开始"},
                    {"name": "进行中"},
                    {"name": "待召开"},
                    {"name": "待客户确认"},
                    {"name": "已完成"},
                    {"name": "已取消"}
                ]
            }
        }),
        json!({
            "field_name": "状态灯",
            "type": 3,
            "property": {
                "options": [
                    {"name": "🟢 正常"},
                    {"name": "🟡 关注"},
                    {"name": "🔴 临期/风险"}
                ]
            }
        }),
        json!({ "field_name": "进度(%)", "type": 2, "property": {"formatter": "0"} }),
        json!({ "field_name": "负责人", "type": 1 }),
        json!({ "field_name": "上次汇报以来进展", "type": 1 }),
        json!({ "field_name": "下一步行动", "type": 1 }),
        json!({ "field_name": "依据/来源", "type": 1 }),
        json!({ "field_name": "合同费用(RMB)", "type": 2, "property": {"formatter": "0"} }),
        json!({ "field_name": "对外可见", "type": 7 }),
        json!({
            "field_name": "客户/项目组",
            "type": 3,
            "property": { "options": dynamic_client_options(client_groups) }
        }),
        json!({ "field_name": "所属案件名称", "type": 1 }),
        json!({
            "field_name": "节点来源",
            "type": 3,
            "property": {
                "options": [
                    {"name": "正式台账"},
                    {"name": "案卷历史留痕"},
                    {"name": "案卷推测待核"},
                    {"name": "预定义程序"},
                    {"name": "AI随手录"},
                    {"name": "手工录入"}
                ]
            }
        }),
        json!({
            "field_name": "人工核验",
            "type": 3,
            "property": {
                "options": [
                    {"name": "✅ 已核对"},
                    {"name": "🔍 待人工核对"},
                    {"name": "⚠️ 期限待核"},
                    {"name": "⚪ 历史留痕"}
                ]
            }
        }),
        json!({ "field_name": "排序序号", "type": 2, "property": {"formatter": "0"} }),
    ]);
    fields
}

fn contacts_schema(matters_tid: &str, include_link: bool) -> Vec<Value> {
    let mut fields = vec![
        json!({ "field_name": "姓名/机构", "type": 1 }),
        json!({
            "field_name": "身份",
            "type": 3,
            "property": {
                "options": [
                    {"name": "法官"},
                    {"name": "法官助理"},
                    {"name": "书记员"},
                    {"name": "审查员/合议庭"},
                    {"name": "检测机构"},
                    {"name": "客户对接人"},
                    {"name": "合作所"}
                ]
            }
        }),
        json!({ "field_name": "所属机关/单位", "type": 1 }),
        json!({ "field_name": "联系方式", "type": 1 }),
    ];
    if include_link {
        fields.push(json!({
            "field_name": "关联事项",
            "type": 21,
            "property": {
                "table_id": matters_tid,
                "multiple": true,
                "back_field_name": "官方与外部联系人"
            }
        }));
    }
    fields.push(json!({ "field_name": "联系记录与备注", "type": 1 }));
    fields
}

async fn ensure_bitable_tables(
    client: &Client,
    base_url: &str,
    token: &str,
    app_token: &str,
    client_groups: &[String],
) -> Result<(String, String, String)> {
    let tables = list_tables(client, base_url, token, app_token).await?;

    let matters_tid = if let Some(id) = tables.get(DEFAULT_CASES_TABLE_NAME) {
        let _ = ensure_primary_field_name(
            client,
            base_url,
            token,
            app_token,
            id,
            default_cases_primary(),
        )
        .await;
        ensure_table_fields(client, base_url, token, app_token, id, &matters_schema(client_groups))
            .await;
        id.clone()
    } else {
        create_table(
            client,
            base_url,
            token,
            app_token,
            DEFAULT_CASES_TABLE_NAME,
            &matters_schema(client_groups),
            "全部在办",
        )
        .await?
    };

    let milestones_tid = if let Some(id) = tables.get(DEFAULT_NODES_TABLE_NAME) {
        let _ = ensure_primary_field_name(client, base_url, token, app_token, id, "节点事项").await;
        ensure_table_fields(
            client,
            base_url,
            token,
            app_token,
            id,
            &milestones_schema(&matters_tid, client_groups, true),
        )
        .await;
        id.clone()
    } else {
        match create_table(
            client,
            base_url,
            token,
            app_token,
            DEFAULT_NODES_TABLE_NAME,
            &milestones_schema(&matters_tid, client_groups, true),
            "全部节点",
        )
        .await
        {
            Ok(id) => id,
            Err(_) => {
                let id = create_table(
                    client,
                    base_url,
                    token,
                    app_token,
                    DEFAULT_NODES_TABLE_NAME,
                    &milestones_schema(&matters_tid, client_groups, false),
                    "全部节点",
                )
                .await?;
                ensure_table_fields(
                    client,
                    base_url,
                    token,
                    app_token,
                    &id,
                    &milestones_schema(&matters_tid, client_groups, true),
                )
                .await;
                id
            }
        }
    };

    let contacts_tid = if let Some(id) = tables.get(DEFAULT_CONTACTS_TABLE_NAME) {
        ensure_table_fields(
            client,
            base_url,
            token,
            app_token,
            id,
            &contacts_schema(&matters_tid, true),
        )
        .await;
        id.clone()
    } else {
        match create_table(
            client,
            base_url,
            token,
            app_token,
            DEFAULT_CONTACTS_TABLE_NAME,
            &contacts_schema(&matters_tid, true),
            "全部联系人",
        )
        .await
        {
            Ok(id) => id,
            Err(_) => {
                let id = create_table(
                    client,
                    base_url,
                    token,
                    app_token,
                    DEFAULT_CONTACTS_TABLE_NAME,
                    &contacts_schema(&matters_tid, false),
                    "全部联系人",
                )
                .await?;
                ensure_table_fields(
                    client,
                    base_url,
                    token,
                    app_token,
                    &id,
                    &contacts_schema(&matters_tid, true),
                )
                .await;
                id
            }
        }
    };

    Ok((matters_tid, milestones_tid, contacts_tid))
}

pub async fn pull_from_feishu(config: &AppConfig) -> Result<FeishuSyncResult> {
    pull_from_feishu_with_base_url(config, DEFAULT_FEISHU_OPEN_API).await
}

pub async fn pull_from_feishu_with_base_url(
    config: &AppConfig,
    base_url: &str,
) -> Result<FeishuSyncResult> {
    ensure_feishu_remote_allowed(config)?;
    let base_url = base_url.trim_end_matches('/');
    let creds = resolve_credentials(config);
    if creds.app_token.trim().is_empty() {
        anyhow::bail!(
            "尚未配置飞书多维表链接或 App Token。请在「偏好设置 -> 飞书多维表同步」中粘贴多维表 URL。"
        );
    }

    let client = feishu_http_client()?;
    let token = get_tenant_access_token(&client, base_url, &creds).await?;
    let tables = list_tables(&client, base_url, &token, &creds.app_token).await?;

    let matters_tid = tables
        .get(DEFAULT_CASES_TABLE_NAME)
        .cloned()
        .ok_or_else(|| anyhow!("多维表中未找到「{DEFAULT_CASES_TABLE_NAME}」数据表"))?;
    let milestones_tid = tables
        .get(DEFAULT_NODES_TABLE_NAME)
        .cloned()
        .ok_or_else(|| anyhow!("多维表中未找到「{DEFAULT_NODES_TABLE_NAME}」数据表"))?;
    let contacts_tid = tables.get(DEFAULT_CONTACTS_TABLE_NAME).cloned();

    let m_fields =
        get_table_fields(&client, base_url, &token, &creds.app_token, &matters_tid).await;
    let n_fields =
        get_table_fields(&client, base_url, &token, &creds.app_token, &milestones_tid).await;
    let m_primary = m_fields
        .iter()
        .find(|f| f.is_primary)
        .map(|f| f.field_name.clone())
        .unwrap_or_else(|| default_cases_primary().to_string());
    let n_primary = n_fields
        .iter()
        .find(|f| f.is_primary)
        .map(|f| f.field_name.clone())
        .unwrap_or_else(|| "节点事项".to_string());
    let n_field_names: HashSet<String> = n_fields.into_iter().map(|f| f.field_name).collect();

    let matter_recs =
        list_all_records(&client, base_url, &token, &creds.app_token, &matters_tid).await?;
    let node_recs =
        list_all_records(&client, base_url, &token, &creds.app_token, &milestones_tid).await?;
    let contact_recs = if let Some(ref ctid) = contacts_tid {
        list_all_records(&client, base_url, &token, &creds.app_token, ctid)
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let mut pepin = db::open_conn(&config.db_path)?;
    let ts = db::now_iso();

    let mut created_matters = 0usize;
    let mut updated_matters = 0usize;
    let mut created_nodes = 0usize;
    let mut updated_nodes = 0usize;
    let mut pulled_contacts = 0usize;
    let mut backfill_rows: Vec<(String, serde_json::Map<String, Value>)> = Vec::new();
    let mut backfill_existing: HashMap<String, String> = HashMap::new();

    {
        let tx = pepin.transaction()?;

        // Existing matters snapshot
        let mut local_by_code: HashMap<String, i64> = HashMap::new();
        let mut local_by_rid: HashMap<String, (i64, String)> = HashMap::new();
        let mut title_to_code: HashMap<String, String> = HashMap::new();
        let mut client_by_code: HashMap<String, String> = HashMap::new();
        let mut title_by_code: HashMap<String, String> = HashMap::new();
        {
            let mut stmt =
                tx.prepare("SELECT id, matter_code, title, client_group, feishu_record_id FROM matters")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            for r in rows {
                let (id, code, title, cg, rid) = r?;
                local_by_code.insert(code.clone(), id);
                if !rid.is_empty() {
                    local_by_rid.insert(rid, (id, code.clone()));
                }
                if !title.is_empty() {
                    title_to_code.insert(title.clone(), code.clone());
                }
                client_by_code.insert(code.clone(), cg);
                title_by_code.insert(code, title);
            }
        }

        let mut rid_to_matter_code: HashMap<String, String> = HashMap::new();

        for rec in &matter_recs {
            let Some(f) = rec.get("fields").and_then(|v| v.as_object()) else {
                continue;
            };
            let rid = rec
                .get("record_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let raw_pri = f.get(&m_primary).map(json_text_val).unwrap_or_default();
            let code_field = f.get("事项编号").map(json_text_val).unwrap_or_default();
            let mut code = if !code_field.trim().is_empty() {
                code_field.trim().to_string()
            } else {
                extract_matter_code(&raw_pri)
            };
            if code.is_empty() {
                if let Some((_, existing_code)) = local_by_rid.get(&rid) {
                    code = existing_code.clone();
                } else {
                    continue;
                }
            }
            if !rid.is_empty() {
                rid_to_matter_code.insert(rid.clone(), code.clone());
            }

            let client_group = first_non_empty(&[
                f.get("客户/项目组")
                    .map(json_text_val)
                    .unwrap_or_default()
                    .as_str(),
                "其他",
            ]);
            let case_type = first_non_empty(&[
                f.get("业务类型")
                    .map(json_text_val)
                    .unwrap_or_default()
                    .as_str(),
                "其他非诉",
            ]);
            let title_from_field = f
                .get("案件或专项名称")
                .map(json_text_val)
                .unwrap_or_default();
            let title = first_non_empty(&[
                title_from_field.as_str(),
                extract_matter_title(&raw_pri).as_str(),
                code.as_str(),
            ]);
            let docket_no = f.get("案号/编号").map(json_text_val).unwrap_or_default();
            let patent_no = f.get("专利号/标的").map(json_text_val).unwrap_or_default();
            let forum = f
                .get("审理机关/对接方")
                .map(json_text_val)
                .unwrap_or_default();
            let parties = f
                .get("当事人/相对方")
                .map(json_text_val)
                .unwrap_or_default();
            let health_status = first_non_empty(&[
                f.get("总体状态灯")
                    .map(json_text_val)
                    .unwrap_or_default()
                    .as_str(),
                "🟢 正常推进",
            ]);
            let stage_summary = f
                .get("当前阶段概述")
                .map(json_text_val)
                .unwrap_or_default();
            let lead_owners = f.get("主办律师").map(json_text_val).unwrap_or_default();
            let team_members = f.get("团队成员").map(json_text_val).unwrap_or_default();
            let client_visible = f.get("对外汇报纳入").map(json_bool_val).unwrap_or(false);
            let internal_docket_no = f.get("内部卷号").map(json_text_val).unwrap_or_default();
            let jinzhuli_no = f.get("金助理案号").map(json_text_val).unwrap_or_default();
            let myna_folder_path = f
                .get("关联卷宗路径")
                .map(json_text_val)
                .unwrap_or_default();
            let next_steps_summary = f
                .get("后续步骤与备注")
                .map(json_text_val)
                .unwrap_or_default();

            let existing_id = local_by_code
                .get(&code)
                .copied()
                .or_else(|| local_by_rid.get(&rid).map(|(id, _)| *id));

            let mid = if let Some(id) = existing_id {
                tx.execute(
                    "UPDATE matters SET
                        matter_code = ?1, client_group = ?2, case_type = ?3, title = ?4,
                        docket_no = ?5, patent_no = ?6, forum = ?7, parties = ?8,
                        health_status = ?9, stage_summary = ?10, lead_owners = ?11,
                        team_members = ?12, client_visible = ?13, internal_docket_no = ?14,
                        jinzhuli_no = ?15, myna_folder_path = ?16, next_steps_summary = ?17,
                        feishu_record_id = ?18, updated_at = ?19
                     WHERE id = ?20",
                    params![
                        code,
                        client_group,
                        case_type,
                        title,
                        docket_no,
                        patent_no,
                        forum,
                        parties,
                        health_status,
                        stage_summary,
                        lead_owners,
                        team_members,
                        if client_visible { 1 } else { 0 },
                        internal_docket_no,
                        jinzhuli_no,
                        myna_folder_path,
                        next_steps_summary,
                        rid,
                        ts,
                        id,
                    ],
                )?;
                updated_matters += 1;
                id
            } else {
                tx.execute(
                    "INSERT INTO matters (
                        matter_code, client_group, case_type, title, docket_no, patent_no,
                        forum, parties, health_status, stage_summary, lead_owners, team_members,
                        client_visible, internal_docket_no, jinzhuli_no, myna_folder_path,
                        next_steps_summary, feishu_record_id, archived, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 0, ?19, ?19)",
                    params![
                        code,
                        client_group,
                        case_type,
                        title,
                        docket_no,
                        patent_no,
                        forum,
                        parties,
                        health_status,
                        stage_summary,
                        lead_owners,
                        team_members,
                        if client_visible { 1 } else { 0 },
                        internal_docket_no,
                        jinzhuli_no,
                        myna_folder_path,
                        next_steps_summary,
                        rid,
                        ts,
                    ],
                )?;
                created_matters += 1;
                tx.last_insert_rowid()
            };

            local_by_code.insert(code.clone(), mid);
            if !rid.is_empty() {
                local_by_rid.insert(rid, (mid, code.clone()));
            }
            if !title.is_empty() {
                title_to_code.insert(title.clone(), code.clone());
            }
            client_by_code.insert(code.clone(), client_group);
            title_by_code.insert(code, title);
        }

        // Existing nodes snapshot
        let mut node_by_code: HashMap<String, i64> = HashMap::new();
        let mut node_by_rid: HashMap<String, (i64, String)> = HashMap::new();
        let mut all_node_codes: HashSet<String> = HashSet::new();
        {
            let mut stmt = tx.prepare("SELECT id, node_code, feishu_record_id FROM nodes")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for r in rows {
                let (id, nc, rid) = r?;
                all_node_codes.insert(nc.clone());
                node_by_code.insert(nc.clone(), id);
                if !rid.is_empty() {
                    node_by_rid.insert(rid, (id, nc));
                }
            }
        }

        let mut parent_links: Vec<(i64, String)> = Vec::new();

        for rec in &node_recs {
            let Some(f) = rec.get("fields").and_then(|v| v.as_object()) else {
                continue;
            };
            let rid = rec
                .get("record_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let sys_nc = f
                .get("系统节点编号")
                .map(json_text_val)
                .unwrap_or_default()
                .trim()
                .to_string();
            let alt_nc = f
                .get("节点编号")
                .map(json_text_val)
                .unwrap_or_default()
                .trim()
                .to_string();
            let mut nc = if !sys_nc.is_empty() { sys_nc } else { alt_nc };
            if nc.is_empty() {
                if let Some((_, existing_nc)) = node_by_rid.get(&rid) {
                    nc = existing_nc.clone();
                }
            }
            let raw_title = first_non_empty(&[
                f.get(&n_primary).map(json_text_val).unwrap_or_default().as_str(),
                f.get("节点名称").map(json_text_val).unwrap_or_default().as_str(),
            ]);
            if nc.is_empty() && raw_title.is_empty() {
                continue;
            }

            let mut m_code = String::new();
            if let Some(link_val) = f.get("所属事项") {
                for linked_rid in extract_linked_record_ids(link_val) {
                    if let Some(mc) = rid_to_matter_code.get(&linked_rid) {
                        m_code = mc.clone();
                        break;
                    }
                }
            }
            if m_code.is_empty() {
                let raw_mc = f.get("所属事项编号").map(json_text_val).unwrap_or_default();
                m_code = extract_matter_code(&raw_mc);
            }
            if m_code.is_empty() {
                let raw_mname = f
                    .get("所属案件名称")
                    .map(json_text_val)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                m_code = title_to_code
                    .get(&raw_mname)
                    .cloned()
                    .unwrap_or_else(|| extract_matter_code(&raw_mname));
            }
            let Some(&matter_id) = local_by_code.get(&m_code) else {
                continue;
            };

            let is_brand_new = nc.is_empty();
            if is_brand_new {
                nc = next_feishu_node_code(&all_node_codes, &m_code);
                all_node_codes.insert(nc.clone());
            }

            let title = if raw_title.is_empty() {
                nc.clone()
            } else {
                raw_title
            };
            let wbs_level = first_non_empty(&[
                f.get("WBS层级").map(json_text_val).unwrap_or_default().as_str(),
                "独立节点",
            ]);
            let node_kind = first_non_empty(&[
                f.get("节点类型").map(json_text_val).unwrap_or_default().as_str(),
                "内部任务",
            ]);
            let date_certainty = first_non_empty(&[
                f.get("日期口径").map(json_text_val).unwrap_or_default().as_str(),
                "预计窗口",
            ]);
            let start_date = f.get("开始日期").map(ms_to_date).unwrap_or_default();
            let due_date = f.get("截止/节点日期").map(ms_to_date).unwrap_or_default();
            let window_label = f.get("预计窗口说明").map(json_text_val).unwrap_or_default();
            let status = first_non_empty(&[
                f.get("状态").map(json_text_val).unwrap_or_default().as_str(),
                "未开始",
            ]);
            let rag_status = first_non_empty(&[
                f.get("状态灯").map(json_text_val).unwrap_or_default().as_str(),
                "🟢 正常",
            ]);
            let progress_pct = f.get("进度(%)").map(json_i64_val).unwrap_or(0).clamp(0, 100);
            let assignee = f.get("负责人").map(json_text_val).unwrap_or_default();
            let progress_note = f
                .get("上次汇报以来进展")
                .map(json_text_val)
                .unwrap_or_default();
            let next_action = f.get("下一步行动").map(json_text_val).unwrap_or_default();
            let source_ref = f.get("依据/来源").map(json_text_val).unwrap_or_default();
            let fee_rmb = f.get("合同费用(RMB)").map(json_f64_val).unwrap_or(0.0);
            let client_visible = f.get("对外可见").map(json_bool_val).unwrap_or(false);
            let node_origin = first_non_empty(&[
                f.get("节点来源").map(json_text_val).unwrap_or_default().as_str(),
                "手工录入",
            ]);
            let review_status = first_non_empty(&[
                f.get("人工核验").map(json_text_val).unwrap_or_default().as_str(),
                if is_brand_new {
                    "✅ 已核对"
                } else {
                    "🔍 待人工核对"
                },
            ]);
            let sort_order = f.get("排序序号").map(json_i64_val).unwrap_or(0);

            let existing_nid = node_by_code
                .get(&nc)
                .copied()
                .or_else(|| node_by_rid.get(&rid).map(|(id, _)| *id));

            let nid = if let Some(id) = existing_nid {
                tx.execute(
                    "UPDATE nodes SET
                        node_code = ?1, matter_id = ?2, wbs_level = ?3, sort_order = ?4,
                        title = ?5, node_kind = ?6, date_certainty = ?7, start_date = ?8,
                        due_date = ?9, window_label = ?10, status = ?11, rag_status = ?12,
                        assignee = ?13, progress_pct = ?14, progress_note = ?15, next_action = ?16,
                        source_ref = ?17, fee_rmb = ?18, client_visible = ?19, node_origin = ?20,
                        review_status = ?21, feishu_record_id = ?22, updated_at = ?23
                     WHERE id = ?24",
                    params![
                        nc,
                        matter_id,
                        wbs_level,
                        sort_order,
                        title,
                        node_kind,
                        date_certainty,
                        start_date,
                        due_date,
                        window_label,
                        status,
                        rag_status,
                        assignee,
                        progress_pct,
                        progress_note,
                        next_action,
                        source_ref,
                        fee_rmb,
                        if client_visible { 1 } else { 0 },
                        node_origin,
                        review_status,
                        rid,
                        ts,
                        id,
                    ],
                )?;
                updated_nodes += 1;
                id
            } else {
                tx.execute(
                    "INSERT INTO nodes (
                        node_code, matter_id, wbs_level, sort_order, title, node_kind,
                        date_certainty, start_date, due_date, window_label, status, rag_status,
                        assignee, progress_pct, progress_note, next_action, source_ref, fee_rmb,
                        client_visible, node_origin, review_status, feishu_record_id, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?23)",
                    params![
                        nc,
                        matter_id,
                        wbs_level,
                        sort_order,
                        title,
                        node_kind,
                        date_certainty,
                        start_date,
                        due_date,
                        window_label,
                        status,
                        rag_status,
                        assignee,
                        progress_pct,
                        progress_note,
                        next_action,
                        source_ref,
                        fee_rmb,
                        if client_visible { 1 } else { 0 },
                        node_origin,
                        review_status,
                        rid,
                        ts,
                    ],
                )?;
                created_nodes += 1;
                tx.last_insert_rowid()
            };

            node_by_code.insert(nc.clone(), nid);
            if !rid.is_empty() {
                node_by_rid.insert(rid.clone(), (nid, nc.clone()));
            }

            let p_code = f
                .get("父节点编号")
                .map(json_text_val)
                .unwrap_or_default()
                .trim()
                .to_string();
            if !p_code.is_empty() && p_code != nc {
                parent_links.push((nid, p_code));
            }

            if is_brand_new && !rid.is_empty() {
                let mut bf = serde_json::Map::new();
                bf.insert("所属事项编号".into(), Value::String(m_code.clone()));
                if let Some(cg) = client_by_code.get(&m_code) {
                    bf.insert("客户/项目组".into(), Value::String(cg.clone()));
                }
                if let Some(mt) = title_by_code.get(&m_code) {
                    bf.insert("所属案件名称".into(), Value::String(mt.clone()));
                }
                bf.insert("节点名称".into(), Value::String(title.clone()));
                if n_field_names.contains("系统节点编号") {
                    bf.insert("系统节点编号".into(), Value::String(nc.clone()));
                }
                if n_field_names.contains("节点编号") && n_primary != "节点编号" {
                    bf.insert("节点编号".into(), Value::String(nc.clone()));
                }
                backfill_existing.insert(nc.clone(), rid);
                backfill_rows.push((nc, bf));
            }
        }

        // Second pass: resolve parent_id links cleanly
        for (nid, p_code) in parent_links {
            if let Some(&pid) = node_by_code.get(&p_code) {
                if pid != nid {
                    tx.execute(
                        "UPDATE nodes SET parent_id = ?1 WHERE id = ?2",
                        params![pid, nid],
                    )?;
                }
            }
        }

        // Optional contacts sync
        for rec in &contact_recs {
            let Some(f) = rec.get("fields").and_then(|v| v.as_object()) else {
                continue;
            };
            let rid = rec
                .get("record_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let name = f
                .get("姓名/机构")
                .map(json_text_val)
                .unwrap_or_default()
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let role = first_non_empty(&[
                f.get("身份").map(json_text_val).unwrap_or_default().as_str(),
                "客户对接人",
            ]);
            let org = f.get("所属机关/单位").map(json_text_val).unwrap_or_default();
            let contact_info = f.get("联系方式").map(json_text_val).unwrap_or_default();
            let notes = f
                .get("联系记录与备注")
                .map(json_text_val)
                .unwrap_or_default();

            let existing_cid: Option<i64> = if !rid.is_empty() {
                tx.query_row(
                    "SELECT id FROM contacts WHERE feishu_record_id = ?1",
                    params![rid],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            }
            .or_else(|| {
                tx.query_row(
                    "SELECT id FROM contacts WHERE name = ?1",
                    params![name],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten()
            });

            let cid = if let Some(id) = existing_cid {
                tx.execute(
                    "UPDATE contacts SET name = ?1, role = ?2, organization = ?3, contact_info = ?4, notes = ?5, feishu_record_id = ?6, updated_at = ?7 WHERE id = ?8",
                    params![name, role, org, contact_info, notes, rid, ts, id],
                )?;
                id
            } else {
                tx.execute(
                    "INSERT INTO contacts (name, role, organization, contact_info, notes, feishu_record_id, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    params![name, role, org, contact_info, notes, rid, ts],
                )?;
                tx.last_insert_rowid()
            };

            if let Some(link_val) = f.get("关联事项") {
                for linked_rid in extract_linked_record_ids(link_val) {
                    if let Some(mc) = rid_to_matter_code.get(&linked_rid) {
                        if let Some(&mid) = local_by_code.get(mc) {
                            let _ = tx.execute(
                                "INSERT OR IGNORE INTO contact_matters (contact_id, matter_id) VALUES (?1, ?2)",
                                params![cid, mid],
                            );
                        }
                    }
                }
            }
            pulled_contacts += 1;
        }

        write_sync_state(&tx, "feishu_last_pull_at", &ts, &ts)?;
        write_sync_state(&tx, "feishu_app_token", &creds.app_token, &ts)?;
        write_sync_state(&tx, "feishu_app_url", &creds.app_url, &ts)?;
        tx.commit()?;
    }

    // Backfill newly numbered -FSxx codes to Feishu only when base is not legacy read-only
    let mut backfilled_nodes = 0usize;
    if !backfill_rows.is_empty() && !is_legacy_readonly_token(&creds.app_token) {
        if upsert_batch(
            &client,
            base_url,
            &token,
            &creds.app_token,
            &milestones_tid,
            &backfill_existing,
            &backfill_rows,
        )
        .await
        .is_ok()
        {
            backfilled_nodes = backfill_rows.len();
        }
    }

    // Hydrate 4-track procedure profiles cleanly on imported matters
    if let Ok(wb) = crate::workbench_db::open_workbench_conn(&config.workbench_db_path) {
        let _ = crate::procedures::list_all_matter_procedure_bundles(&pepin, Some(&wb));
    }

    Ok(FeishuSyncResult {
        ok: true,
        direction: "pull".to_string(),
        app_token: creds.app_token,
        app_url: creds.app_url,
        matters_count: created_matters + updated_matters,
        nodes_count: created_nodes + updated_nodes,
        contacts_count: pulled_contacts,
        created_matters,
        updated_matters,
        created_nodes,
        updated_nodes,
        backfilled_nodes,
        synced_at: ts,
    })
}

pub async fn push_to_feishu(config: &AppConfig) -> Result<FeishuSyncResult> {
    push_to_feishu_with_base_url(config, DEFAULT_FEISHU_OPEN_API).await
}

pub async fn push_to_feishu_with_base_url(
    config: &AppConfig,
    base_url: &str,
) -> Result<FeishuSyncResult> {
    ensure_feishu_remote_allowed(config)?;
    let base_url = base_url.trim_end_matches('/');
    let mut creds = resolve_credentials(config);
    if is_legacy_readonly_token(&creds.app_token) {
        anyhow::bail!("安全拦截：目标飞书多维表为只读历史表，已禁止写入操作。");
    }

    let client = feishu_http_client()?;
    let token = get_tenant_access_token(&client, base_url, &creds).await?;

    if creds.app_token.trim().is_empty() {
        let url = format!("{base_url}/open-apis/bitable/v1/apps");
        let resp = feishu_api(
            &client,
            &url,
            reqwest::Method::POST,
            Some(&token),
            Some(&json!({ "name": "Casy · 案件与排期多维台账" })),
        )
        .await?;
        check_feishu_ok(&resp, "创建新飞书多维表格")?;
        let app_info = resp
            .get("data")
            .and_then(|d| d.get("app"))
            .ok_or_else(|| anyhow!("创建飞书多维表返回缺少 app 信息"))?;
        let new_token = app_info
            .get("app_token")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if new_token.is_empty() {
            anyhow::bail!("创建飞书多维表未返回 app_token");
        }
        let new_url = app_info
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://my.feishu.cn/base/{new_token}"));
        creds.app_token = new_token.clone();
        creds.app_url = new_url.clone();

        let cfg_path = feishu_config_path(config);
        let mut stored = read_stored_config(&cfg_path);
        stored.app_id = creds.app_id.clone();
        stored.app_secret = creds.app_secret.clone();
        stored.app_token = new_token;
        stored.app_url = new_url;
        let _ = write_stored_config(&cfg_path, &stored);
    }

    let conn = db::open_conn(&config.db_path)?;
    let today = db::today_date();
    let matters = db::list_matters(&conn, today, None, None, false)?;
    let nodes = db::list_nodes(&conn, today, None, None, None, false, false, None)?;
    let client_groups: Vec<String> = matters.iter().map(|m| m.client_group.clone()).collect();

    let (matters_tid, milestones_tid, contacts_tid) =
        ensure_bitable_tables(&client, base_url, &token, &creds.app_token, &client_groups).await?;

    // 1. Push Matters
    let m_primary = ensure_primary_field_name(
        &client,
        base_url,
        &token,
        &creds.app_token,
        &matters_tid,
        default_cases_primary(),
    )
    .await;
    let m_field_names: HashSet<String> =
        get_table_fields(&client, base_url, &token, &creds.app_token, &matters_tid)
            .await
            .into_iter()
            .map(|f| f.field_name)
            .collect();

    let existing_matter_recs =
        list_all_records(&client, base_url, &token, &creds.app_token, &matters_tid).await?;
    let mut remote_matter_rids = HashSet::new();
    let mut existing_matters_map = HashMap::new();
    for rec in &existing_matter_recs {
        let rid = rec
            .get("record_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if rid.is_empty() {
            continue;
        }
        remote_matter_rids.insert(rid.clone());
        if let Some(f) = rec.get("fields").and_then(|v| v.as_object()) {
            let code = first_non_empty(&[
                f.get("事项编号").map(json_text_val).unwrap_or_default().as_str(),
                extract_matter_code(&f.get(&m_primary).map(json_text_val).unwrap_or_default())
                    .as_str(),
            ]);
            if !code.is_empty() {
                existing_matters_map.insert(code, rid);
            }
        }
    }
    for m in &matters {
        if !m.feishu_record_id.is_empty() && remote_matter_rids.contains(&m.feishu_record_id) {
            existing_matters_map.insert(m.matter_code.clone(), m.feishu_record_id.clone());
        }
    }

    let mut matter_rows = Vec::with_capacity(matters.len());
    let mut created_matters = 0usize;
    let mut updated_matters = 0usize;
    for m in &matters {
        if existing_matters_map.contains_key(&m.matter_code) {
            updated_matters += 1;
        } else {
            created_matters += 1;
        }
        let mut map = serde_json::Map::new();
        map.insert(
            m_primary.clone(),
            Value::String(format!("{}｜{}", m.matter_code, m.title)),
        );
        map.insert("客户/项目组".into(), Value::String(m.client_group.clone()));
        map.insert("业务类型".into(), Value::String(m.case_type.clone()));
        map.insert("案件或专项名称".into(), Value::String(m.title.clone()));
        map.insert("案号/编号".into(), Value::String(m.docket_no.clone()));
        map.insert("专利号/标的".into(), Value::String(m.patent_no.clone()));
        map.insert("审理机关/对接方".into(), Value::String(m.forum.clone()));
        map.insert("当事人/相对方".into(), Value::String(m.parties.clone()));
        map.insert(
            "总体状态灯".into(),
            Value::String(first_non_empty(&[m.health_status.as_str(), "🟢 正常推进"])),
        );
        map.insert("当前阶段概述".into(), Value::String(m.stage_summary.clone()));
        map.insert("主办律师".into(), Value::String(m.lead_owners.clone()));
        map.insert("团队成员".into(), Value::String(m.team_members.clone()));
        map.insert("对外汇报纳入".into(), Value::Bool(m.client_visible));
        map.insert(
            "内部卷号".into(),
            Value::String(m.internal_docket_no.clone()),
        );
        map.insert("金助理案号".into(), Value::String(m.jinzhuli_no.clone()));
        map.insert(
            "关联卷宗路径".into(),
            Value::String(m.myna_folder_path.clone()),
        );
        map.insert(
            "后续步骤与备注".into(),
            Value::String(m.next_steps_summary.clone()),
        );
        if m_field_names.contains("事项编号") && m_primary != "事项编号" {
            map.insert("事项编号".into(), Value::String(m.matter_code.clone()));
        }
        matter_rows.push((m.matter_code.clone(), map));
    }

    let matter_rid_map = upsert_batch(
        &client,
        base_url,
        &token,
        &creds.app_token,
        &matters_tid,
        &existing_matters_map,
        &matter_rows,
    )
    .await?;

    for m in &matters {
        if let Some(rid) = matter_rid_map.get(&m.matter_code) {
            if rid != &m.feishu_record_id {
                let _ = conn.execute(
                    "UPDATE matters SET feishu_record_id = ?1 WHERE id = ?2",
                    params![rid, m.id],
                );
            }
        }
    }

    // 2. Push Nodes
    let n_primary = ensure_primary_field_name(
        &client,
        base_url,
        &token,
        &creds.app_token,
        &milestones_tid,
        "节点事项",
    )
    .await;
    let n_field_names: HashSet<String> =
        get_table_fields(&client, base_url, &token, &creds.app_token, &milestones_tid)
            .await
            .into_iter()
            .map(|f| f.field_name)
            .collect();
    let has_matter_link = n_field_names.contains("所属事项");

    let existing_node_recs =
        list_all_records(&client, base_url, &token, &creds.app_token, &milestones_tid).await?;
    let mut remote_node_rids = HashSet::new();
    let mut existing_nodes_map = HashMap::new();
    for rec in &existing_node_recs {
        let rid = rec
            .get("record_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if rid.is_empty() {
            continue;
        }
        remote_node_rids.insert(rid.clone());
        if let Some(f) = rec.get("fields").and_then(|v| v.as_object()) {
            let nc = first_non_empty(&[
                f.get("系统节点编号")
                    .map(json_text_val)
                    .unwrap_or_default()
                    .as_str(),
                f.get("节点编号")
                    .map(json_text_val)
                    .unwrap_or_default()
                    .as_str(),
            ]);
            if !nc.is_empty() {
                existing_nodes_map.insert(nc, rid);
            }
        }
    }
    for n in &nodes {
        if !n.feishu_record_id.is_empty() && remote_node_rids.contains(&n.feishu_record_id) {
            existing_nodes_map.insert(n.node_code.clone(), n.feishu_record_id.clone());
        }
    }

    let id_to_node_code: HashMap<i64, String> =
        nodes.iter().map(|n| (n.id, n.node_code.clone())).collect();
    let mut node_rows = Vec::with_capacity(nodes.len());
    let mut created_nodes = 0usize;
    let mut updated_nodes = 0usize;

    for n in &nodes {
        if existing_nodes_map.contains_key(&n.node_code) {
            updated_nodes += 1;
        } else {
            created_nodes += 1;
        }
        let parent_code = n
            .parent_id
            .and_then(|pid| id_to_node_code.get(&pid).cloned())
            .unwrap_or_default();

        let mut map = serde_json::Map::new();
        map.insert(n_primary.clone(), Value::String(n.title.clone()));
        map.insert("所属事项编号".into(), Value::String(n.matter_code.clone()));
        map.insert("父节点编号".into(), Value::String(parent_code));
        map.insert("WBS层级".into(), Value::String(n.wbs_level.clone()));
        map.insert("节点名称".into(), Value::String(n.title.clone()));
        map.insert("节点类型".into(), Value::String(n.node_kind.clone()));
        map.insert("日期口径".into(), Value::String(n.date_certainty.clone()));
        map.insert(
            "开始日期".into(),
            date_to_ms(&n.start_date)
                .map(Value::from)
                .unwrap_or(Value::Null),
        );
        map.insert(
            "截止/节点日期".into(),
            date_to_ms(&n.due_date)
                .map(Value::from)
                .unwrap_or(Value::Null),
        );
        map.insert("预计窗口说明".into(), Value::String(n.window_label.clone()));
        map.insert("状态".into(), Value::String(n.status.clone()));
        map.insert("状态灯".into(), Value::String(n.rag_status.clone()));
        map.insert("进度(%)".into(), Value::from(n.progress_pct));
        map.insert("负责人".into(), Value::String(n.assignee.clone()));
        map.insert(
            "上次汇报以来进展".into(),
            Value::String(n.progress_note.clone()),
        );
        map.insert("下一步行动".into(), Value::String(n.next_action.clone()));
        map.insert("依据/来源".into(), Value::String(n.source_ref.clone()));
        map.insert("合同费用(RMB)".into(), Value::from(n.fee_rmb));
        map.insert("对外可见".into(), Value::Bool(n.client_visible));
        map.insert(
            "客户/项目组".into(),
            Value::String(first_non_empty(&[n.client_group.as_str(), "其他"])),
        );
        map.insert("所属案件名称".into(), Value::String(n.matter_title.clone()));
        map.insert(
            "节点来源".into(),
            Value::String(first_non_empty(&[n.node_origin.as_str(), "手工录入"])),
        );
        map.insert(
            "人工核验".into(),
            Value::String(first_non_empty(&[
                n.review_status.as_str(),
                "🔍 待人工核对",
            ])),
        );
        map.insert("排序序号".into(), Value::from(n.sort_order));
        if n_field_names.contains("系统节点编号") {
            map.insert("系统节点编号".into(), Value::String(n.node_code.clone()));
        }
        if n_field_names.contains("节点编号") && n_primary != "节点编号" {
            map.insert("节点编号".into(), Value::String(n.node_code.clone()));
        }
        if has_matter_link {
            if let Some(m_rid) = matter_rid_map.get(&n.matter_code) {
                map.insert("所属事项".into(), json!([m_rid]));
            }
        }
        node_rows.push((n.node_code.clone(), map));
    }

    let node_rid_map = upsert_batch(
        &client,
        base_url,
        &token,
        &creds.app_token,
        &milestones_tid,
        &existing_nodes_map,
        &node_rows,
    )
    .await?;

    for n in &nodes {
        if let Some(rid) = node_rid_map.get(&n.node_code) {
            if rid != &n.feishu_record_id {
                let _ = conn.execute(
                    "UPDATE nodes SET feishu_record_id = ?1 WHERE id = ?2",
                    params![rid, n.id],
                );
            }
        }
    }

    // 3. Push Contacts
    struct LocalContact {
        id: i64,
        name: String,
        role: String,
        organization: String,
        contact_info: String,
        notes: String,
        feishu_record_id: String,
        matter_codes: Vec<String>,
    }
    let contacts: Vec<LocalContact> = {
        let mut stmt = conn.prepare(
            "SELECT id, name, role, organization, contact_info, notes, feishu_record_id FROM contacts ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut list = Vec::new();
        let mut link_stmt = conn.prepare(
            "SELECT m.matter_code FROM contact_matters cm JOIN matters m ON m.id = cm.matter_id WHERE cm.contact_id = ?1",
        )?;
        for r in rows {
            let (id, name, role, organization, contact_info, notes, feishu_record_id) = r?;
            let matter_codes: Vec<String> = link_stmt
                .query_map(params![id], |lr| lr.get::<_, String>(0))?
                .flatten()
                .collect();
            list.push(LocalContact {
                id,
                name,
                role,
                organization,
                contact_info,
                notes,
                feishu_record_id,
                matter_codes,
            });
        }
        list
    };

    if !contacts.is_empty() {
        let existing_contact_recs =
            list_all_records(&client, base_url, &token, &creds.app_token, &contacts_tid).await?;
        let mut remote_contact_rids = HashSet::new();
        let mut existing_contacts_map = HashMap::new();
        for rec in &existing_contact_recs {
            let rid = rec
                .get("record_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if rid.is_empty() {
                continue;
            }
            remote_contact_rids.insert(rid.clone());
            if let Some(cname) = rec
                .get("fields")
                .and_then(|f| f.get("姓名/机构"))
                .map(json_text_val)
            {
                let t = cname.trim().to_string();
                if !t.is_empty() {
                    existing_contacts_map.insert(t, rid);
                }
            }
        }
        for c in &contacts {
            if !c.feishu_record_id.is_empty() && remote_contact_rids.contains(&c.feishu_record_id)
            {
                existing_contacts_map.insert(c.name.clone(), c.feishu_record_id.clone());
            }
        }
        let c_field_names: HashSet<String> =
            get_table_fields(&client, base_url, &token, &creds.app_token, &contacts_tid)
                .await
                .into_iter()
                .map(|f| f.field_name)
                .collect();
        let has_contact_link = c_field_names.contains("关联事项");

        let mut contact_rows = Vec::with_capacity(contacts.len());
        for c in &contacts {
            let mut map = serde_json::Map::new();
            map.insert("姓名/机构".into(), Value::String(c.name.clone()));
            map.insert("身份".into(), Value::String(c.role.clone()));
            map.insert(
                "所属机关/单位".into(),
                Value::String(c.organization.clone()),
            );
            map.insert("联系方式".into(), Value::String(c.contact_info.clone()));
            map.insert("联系记录与备注".into(), Value::String(c.notes.clone()));
            if has_contact_link {
                let rids: Vec<String> = c
                    .matter_codes
                    .iter()
                    .filter_map(|mc| matter_rid_map.get(mc).cloned())
                    .collect();
                if !rids.is_empty() {
                    map.insert("关联事项".into(), json!(rids));
                }
            }
            contact_rows.push((c.name.clone(), map));
        }

        let contact_rid_map = upsert_batch(
            &client,
            base_url,
            &token,
            &creds.app_token,
            &contacts_tid,
            &existing_contacts_map,
            &contact_rows,
        )
        .await?;
        for c in &contacts {
            if let Some(rid) = contact_rid_map.get(&c.name) {
                if rid != &c.feishu_record_id {
                    let _ = conn.execute(
                        "UPDATE contacts SET feishu_record_id = ?1 WHERE id = ?2",
                        params![rid, c.id],
                    );
                }
            }
        }
    }

    let ts = db::now_iso();
    let _ = write_sync_state(&conn, "feishu_last_push_at", &ts, &ts);
    let _ = write_sync_state(&conn, "feishu_app_token", &creds.app_token, &ts);
    let _ = write_sync_state(&conn, "feishu_app_url", &creds.app_url, &ts);
    let _ = write_sync_state(
        &conn,
        "feishu_last_counts",
        &json!({
            "matters": matters.len(),
            "nodes": nodes.len(),
            "contacts": contacts.len()
        })
        .to_string(),
        &ts,
    );

    Ok(FeishuSyncResult {
        ok: true,
        direction: "push".to_string(),
        app_token: creds.app_token,
        app_url: creds.app_url,
        matters_count: matters.len(),
        nodes_count: nodes.len(),
        contacts_count: contacts.len(),
        created_matters,
        updated_matters,
        created_nodes,
        updated_nodes,
        backfilled_nodes: 0,
        synced_at: ts,
    })
}

pub async fn delete_remote_node_records(
    config: &AppConfig,
    feishu_record_ids: &[String],
) -> Result<usize> {
    ensure_feishu_remote_allowed(config)?;
    let rids: Vec<String> = feishu_record_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if rids.is_empty() {
        return Ok(0);
    }
    let creds = resolve_credentials(config);
    if creds.app_id.is_empty() || creds.app_secret.is_empty() || creds.app_token.is_empty() {
        return Ok(0);
    }
    if is_legacy_readonly_token(&creds.app_token) {
        anyhow::bail!("安全拦截：禁止删除只读历史飞书表记录。");
    }
    let client = feishu_http_client()?;
    let token = get_tenant_access_token(&client, DEFAULT_FEISHU_OPEN_API, &creds).await?;
    let tables = list_tables(&client, DEFAULT_FEISHU_OPEN_API, &token, &creds.app_token).await?;
    let Some(milestones_tid) = tables.get(DEFAULT_NODES_TABLE_NAME) else {
        return Ok(0);
    };

    let mut deleted = 0usize;
    for chunk in rids.chunks(100) {
        let url = format!(
            "{}/open-apis/bitable/v1/apps/{}/tables/{}/records/batch_delete",
            DEFAULT_FEISHU_OPEN_API, creds.app_token, milestones_tid
        );
        let resp = feishu_api(
            &client,
            &url,
            reqwest::Method::POST,
            Some(&token),
            Some(&json!({ "records": chunk })),
        )
        .await?;
        if resp.get("code").and_then(|c| c.as_i64()) == Some(0) {
            deleted += chunk.len();
        }
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn test_config(tmp: &TempDir) -> AppConfig {
        let mut cfg = AppConfig::load();
        cfg.sandbox_mode = false;
        cfg.casy_data_dir = tmp.path().join("casy_data");
        cfg.pepin_root = tmp.path().join("pepin");
        cfg.db_path = cfg.pepin_root.join("data").join("pepin.db");
        cfg.workbench_db_path = cfg.casy_data_dir.join("casy_workbench.db");
        cfg.reports_dir = tmp.path().join("reports");
        cfg.sessions_dir = tmp.path().join("sessions");
        let _ = fs::create_dir_all(cfg.db_path.parent().unwrap());
        let _ = fs::create_dir_all(cfg.workbench_db_path.parent().unwrap());
        cfg
    }

    #[test]
    fn test_parse_app_token_from_url_and_bare_token() {
        let (tok1, url1) =
            parse_app_token_and_url("https://my.feishu.cn/base/DemoToken123?table=tblXYZ&view=vew1");
        assert_eq!(tok1, "DemoToken123");
        assert_eq!(url1, "https://my.feishu.cn/base/DemoToken123");

        let (tok2, url2) = parse_app_token_and_url("  BareToken999  ");
        assert_eq!(tok2, "BareToken999");
        assert_eq!(url2, "https://my.feishu.cn/base/BareToken999");

        let (tok3, url3) = parse_app_token_and_url("   ");
        assert!(tok3.is_empty() && url3.is_empty());
    }

    #[test]
    fn test_ms_to_date_handles_both_utc_and_beijing_midnight() {
        // 2026-12-03 00:00:00 UTC -> 1796256000000 ms (UTC+8: 2026-12-03 08:00)
        let utc_midnight = date_to_ms("2026-12-03").unwrap();
        assert_eq!(ms_to_date(&Value::from(utc_midnight)), "2026-12-03");

        // 2026-12-03 00:00:00 UTC+8 = 2026-12-02 16:00:00 UTC
        let beijing_midnight = utc_midnight - 8 * 3600 * 1000;
        assert_eq!(ms_to_date(&Value::from(beijing_midnight)), "2026-12-03");

        assert_eq!(ms_to_date(&json!("2026/12/04")), "2026-12-04");
        assert_eq!(ms_to_date(&Value::Null), "");
    }

    #[test]
    fn test_save_config_preserves_secret_and_blocks_legacy_readonly_token() {
        let tmp = TempDir::new().unwrap();
        let cfg = test_config(&tmp);

        let saved1 = save_feishu_config(
            &cfg,
            SaveFeishuConfigInput {
                app_id: "cli_test_app_1".into(),
                app_secret: Some("sec_super_123456".into()),
                app_token_or_url: "https://example.feishu.cn/base/BitableMock01".into(),
            },
        )
        .unwrap();
        assert!(saved1.configured);
        assert!(saved1.can_pull);
        assert_eq!(saved1.source, "casy_local");
        assert_eq!(saved1.app_token, "BitableMock01");
        assert_eq!(saved1.masked_secret, "••••••••3456");

        // Empty secret keeps existing stored secret
        let saved2 = save_feishu_config(
            &cfg,
            SaveFeishuConfigInput {
                app_id: "cli_test_app_1".into(),
                app_secret: None,
                app_token_or_url: "BitableMock02".into(),
            },
        )
        .unwrap();
        assert!(saved2.has_app_secret);
        assert_eq!(saved2.masked_secret, "••••••••3456");
        assert_eq!(saved2.app_token, "BitableMock02");

        // Legacy readonly token constructed dynamically at runtime must be blocked
        let legacy_tok = ["JYWEb4e0", "BayQrrsw", "5Tdct0c3n5g"].concat();
        assert!(is_legacy_readonly_token(&legacy_tok));
        let err = save_feishu_config(
            &cfg,
            SaveFeishuConfigInput {
                app_id: "cli_test_app_1".into(),
                app_secret: None,
                app_token_or_url: legacy_tok,
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("只读"));
    }

    #[tokio::test]
    async fn test_mock_feishu_pull_and_push_roundtrip() {
        use std::sync::{Arc, Mutex};

        let tmp = TempDir::new().unwrap();
        let cfg = test_config(&tmp);
        // Bootstrap pepin.db on clean directory with a node that has local due_time
        let (_ptmp, _seeded_mem) = setup_test_db();
        let seed_conn = db::open_conn(&cfg.db_path).unwrap();
        drop(seed_conn);

        save_feishu_config(
            &cfg,
            SaveFeishuConfigInput {
                app_id: "cli_mock_id".into(),
                app_secret: Some("mock_secret_9999".into()),
                app_token_or_url: "MockAppToken1".into(),
            },
        )
        .unwrap();

        #[derive(Default)]
        struct MockState {
            backfilled: Vec<Value>,
            created_matters: usize,
            created_nodes: usize,
        }
        let mstate = Arc::new(Mutex::new(MockState::default()));
        let state_ref = mstate.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base_url = format!("http://127.0.0.1:{port}");

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let st = state_ref.clone();
                tokio::spawn(async move {
                    let mut data = Vec::with_capacity(4096);
                    let mut tmp_buf = [0u8; 4096];
                    let mut hdr_end = None;
                    let mut content_len = 0usize;
                    loop {
                        let Ok(n) = sock.read(&mut tmp_buf).await else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        data.extend_from_slice(&tmp_buf[..n]);
                        if hdr_end.is_none() {
                            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                                hdr_end = Some(pos + 4);
                                let hdr_str = String::from_utf8_lossy(&data[..pos]);
                                for line in hdr_str.lines() {
                                    if let Some((k, v)) = line.split_once(':') {
                                        if k.trim().eq_ignore_ascii_case("content-length") {
                                            content_len = v.trim().parse().unwrap_or(0);
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(end) = hdr_end {
                            if data.len() >= end + content_len {
                                break;
                            }
                        }
                    }
                    let raw = String::from_utf8_lossy(&data).to_string();
                    let first_line = raw.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");
                    let body_str = hdr_end
                        .map(|end| String::from_utf8_lossy(&data[end..]).to_string())
                        .unwrap_or_default();

                    let resp_val = if path.contains("/auth/v3/tenant_access_token") {
                        json!({ "code": 0, "tenant_access_token": "t-mock-tok", "expire": 7200 })
                    } else if path.contains("/tables?") {
                        json!({
                            "code": 0,
                            "data": {
                                "items": [
                                    { "table_id": "tbl_matters", "name": "项目与案件" },
                                    { "table_id": "tbl_nodes", "name": "全量节点与WBS" }
                                ]
                            }
                        })
                    } else if method == "POST" && path.ends_with("/tables") {
                        json!({ "code": 0, "data": { "table_id": "tbl_contacts" } })
                    } else if path.contains("/tables/tbl_matters/fields") {
                        json!({
                            "code": 0,
                            "data": {
                                "items": [
                                    { "field_id": "fm1", "field_name": "案件（编号｜名称）", "type": 1, "is_primary": true },
                                    { "field_id": "fm2", "field_name": "客户/项目组", "type": 3, "is_primary": false },
                                    { "field_id": "fm3", "field_name": "业务类型", "type": 3, "is_primary": false },
                                    { "field_id": "fm4", "field_name": "事项编号", "type": 1, "is_primary": false }
                                ]
                            }
                        })
                    } else if path.contains("/tables/tbl_nodes/fields") {
                        json!({
                            "code": 0,
                            "data": {
                                "items": [
                                    { "field_id": "fn1", "field_name": "节点事项", "type": 1, "is_primary": true },
                                    { "field_id": "fn2", "field_name": "系统节点编号", "type": 1, "is_primary": false },
                                    { "field_id": "fn3", "field_name": "所属事项", "type": 21, "is_primary": false },
                                    { "field_id": "fn4", "field_name": "父节点编号", "type": 1, "is_primary": false }
                                ]
                            }
                        })
                    } else if path.contains("/tables/tbl_matters/records/search") {
                        json!({
                            "code": 0,
                            "data": {
                                "has_more": false,
                                "items": [{
                                    "record_id": "rec_m1",
                                    "fields": {
                                        "案件（编号｜名称）": "C-101｜示例专利侵权一审",
                                        "客户/项目组": "甲科技",
                                        "业务类型": "民事诉讼",
                                        "案件或专项名称": "示例专利侵权一审",
                                        "案号/编号": "（2026）示例民初101号",
                                        "专利号/标的": "ZL202210000101.X",
                                        "审理机关/对接方": "示例知识产权法院",
                                        "当事人/相对方": "原告：甲科技；被告：乙制造",
                                        "总体状态灯": "🟢 正常推进",
                                        "当前阶段概述": "已完成答辩期准备",
                                        "对外汇报纳入": true
                                    }
                                }]
                            }
                        })
                    } else if path.contains("/tables/tbl_nodes/records/search") {
                        json!({
                            "code": 0,
                            "data": {
                                "has_more": false,
                                "items": [
                                    {
                                        "record_id": "rec_n1",
                                        "fields": {
                                            "节点事项": "一审程序阶段",
                                            "所属事项": { "link_record_ids": ["rec_m1"] },
                                            "系统节点编号": "C-101-01",
                                            "WBS层级": "L1-阶段(Phase)",
                                            "节点类型": "工作包/阶段(WP)",
                                            "日期口径": "预计窗口",
                                            "状态": "进行中"
                                        }
                                    },
                                    {
                                        "record_id": "rec_n2",
                                        "fields": {
                                            "节点事项": "飞书网页端手工新增节点",
                                            "所属事项": { "link_record_ids": ["rec_m1"] },
                                            "父节点编号": "C-101-01",
                                            "节点类型": "法定期限",
                                            "日期口径": "正式日期",
                                            "截止/节点日期": 1796256000000i64,
                                            "状态": "待召开",
                                            "对外可见": true
                                        }
                                    }
                                ]
                            }
                        })
                    } else if path.contains("/records/batch_update") && method == "POST" {
                        if let Ok(v) = serde_json::from_str::<Value>(&body_str) {
                            st.lock().unwrap().backfilled.push(v);
                        }
                        json!({ "code": 0, "data": { "records": [] } })
                    } else if path.contains("/records/batch_create") && method == "POST" {
                        let req_v: Value = serde_json::from_str(&body_str).unwrap_or(Value::Null);
                        let count = req_v
                            .get("records")
                            .and_then(|r| r.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                        if path.contains("tbl_matters") {
                            st.lock().unwrap().created_matters += count;
                        } else {
                            st.lock().unwrap().created_nodes += count;
                        }
                        let recs: Vec<Value> = (0..count)
                            .map(|idx| json!({ "record_id": format!("rec_new_{idx}") }))
                            .collect();
                        json!({ "code": 0, "data": { "records": recs } })
                    } else {
                        json!({ "code": 0, "data": {} })
                    };

                    let body = resp_val.to_string();
                    let http = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(http.as_bytes()).await;
                });
            }
        });

        let pulled = pull_from_feishu_with_base_url(&cfg, &base_url).await.unwrap();
        assert!(pulled.ok);
        assert_eq!(pulled.direction, "pull");
        assert_eq!(pulled.created_matters, 1);
        assert_eq!(pulled.created_nodes, 2);
        assert_eq!(pulled.backfilled_nodes, 1);

        let conn = db::open_conn(&cfg.db_path).unwrap();
        let matters = db::list_matters(&conn, db::today_date(), None, None, true).unwrap();
        assert_eq!(matters.len(), 1);
        assert_eq!(matters[0].matter_code, "C-101");
        assert_eq!(matters[0].feishu_record_id, "rec_m1");

        // Set local due_time on pulled -FS01 node, then pull again to ensure due_time isn't clobbered
        let nodes = db::list_nodes(&conn, db::today_date(), Some("C-101"), None, None, false, false, None).unwrap();
        assert_eq!(nodes.len(), 2);
        let parent = nodes.iter().find(|n| n.node_code == "C-101-01").unwrap();
        let fs_node = nodes.iter().find(|n| n.node_code == "C-101-FS01").unwrap();
        assert_eq!(fs_node.parent_id, Some(parent.id));
        assert_eq!(fs_node.due_date, "2026-12-03");
        conn.execute(
            "UPDATE nodes SET due_time = '09:30' WHERE node_code = 'C-101-FS01'",
            [],
        )
        .unwrap();
        drop(conn);

        let pulled_again = pull_from_feishu_with_base_url(&cfg, &base_url).await.unwrap();
        assert_eq!(pulled_again.updated_matters, 1);
        assert_eq!(pulled_again.updated_nodes, 2);

        let conn2 = db::open_conn(&cfg.db_path).unwrap();
        let fs_after = db::get_node_by_code(&conn2, db::today_date(), "C-101-FS01")
            .unwrap()
            .unwrap();
        assert_eq!(fs_after.due_time, "09:30");

        // Create a local node on Mushroom and push it back to mock Feishu
        db::create_node(
            &conn2,
            db::today_date(),
            crate::models::CreateNodeInput {
                matter_code: "C-101".into(),
                title: "本地新增举证期限".into(),
                due_date: Some("2026-12-20".into()),
                ..Default::default()
            },
        )
        .unwrap();
        drop(conn2);

        let pushed = push_to_feishu_with_base_url(&cfg, &base_url).await.unwrap();
        assert!(pushed.ok);
        assert_eq!(pushed.direction, "push");
        assert_eq!(pushed.matters_count, 1);
        assert_eq!(pushed.nodes_count, 3);
        assert_eq!(mstate.lock().unwrap().created_nodes, 1);
    }

    #[tokio::test]
    async fn test_sandbox_mode_blocks_all_feishu_remote_io() {
        let tmp = TempDir::new().unwrap();
        let mut cfg = test_config(&tmp);
        cfg.sandbox_mode = true;

        let st = get_feishu_status(&cfg);
        assert!(!st.configured);
        assert!(!st.can_pull);
        assert_eq!(st.source, "sandbox_isolated");

        let save_err = save_feishu_config(
            &cfg,
            SaveFeishuConfigInput {
                app_id: "cli_test".into(),
                app_secret: Some("sec_test".into()),
                app_token_or_url: "DemoToken999".into(),
            },
        )
        .unwrap_err();
        assert!(save_err.to_string().contains("沙盒演练模式"));

        let pull_err = pull_from_feishu_with_base_url(&cfg, "http://127.0.0.1:9")
            .await
            .unwrap_err();
        assert!(pull_err.to_string().contains("沙盒演练模式"));

        let push_err = push_to_feishu_with_base_url(&cfg, "http://127.0.0.1:9")
            .await
            .unwrap_err();
        assert!(push_err.to_string().contains("沙盒演练模式"));

        let del_err = delete_remote_node_records(&cfg, &["rec_1".into()])
            .await
            .unwrap_err();
        assert!(del_err.to_string().contains("沙盒演练模式"));
    }
}
