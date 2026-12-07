use crate::config::{
    AppConfig, FederationConfigStatus, FederationLoginInput, FederationServiceProbe,
    FederationTestResult,
};
use crate::db::{
    delete_nodes_local, is_wbs_l1, is_wbs_l2, list_matters, list_nodes, open_conn, today_date,
};
use anyhow::{anyhow, Result};
use chrono::Local;
use reqwest::{Client, Method, Response, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::process::Command;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EcosystemHealth {
    pub sqlite_ok: bool,
    pub maiia_ok: bool,
    pub myna_ok: bool,
    #[serde(default)]
    pub maiia_route: String,
    #[serde(default)]
    pub myna_route: String,
    pub mimo_configured: bool,
    pub feishu_configured: bool,
}

const ROUTE_CACHE_TTL: Duration = Duration::from_secs(45);
const REDIRECT_CACHE_TTL: Duration = Duration::from_secs(300);

fn route_cache() -> &'static RwLock<HashMap<String, (String, Instant)>> {
    static CACHE: OnceLock<RwLock<HashMap<String, (String, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn redirect_origin_cache() -> &'static RwLock<HashMap<String, (String, Instant)>> {
    static CACHE: OnceLock<RwLock<HashMap<String, (String, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

const BRIDGE_READY_TTL: Duration = Duration::from_secs(90);

fn bridge_ready_cache() -> &'static RwLock<Option<(String, bool, bool, Instant)>> {
    static CACHE: OnceLock<RwLock<Option<(String, bool, bool, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

pub fn invalidate_bridge_ready_cache() {
    if let Ok(mut g) = bridge_ready_cache().write() {
        *g = None;
    }
}

/// Fast bounded check (< 950ms cold, 0ms warm for 90s) determining whether Maiia & Myna bridges
/// are configured, online, and authenticated before exposing them as active Agent tools.
pub async fn check_external_bridges_ready(config: &AppConfig) -> (bool, bool) {
    if config.sandbox_mode {
        return (false, false);
    }
    let cache_key = format!(
        "{}|{}|{}|{}|{}",
        config.federation_mode,
        config.local_maiia_url,
        config.remote_maiia_url,
        config.local_myna_url,
        !config.federation_token.trim().is_empty() || !config.myna_api_token.trim().is_empty()
    );
    if let Ok(g) = bridge_ready_cache().read() {
        if let Some((ref k, maiia_ok, myna_ok, at)) = *g {
            if k == &cache_key && at.elapsed() < BRIDGE_READY_TTL {
                return (maiia_ok, myna_ok);
            }
        }
    }
    let res = tokio::time::timeout(Duration::from_millis(950), async {
        tokio::join!(probe_maiia(config), probe_myna(config))
    })
    .await;
    let (maiia_ok, myna_ok) = match res {
        Ok((m1, m2)) => (m1.ok, m2.ok),
        Err(_) => (false, false),
    };
    if let Ok(mut g) = bridge_ready_cache().write() {
        *g = Some((cache_key, maiia_ok, myna_ok, Instant::now()));
    }
    (maiia_ok, myna_ok)
}

fn get_cached_route(key: &str) -> Option<String> {
    let guard = route_cache().read().ok()?;
    let (route, at) = guard.get(key)?;
    if at.elapsed() < ROUTE_CACHE_TTL {
        Some(route.clone())
    } else {
        None
    }
}

fn set_cached_route(key: &str, route: &str) {
    if let Ok(mut guard) = route_cache().write() {
        guard.insert(key.to_string(), (route.to_string(), Instant::now()));
    }
}

fn clear_cached_route(key: &str) {
    if let Ok(mut guard) = route_cache().write() {
        guard.remove(key);
    }
}

fn get_cached_redirect_origin(base_url: &str) -> Option<String> {
    let key = base_url.trim_end_matches('/');
    let guard = redirect_origin_cache().read().ok()?;
    let (origin, at) = guard.get(key)?;
    if at.elapsed() < REDIRECT_CACHE_TTL {
        Some(origin.clone())
    } else {
        None
    }
}

fn set_cached_redirect_origin(base_url: &str, origin: &str) {
    let key = base_url.trim_end_matches('/');
    if let Ok(mut guard) = redirect_origin_cache().write() {
        guard.insert(key.to_string(), (origin.to_string(), Instant::now()));
    }
}

fn clear_cached_redirect_origin(base_url: &str) {
    let key = base_url.trim_end_matches('/');
    if let Ok(mut guard) = redirect_origin_cache().write() {
        guard.remove(key);
    }
}

fn url_origin(u: &Url) -> String {
    let host = u.host_str().unwrap_or_default();
    let formatted_host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    match u.port() {
        Some(p) => format!("{}://{formatted_host}:{p}", u.scheme()),
        None => format!("{}://{formatted_host}", u.scheme()),
    }
}

fn no_redirect_client(connect_timeout_ms: u64, total_timeout_secs: u64) -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(connect_timeout_ms))
        .timeout(Duration::from_secs(total_timeout_secs))
        .build()?)
}

pub async fn send_with_auth_and_302(
    base_url: &str,
    method: Method,
    path: &str,
    query: &[(String, String)],
    json_body: Option<&Value>,
    token: &str,
    maiia_tenant: Option<&str>,
    connect_timeout_ms: u64,
    total_timeout_secs: u64,
) -> Result<(String, Response)> {
    let client = no_redirect_client(connect_timeout_ms, total_timeout_secs)?;
    let clean_base = base_url.trim().trim_end_matches('/');
    let effective_base = get_cached_redirect_origin(clean_base).unwrap_or_else(|| clean_base.to_string());
    let mut target_url = Url::parse(&format!("{effective_base}{path}"))?;
    if !query.is_empty() {
        target_url.query_pairs_mut().extend_pairs(query.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }

    for _ in 0..4 {
        let mut req = client.request(method.clone(), target_url.clone());
        let clean_tok = token.trim();
        if !clean_tok.is_empty() {
            req = req
                .bearer_auth(clean_tok)
                .header("X-Casy-Token", clean_tok);
        }
        if let Some(tenant) = maiia_tenant.map(str::trim).filter(|s| !s.is_empty()) {
            req = req.header("X-Maiia-Tenant", tenant);
        }
        if let Some(body) = json_body {
            req = req.json(body);
        }

        let resp = req.send().await?;
        if matches!(resp.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) else {
                return Ok((url_origin(&target_url), resp));
            };
            let next_url = target_url.join(loc.trim())?;
            let next_origin = url_origin(&next_url);
            set_cached_redirect_origin(clean_base, &next_origin);
            target_url = next_url;
            continue;
        }
        return Ok((url_origin(&target_url), resp));
    }

    Err(anyhow!("重定向次数过多: {clean_base}{path}"))
}

fn build_service_candidates(config: &AppConfig, service: &str) -> (String, Vec<(&'static str, String, u64)>) {
    let (local_url, remote_url) = if service == "maiia" {
        (config.local_maiia_url.trim().trim_end_matches('/').to_string(), config.remote_maiia_url.trim().trim_end_matches('/').to_string())
    } else {
        (config.local_myna_url.trim().trim_end_matches('/').to_string(), config.remote_myna_url.trim().trim_end_matches('/').to_string())
    };
    let cache_key = format!("{service}|{local_url}|{remote_url}");
    let mut candidates: Vec<(&'static str, String, u64)> = Vec::new();
    match config.federation_mode.as_str() {
        "local" => {
            if !local_url.is_empty() {
                candidates.push(("local", local_url, 1500));
            }
        }
        "remote" => {
            if !remote_url.is_empty() {
                candidates.push(("remote", remote_url, 5500));
            }
        }
        _ => {
            let prefer_remote = get_cached_route(&cache_key).as_deref() == Some("remote") && !remote_url.is_empty();
            if prefer_remote {
                candidates.push(("remote", remote_url.clone(), 5500));
                if !local_url.is_empty() && local_url != remote_url {
                    candidates.push(("local", local_url, 900));
                }
            } else {
                if !local_url.is_empty() {
                    candidates.push(("local", local_url.clone(), 900));
                }
                if !remote_url.is_empty() && remote_url != local_url {
                    candidates.push(("remote", remote_url, 5500));
                }
            }
        }
    }
    (cache_key, candidates)
}

async fn request_federated_service(
    config: &AppConfig,
    service: &str,
    method: Method,
    path: &str,
    query: &[(String, String)],
    json_body: Option<&Value>,
    total_timeout_secs: u64,
) -> Result<(String, String, Response)> {
    let (cache_key, candidates) = build_service_candidates(config, service);
    if candidates.is_empty() {
        return Err(anyhow!("未配置 {service} 服务地址"));
    }

    let token = if service == "myna" {
        if !config.myna_api_token.trim().is_empty() {
            config.myna_api_token.as_str()
        } else {
            config.federation_token.as_str()
        }
    } else if !config.federation_token.trim().is_empty() {
        config.federation_token.as_str()
    } else {
        config.myna_api_token.as_str()
    };
    let maiia_tenant = if service == "maiia" {
        Some(config.maiia_tenant.as_str())
    } else {
        None
    };

    let mut last_err: Option<anyhow::Error> = None;
    for (route_name, base_url, connect_ms) in candidates {
        match send_with_auth_and_302(
            &base_url,
            method.clone(),
            path,
            query,
            json_body,
            token,
            maiia_tenant,
            connect_ms,
            total_timeout_secs,
        )
        .await
        {
            Ok((resolved_origin, resp)) => {
                set_cached_route(&cache_key, route_name);
                return Ok((route_name.to_string(), resolved_origin, resp));
            }
            Err(err) => {
                clear_cached_redirect_origin(&base_url);
                clear_cached_route(&cache_key);
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| anyhow!("{service} 服务暂不可达")))
}

async fn probe_maiia(config: &AppConfig) -> FederationServiceProbe {
    let started = Instant::now();
    let q = vec![
        ("limit".to_string(), "1".to_string()),
        ("only_unacked".to_string(), "0".to_string()),
        ("tenant".to_string(), config.maiia_tenant.clone()),
    ];
    match request_federated_service(config, "maiia", Method::GET, "/api/v1/casy/digest", &q, None, 5).await {
        Ok((route, resolved_url, resp)) => {
            let latency_ms = started.elapsed().as_millis() as u64;
            let status_code = resp.status().as_u16();
            let ok = resp.status().is_success();
            let body: Value = resp.json().await.unwrap_or(Value::Null);
            let principal = body["tenant"].as_str().unwrap_or("").to_string();
            let error = if ok {
                None
            } else {
                Some(format!("HTTP {status_code}: 请检查统一 Token 或登录凭证"))
            };
            FederationServiceProbe {
                ok,
                route,
                resolved_url,
                latency_ms,
                status_code,
                principal,
                error,
            }
        }
        Err(e) => FederationServiceProbe {
            ok: false,
            route: "offline".into(),
            resolved_url: String::new(),
            latency_ms: started.elapsed().as_millis() as u64,
            status_code: 0,
            principal: String::new(),
            error: Some(format!("连接失败: {e}")),
        },
    }
}

async fn probe_myna(config: &AppConfig) -> FederationServiceProbe {
    let started = Instant::now();
    match request_federated_service(config, "myna", Method::GET, "/api/auth/verify", &[], None, 5).await {
        Ok((route, resolved_url, resp)) => {
            if resp.status() == StatusCode::NOT_FOUND {
                if let Ok((r2, u2, resp2)) = request_federated_service(config, "myna", Method::GET, "/api/healthz", &[], None, 5).await {
                    let latency_ms = started.elapsed().as_millis() as u64;
                    let code = resp2.status().as_u16();
                    let ok = resp2.status().is_success();
                    return FederationServiceProbe {
                        ok,
                        route: r2,
                        resolved_url: u2,
                        latency_ms,
                        status_code: code,
                        principal: String::new(),
                        error: if ok { None } else { Some(format!("HTTP {code}")) },
                    };
                }
            }
            let latency_ms = started.elapsed().as_millis() as u64;
            let status_code = resp.status().as_u16();
            let ok = resp.status().is_success();
            let body: Value = resp.json().await.unwrap_or(Value::Null);
            let principal = body["principal"].as_str().unwrap_or("").to_string();
            let error = if ok {
                None
            } else {
                let detail = body["detail"].as_str().or_else(|| body["error"].as_str()).unwrap_or("请检查统一 Token 或登录状态");
                Some(format!("HTTP {status_code}: {detail}"))
            };
            FederationServiceProbe {
                ok,
                route,
                resolved_url,
                latency_ms,
                status_code,
                principal,
                error,
            }
        }
        Err(e) => FederationServiceProbe {
            ok: false,
            route: "offline".into(),
            resolved_url: String::new(),
            latency_ms: started.elapsed().as_millis() as u64,
            status_code: 0,
            principal: String::new(),
            error: Some(format!("连接失败: {e}")),
        },
    }
}

pub async fn test_federation_connection(config: &AppConfig) -> FederationTestResult {
    let (maiia, myna) = tokio::join!(probe_maiia(config), probe_myna(config));
    FederationTestResult { maiia, myna }
}

pub async fn federation_login_and_save(
    config: &AppConfig,
    input: FederationLoginInput,
) -> Result<FederationConfigStatus> {
    let passcode = input.passcode.trim();
    if passcode.is_empty() {
        return Err(anyhow!("请输入工作区密码"));
    }
    let tenant = {
        let t = input.tenant_id.trim();
        if t.is_empty() {
            config.maiia_tenant.clone()
        } else {
            t.to_string()
        }
    };
    let payload = json!({
        "tenant_id": tenant,
        "passcode": passcode,
    });

    let mut errors: Vec<String> = Vec::new();
    for service in ["maiia", "myna"] {
        match request_federated_service(
            config,
            service,
            Method::POST,
            "/api/auth/login",
            &[],
            Some(&payload),
            8,
        )
        .await
        {
            Ok((_route, _origin, resp)) => {
                let status = resp.status();
                let val: Value = resp.json().await.unwrap_or(Value::Null);
                if status.is_success() {
                    if let Some(tok) = val["session_token"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        let resolved_tenant = val["tenant_id"].as_str().unwrap_or(&tenant);
                        invalidate_bridge_ready_cache();
                        return crate::config::save_federation_login_token(config, resolved_tenant, tok);
                    }
                    errors.push(format!("{service} 登录未返回 session_token"));
                } else {
                    let msg = val["error"]
                        .as_str()
                        .or_else(|| val["detail"].as_str())
                        .unwrap_or("账号或密码错误");
                    return Err(anyhow!("{msg}"));
                }
            }
            Err(e) => {
                errors.push(format!("{service}: {e}"));
            }
        }
    }

    Err(anyhow!("无法连接 Maiia 或 Myna 登录服务：{}", errors.join("；")))
}

pub async fn check_health(config: &AppConfig) -> EcosystemHealth {
    let sqlite_ok = config.db_path.exists()
        && open_conn(&config.db_path)
            .and_then(|c| Ok(c.query_row("SELECT COUNT(*) FROM matters", [], |r| r.get::<_, i64>(0))?))
            .is_ok();

    if config.sandbox_mode {
        return EcosystemHealth {
            sqlite_ok,
            maiia_ok: false,
            myna_ok: false,
            maiia_route: "offline".into(),
            myna_route: "offline".into(),
            mimo_configured: config.is_ai_ready(),
            feishu_configured: false,
        };
    }

    let (maiia_probe, myna_probe) = tokio::join!(probe_maiia(config), probe_myna(config));

    EcosystemHealth {
        sqlite_ok,
        maiia_ok: maiia_probe.ok,
        myna_ok: myna_probe.ok,
        maiia_route: if maiia_probe.ok { maiia_probe.route } else { "offline".into() },
        myna_route: if myna_probe.ok { myna_probe.route } else { "offline".into() },
        mimo_configured: config.is_ai_ready(),
        feishu_configured: crate::feishu::get_feishu_status(config).configured,
    }
}

pub async fn maiia_digest(
    config: &AppConfig,
    limit: u32,
    only_unacked: bool,
) -> Result<Value> {
    if config.sandbox_mode {
        return Ok(json!({
            "online": false,
            "items": [],
            "error": "沙盒演练模式已屏蔽外部 Maiia 邮件服务，避免读取真实往来邮件"
        }));
    }
    let query = vec![
        ("limit".to_string(), limit.clamp(1, 100).to_string()),
        ("only_unacked".to_string(), if only_unacked { "1" } else { "0" }.to_string()),
        ("tenant".to_string(), config.maiia_tenant.clone()),
    ];
    match request_federated_service(config, "maiia", Method::GET, "/api/v1/casy/digest", &query, None, 8).await {
        Ok((route, _origin, resp)) => {
            let status = resp.status();
            let mut val: Value = resp.json().await.unwrap_or_else(|_| json!({ "items": [] }));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("online".into(), Value::Bool(status.is_success()));
                obj.insert("route".into(), Value::String(route));
            }
            Ok(val)
        }
        Err(e) => Ok(json!({
            "online": false,
            "items": [],
            "error": format!("Maiia 邮件服务暂未响应 ({e})")
        })),
    }
}

pub async fn maiia_search(config: &AppConfig, query: &str, limit: u32) -> Result<Value> {
    if config.sandbox_mode {
        return Ok(json!({
            "online": false,
            "items": [],
            "error": "沙盒演练模式已屏蔽外部 Maiia 邮件检索"
        }));
    }
    let params = vec![
        ("q".to_string(), query.to_string()),
        ("limit".to_string(), limit.clamp(1, 100).to_string()),
        ("tenant".to_string(), config.maiia_tenant.clone()),
    ];
    match request_federated_service(config, "maiia", Method::GET, "/api/v1/casy/search", &params, None, 8).await {
        Ok((route, _origin, resp)) => {
            let status = resp.status();
            let mut val: Value = resp.json().await.unwrap_or_else(|_| json!({ "items": [] }));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("online".into(), Value::Bool(status.is_success()));
                obj.insert("route".into(), Value::String(route));
            }
            Ok(val)
        }
        Err(e) => Ok(json!({
            "online": false,
            "items": [],
            "error": format!("Maiia 搜索暂不可用 ({e})")
        })),
    }
}

pub async fn maiia_read_email(config: &AppConfig, folder_path: &str) -> Result<Value> {
    if config.sandbox_mode {
        return Ok(json!({
            "online": false,
            "error": "沙盒演练模式已屏蔽外部邮件正文读取"
        }));
    }
    let params = vec![
        ("folder_path".to_string(), folder_path.to_string()),
        ("tenant".to_string(), config.maiia_tenant.clone()),
    ];
    match request_federated_service(config, "maiia", Method::GET, "/api/v1/casy/email", &params, None, 8).await {
        Ok((route, _origin, resp)) => {
            let status = resp.status();
            let mut val: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("online".into(), Value::Bool(status.is_success()));
                obj.insert("route".into(), Value::String(route));
            }
            Ok(val)
        }
        Err(e) => Ok(json!({
            "online": false,
            "error": format!("读取邮件正文失败 ({e})")
        })),
    }
}

pub async fn myna_search(config: &AppConfig, query: &str, limit: u32) -> Result<Value> {
    if config.sandbox_mode {
        return Ok(json!({
            "online": false,
            "hits": [],
            "error": "沙盒演练模式下仅检索沙盒内卷宗库，不访问外部 Myna 服务"
        }));
    }
    let body = json!({
        "query": query,
        "scope": "auto",
        "search_mode": "hybrid",
        "folder_prefix": "",
        "include_subfolders": true,
        "limit": limit.clamp(1, 50)
    });
    match request_federated_service(config, "myna", Method::POST, "/api/search/query", &[], Some(&body), 10).await {
        Ok((route, resolved_origin, resp)) => {
            let status = resp.status();
            let mut val: Value = resp.json().await.unwrap_or_else(|_| json!({ "hits": [] }));
            let web_url = if route == "remote" {
                resolved_origin
            } else {
                config.myna_web_url.clone()
            };
            if let Some(obj) = val.as_object_mut() {
                obj.insert("online".into(), Value::Bool(status.is_success()));
                obj.insert("route".into(), Value::String(route));
                obj.insert("webUrl".into(), Value::String(web_url));
            }
            Ok(val)
        }
        Err(e) => Ok(json!({
            "online": false,
            "hits": [],
            "error": format!("Myna 资料库暂未响应 ({e})")
        })),
    }
}

pub async fn run_feishu_sync_push(config: &AppConfig) -> Result<Value> {
    let res = crate::feishu::push_to_feishu(config).await?;
    Ok(serde_json::to_value(res)?)
}

pub async fn run_feishu_sync_pull(config: &AppConfig) -> Result<Value> {
    let res = crate::feishu::pull_from_feishu(config).await?;
    Ok(serde_json::to_value(res)?)
}

pub async fn delete_nodes_with_sync(config: &AppConfig, node_codes: &[String]) -> Result<Value> {
    if node_codes.is_empty() {
        return Ok(json!({ "deleted": [] }));
    }
    let conn = open_conn(&config.db_path)?;
    let deleted = delete_nodes_local(&conn, node_codes)?;
    let rids: Vec<String> = deleted
        .iter()
        .map(|d| d.1.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let disable_remote = config.sandbox_mode
        || matches!(
            std::env::var("CASY_DISABLE_FEISHU_REMOTE")
                .ok()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref(),
            Some("1" | "true" | "yes" | "on")
        );
    let synced_feishu = if rids.is_empty() || disable_remote {
        false
    } else {
        crate::feishu::delete_remote_node_records(config, &rids)
            .await
            .map(|cnt| cnt > 0)
            .unwrap_or(false)
    };
    Ok(json!({
        "ok": true,
        "syncedFeishu": synced_feishu,
        "deleted": deleted.into_iter().map(|d| d.0).collect::<Vec<_>>(),
    }))
}

fn xml_escape_cell(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch < ' ' && !matches!(ch, '\t' | '\n' | '\r') {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn col_letters(mut idx_1based: usize) -> String {
    let mut chars = Vec::new();
    while idx_1based > 0 {
        let rem = (idx_1based - 1) % 26;
        chars.push((b'A' + rem as u8) as char);
        idx_1based = (idx_1based - 1) / 26;
    }
    chars.into_iter().rev().collect()
}

fn build_worksheet_xml(headers: &[&str], rows: &[(u32, Vec<String>)], col_widths: &[f64]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews>
<cols>"#,
    );
    for (i, w) in col_widths.iter().enumerate() {
        let col_idx = i + 1;
        xml.push_str(&format!(
            r#"<col min="{col_idx}" max="{col_idx}" width="{w:.1}" customWidth="1"/>"#
        ));
    }
    xml.push_str("</cols><sheetData>");

    // Header row (style s="1")
    xml.push_str(r#"<row r="1" ht="24" customHeight="1">"#);
    for (c_idx, h) in headers.iter().enumerate() {
        let cell_ref = format!("{}1", col_letters(c_idx + 1));
        xml.push_str(&format!(
            r#"<c r="{cell_ref}" t="inlineStr" s="1"><is><t>{}</t></is></c>"#,
            xml_escape_cell(h)
        ));
    }
    xml.push_str("</row>");

    for (r_idx, (style_idx, vals)) in rows.iter().enumerate() {
        let row_num = r_idx + 2;
        xml.push_str(&format!(r#"<row r="{row_num}">"#));
        for (c_idx, val) in vals.iter().enumerate() {
            let cell_ref = format!("{}{}", col_letters(c_idx + 1), row_num);
            xml.push_str(&format!(
                r#"<c r="{cell_ref}" t="inlineStr" s="{style_idx}"><is><t>{}</t></is></c>"#,
                xml_escape_cell(val)
            ));
        }
        xml.push_str("</row>");
    }

    xml.push_str("</sheetData></worksheet>");
    xml
}

pub fn export_wbs_xlsx_pure_rust(
    config: &AppConfig,
    kind: &str,
    matter_code: Option<&str>,
) -> Result<(String, usize)> {
    let m_vec = matter_code
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| vec![s.to_string()]);
    export_wbs_xlsx_filtered_pure_rust(config, kind, m_vec.as_deref(), None)
}

pub fn export_wbs_xlsx_filtered_pure_rust(
    config: &AppConfig,
    kind: &str,
    matter_codes: Option<&[String]>,
    node_codes: Option<&[String]>,
) -> Result<(String, usize)> {
    fs::create_dir_all(&config.reports_dir)?;
    let conn = open_conn(&config.db_path)?;
    let today = today_date();

    let mc_set: Option<std::collections::HashSet<String>> = matter_codes
        .map(|slice| slice.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .filter(|s: &std::collections::HashSet<String>| !s.is_empty());
    let nc_set: Option<std::collections::HashSet<String>> = node_codes
        .map(|slice| slice.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .filter(|s: &std::collections::HashSet<String>| !s.is_empty());

    let matters = list_matters(&conn, today, None, None, false)?;
    let filtered_matters: Vec<_> = match &mc_set {
        Some(set) => matters.into_iter().filter(|m| set.contains(&m.matter_code)).collect(),
        None => matters,
    };

    let all_nodes: Vec<_> = list_nodes(&conn, today, None, None, None, false, false, None)?
        .into_iter()
        .filter(|n| mc_set.as_ref().map_or(true, |s| s.contains(&n.matter_code)))
        .filter(|n| nc_set.as_ref().map_or(true, |s| s.contains(&n.node_code)))
        .collect();
    // Order hierarchically: L1 / top-level first, followed by L2 children
    let mut children_map: std::collections::HashMap<i64, Vec<&crate::models::NodeItem>> =
        std::collections::HashMap::new();
    let mut top_nodes = Vec::new();
    for n in &all_nodes {
        if let Some(pid) = n.parent_id {
            if is_wbs_l2(&n.wbs_level, n.parent_id) {
                children_map.entry(pid).or_default().push(n);
                continue;
            }
        }
        top_nodes.push(n);
    }

    let mut node_rows: Vec<(u32, Vec<String>)> = Vec::with_capacity(all_nodes.len());
    let mut push_node_row = |n: &crate::models::NodeItem, indent: bool| {
        let l1 = is_wbs_l1(&n.wbs_level, &n.node_kind);
        let style = if l1 { 2 } else { 3 };
        let display_title = if indent {
            format!("  ↳ {}", n.title)
        } else {
            n.title.clone()
        };
        node_rows.push((
            style,
            vec![
                n.node_code.clone(),
                n.matter_code.clone(),
                n.wbs_level.clone(),
                n.node_kind.clone(),
                display_title,
                n.date_certainty.clone(),
                n.start_date.clone(),
                n.due_date.clone(),
                n.due_time.clone(),
                n.window_label.clone(),
                n.status.clone(),
                n.review_status.clone(),
                n.assignee.clone(),
                n.next_action.clone(),
                n.source_ref.clone(),
                if n.client_visible { "是".into() } else { "仅内部".into() },
            ],
        ));
    };

    for top in top_nodes {
        push_node_row(top, false);
        if let Some(kids) = children_map.get(&top.id) {
            for k in kids {
                push_node_row(k, true);
            }
        }
    }

    let matter_rows: Vec<(u32, Vec<String>)> = filtered_matters
        .iter()
        .map(|m| {
            (
                3,
                vec![
                    m.matter_code.clone(),
                    m.client_group.clone(),
                    m.case_type.clone(),
                    m.title.clone(),
                    m.docket_no.clone(),
                    m.patent_no.clone(),
                    m.forum.clone(),
                    m.parties.clone(),
                    m.health_status.clone(),
                    m.stage_summary.clone(),
                    m.lead_owners.clone(),
                ],
            )
        })
        .collect();

    let sheet1_xml = build_worksheet_xml(
        &[
            "节点编号",
            "所属案件",
            "WBS层级",
            "节点类型",
            "排期事项",
            "日期口径",
            "开始日期",
            "截止/排期日期",
            "时刻",
            "窗口说明",
            "当前状态",
            "核对状态",
            "负责人",
            "下一步行动",
            "依据/来源",
            "对外可见",
        ],
        &node_rows,
        &[14.0, 12.0, 14.0, 14.0, 34.0, 12.0, 13.0, 14.0, 9.0, 22.0, 12.0, 14.0, 12.0, 24.0, 22.0, 10.0],
    );

    let sheet2_xml = build_worksheet_xml(
        &[
            "事项编号",
            "客户分组",
            "业务类型",
            "案件名称",
            "案号/程序号",
            "专利号/标的",
            "审理机关",
            "当事人",
            "健康度",
            "当前阶段概述",
            "主办律师",
        ],
        &matter_rows,
        &[12.0, 14.0, 14.0, 32.0, 22.0, 18.0, 20.0, 26.0, 14.0, 38.0, 14.0],
    );

    let date_tag = Local::now().format("%Y-%m-%d").to_string();
    let scope_tag: String = match matter_codes {
        Some(list) if list.len() == 1 => list[0]
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' })
            .collect(),
        Some(list) if !list.is_empty() => format!("SELECTED-{}", list.len()),
        _ => "ALL".to_string(),
    };
    let kind_tag = if kind.trim().is_empty() { "wbs" } else { kind.trim() };
    let out_path = config
        .reports_dir
        .join(format!("casy-{kind_tag}-{scope_tag}-{date_tag}.xlsx"));

    let file = File::create(&out_path)?;
    let mut zip = ZipWriter::new(file);
    let opts = FileOptions::default().compression_method(CompressionMethod::Deflated);

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
<Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

    let workbook_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets>
<sheet name="WBS排期节点" sheetId="1" r:id="rId1"/>
<sheet name="案件全景台账" sheetId="2" r:id="rId2"/>
</sheets>
</workbook>"#;

    let workbook_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="3">
  <font><sz val="11"/><name val="PingFang SC"/><color rgb="FF262A33"/></font>
  <font><b/><sz val="11"/><name val="PingFang SC"/><color rgb="FFFFFFFF"/></font>
  <font><b/><sz val="11"/><name val="PingFang SC"/><color rgb="FF241E16"/></font>
</fonts>
<fills count="4">
  <fill><patternFill patternType="none"/></fill>
  <fill><patternFill patternType="gray125"/></fill>
  <fill><patternFill patternType="solid"><fgColor rgb="FF933C2E"/></patternFill></fill>
  <fill><patternFill patternType="solid"><fgColor rgb="FFF4E9DC"/></patternFill></fill>
</fills>
<borders count="2">
  <border><left/><right/><top/><bottom/><diagonal/></border>
  <border>
    <left style="thin"><color rgb="FFD9CFC0"/></left>
    <right style="thin"><color rgb="FFD9CFC0"/></right>
    <top style="thin"><color rgb="FFD9CFC0"/></top>
    <bottom style="thin"><color rgb="FFD9CFC0"/></bottom>
    <diagonal/>
  </border>
</borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="4">
  <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
  <xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
  <xf numFmtId="0" fontId="2" fillId="3" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
  <xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyFont="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
</cellXfs>
</styleSheet>"#;

    zip.start_file("[Content_Types].xml", opts)?;
    zip.write_all(content_types.as_bytes())?;
    zip.start_file("_rels/.rels", opts)?;
    zip.write_all(root_rels.as_bytes())?;
    zip.start_file("xl/workbook.xml", opts)?;
    zip.write_all(workbook_xml.as_bytes())?;
    zip.start_file("xl/_rels/workbook.xml.rels", opts)?;
    zip.write_all(workbook_rels.as_bytes())?;
    zip.start_file("xl/styles.xml", opts)?;
    zip.write_all(styles_xml.as_bytes())?;
    zip.start_file("xl/worksheets/sheet1.xml", opts)?;
    zip.write_all(sheet1_xml.as_bytes())?;
    zip.start_file("xl/worksheets/sheet2.xml", opts)?;
    zip.write_all(sheet2_xml.as_bytes())?;
    zip.finish()?;

    let bytes = fs::metadata(&out_path)?.len() as usize;
    Ok((out_path.to_string_lossy().to_string(), bytes))
}

pub async fn run_pepin_export(
    config: &AppConfig,
    kind: &str,
    matter_code: Option<&str>,
    format: Option<&str>,
) -> Result<Value> {
    let m_vec = matter_code
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| vec![s.to_string()]);
    run_pepin_export_filtered(config, kind, m_vec, None, format).await
}

pub async fn run_pepin_export_filtered(
    config: &AppConfig,
    kind: &str,
    matter_codes: Option<Vec<String>>,
    node_codes: Option<Vec<String>>,
    _format: Option<&str>,
) -> Result<Value> {
    let cfg = config.clone();
    let kind_owned = kind.to_string();
    let (path, bytes) = tokio::task::spawn_blocking(move || {
        export_wbs_xlsx_filtered_pure_rust(
            &cfg,
            &kind_owned,
            matter_codes.as_deref(),
            node_codes.as_deref(),
        )
    })
    .await??;

    Ok(json!({
        "ok": true,
        "kind": kind,
        "path": path,
        "bytes": bytes,
        "stdout": format!("已导出纯 Rust Excel 交付表：{} ({} KB)", path, (bytes / 1024).max(1)),
    }))
}

pub async fn open_path_in_macos(path: &str, reveal_in_finder: bool) -> Result<()> {
    let trimmed = path.trim();
    let is_web_url = !reveal_in_finder
        && (trimmed.starts_with("https://") || trimmed.starts_with("http://"));
    let p = Path::new(trimmed);
    if !is_web_url && !p.exists() {
        return Err(anyhow!("路径不存在: {path}"));
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        if reveal_in_finder {
            c.arg("-R");
        }
        c.arg(trimmed);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("explorer");
        if reveal_in_finder {
            c.arg(format!("/select,{trimmed}"));
        } else {
            c.arg(trimmed);
        }
        c
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut cmd = {
        let target = if reveal_in_finder {
            p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
        } else {
            path.to_string()
        };
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    let status = cmd.status().await?;
    if !status.success() {
        return Err(anyhow!("无法打开路径: {path}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use tempfile::TempDir;

    #[test]
    fn test_pure_rust_wbs_xlsx_export() {
        let (_ptmp, conn) = setup_test_db();
        conn.execute(
            "INSERT INTO matters (matter_code, client_group, case_type, title, docket_no, patent_no, forum, parties, health_status, stage_summary, archived, created_at, updated_at)
             VALUES ('T-101', '示例客户', '民事诉讼', '示例专利侵权案', '(2026)示例初1号', 'ZL202110000001.X', '示例法院', '甲诉乙', '🟢 正常推进', '等待开庭', 0, '2026-12-01', '2026-12-01')",
            [],
        )
        .unwrap();
        crate::db::create_node(
            &conn,
            today_date(),
            crate::models::CreateNodeInput {
                matter_code: "T-101".into(),
                title: "正式开庭审理".into(),
                node_kind: Some("开庭/口审".into()),
                due_date: Some("2026-12-20".into()),
                ..Default::default()
            },
        )
        .unwrap();
        drop(conn);

        let out_tmp = TempDir::new().unwrap();
        let mut cfg = AppConfig::load();
        cfg.db_path = _ptmp.path().to_path_buf();
        cfg.reports_dir = out_tmp.path().join("reports");

        let (xlsx_path, bytes) = export_wbs_xlsx_pure_rust(&cfg, "wbs", Some("T-101")).unwrap();
        assert!(bytes > 800);
        let f = File::open(&xlsx_path).unwrap();
        let mut zip = zip::ZipArchive::new(f).unwrap();
        assert!(zip.by_name("xl/worksheets/sheet1.xml").is_ok());
        assert!(zip.by_name("xl/worksheets/sheet2.xml").is_ok());
    }

    #[tokio::test]
    async fn test_302_redirect_preserves_post_body_and_auth_headers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_port = target_listener.local_addr().unwrap().port();
        let target_srv = tokio::spawn(async move {
            let (mut sock, _) = target_listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = json!({
                "ok": true,
                "saw_post": req_text.starts_with("POST /api/search/query"),
                "saw_bearer": req_text.to_ascii_lowercase().contains("authorization: bearer fed-token-999"),
                "saw_casy": req_text.to_ascii_lowercase().contains("x-casy-token: fed-token-999"),
                "saw_query": req_text.contains("\"query\":\"patent\""),
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let redir_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redir_port = redir_listener.local_addr().unwrap().port();
        let redir_srv = tokio::spawn(async move {
            let (mut sock, _) = redir_listener.accept().await.unwrap();
            let mut buf = vec![0u8; 2048];
            let _ = sock.read(&mut buf).await.unwrap();
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{target_port}/api/search/query\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let payload = json!({"query": "patent"});
        let (resolved_origin, resp) = send_with_auth_and_302(
            &format!("http://127.0.0.1:{redir_port}"),
            Method::POST,
            "/api/search/query",
            &[],
            Some(&payload),
            "fed-token-999",
            None,
            1500,
            5,
        )
        .await
        .unwrap();
        assert_eq!(resolved_origin, format!("http://127.0.0.1:{target_port}"));
        let val: Value = resp.json().await.unwrap();
        assert_eq!(val["saw_post"], Value::Bool(true));
        assert_eq!(val["saw_bearer"], Value::Bool(true));
        assert_eq!(val["saw_casy"], Value::Bool(true));
        assert_eq!(val["saw_query"], Value::Bool(true));

        let _ = tokio::join!(target_srv, redir_srv);
    }
}
