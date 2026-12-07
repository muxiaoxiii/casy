use crate::config::AppConfig;
use crate::db::{now_iso, open_conn};
use crate::dossier::{
    compute_sha256_bounded, list_roots, relink_dossier_root, upsert_dossier_entry_from_disk,
    DossierRoot, MatterMatcher,
};
use crate::workbench_db::open_workbench_conn;
use anyhow::{anyhow, Context, Result};
use reqwest::{Client, Method, StatusCode};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration as StdDuration, Instant};
use walkdir::WalkDir;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const BUNDLE_FILE_NAME: &str = "casy_sync_bundle.zip";
const BUNDLE_TMP_NAME: &str = "casy_sync_bundle.zip.tmp";
const MANIFEST_FILE_NAME: &str = "sync_manifest.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredWebDavConfig {
    #[serde(default)]
    endpoint: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    remote_dir: String,
    #[serde(default)]
    device_label: String,
    #[serde(default = "default_true")]
    auto_audit_cloud_roots: bool,
    #[serde(default)]
    last_push_at: String,
    #[serde(default)]
    last_pull_at: String,
    #[serde(default)]
    last_remote_manifest: Option<WebDavSyncManifest>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudRootManifestEntry {
    pub sync_key: String,
    pub label: String,
    pub cloud_provider: String,
    pub default_matter_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WebDavSyncManifest {
    pub bundle_version: u32,
    pub app_version: String,
    pub device_label: String,
    pub pushed_at: String,
    pub matters_count: i64,
    pub nodes_count: i64,
    pub dossier_count: i64,
    pub pepin_sha256: String,
    pub workbench_sha256: String,
    #[serde(default)]
    pub sessions_count: usize,
    #[serde(default)]
    pub cloud_roots: Vec<CloudRootManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WebDavConfigStatus {
    pub configured: bool,
    pub endpoint: String,
    pub username: String,
    pub has_password: bool,
    pub remote_dir: String,
    pub device_label: String,
    pub auto_audit_cloud_roots: bool,
    pub last_push_at: String,
    pub last_pull_at: String,
    pub last_remote_manifest: Option<WebDavSyncManifest>,
    pub local_root_mappings: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SaveWebDavConfigInput {
    pub endpoint: String,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub clear_password: Option<bool>,
    pub remote_dir: String,
    #[serde(default)]
    pub device_label: Option<String>,
    #[serde(default)]
    pub auto_audit_cloud_roots: Option<bool>,
    #[serde(default)]
    pub local_root_mappings: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavTestResult {
    pub ok: bool,
    pub status_code: u16,
    pub remote_url: String,
    pub has_existing_bundle: bool,
    pub remote_manifest: Option<WebDavSyncManifest>,
    pub latency_ms: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavSyncResult {
    pub direction: String,
    pub synced_at: String,
    pub bytes: usize,
    pub backup_dir: String,
    pub rebased_roots: usize,
    pub manifest: WebDavSyncManifest,
    pub cloud_audit: Option<CloudAuditSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DossierSyncChange {
    pub id: i64,
    pub root_id: i64,
    pub root_label: String,
    pub sync_key: String,
    pub rel_path: String,
    pub file_name: String,
    pub change_kind: String,
    pub matter_code: String,
    pub size_bytes: i64,
    pub old_sha256: String,
    pub new_sha256: String,
    pub detail: String,
    pub acknowledged: bool,
    pub detected_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudAuditSummary {
    pub audited_roots: usize,
    pub added_count: usize,
    pub modified_count: usize,
    pub pending_cloud_count: usize,
    pub missing_local_count: usize,
    pub unacknowledged_total: usize,
    pub audited_at: String,
}

fn webdav_config_path(config: &AppConfig) -> PathBuf {
    config.casy_data_dir.join("webdav_config.json")
}

fn local_mappings_path(config: &AppConfig) -> PathBuf {
    config.casy_data_dir.join("local_root_mappings.json")
}

fn read_stored_config(config: &AppConfig) -> StoredWebDavConfig {
    fs::read_to_string(webdav_config_path(config))
        .ok()
        .and_then(|s| serde_json::from_str::<StoredWebDavConfig>(&s).ok())
        .unwrap_or_default()
}

fn write_stored_config(config: &AppConfig, stored: &StoredWebDavConfig) -> Result<()> {
    fs::create_dir_all(&config.casy_data_dir)?;
    let path = webdav_config_path(config);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(stored)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn read_local_mappings(config: &AppConfig) -> HashMap<String, String> {
    fs::read_to_string(local_mappings_path(config))
        .ok()
        .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok())
        .unwrap_or_default()
}

fn write_local_mappings(config: &AppConfig, mappings: &HashMap<String, String>) -> Result<()> {
    fs::create_dir_all(&config.casy_data_dir)?;
    let cleaned: HashMap<String, String> = mappings
        .iter()
        .filter_map(|(k, v)| {
            let kt = k.trim();
            let vt = v.trim();
            if kt.is_empty() || vt.is_empty() {
                None
            } else {
                Some((kt.to_string(), vt.to_string()))
            }
        })
        .collect();
    let path = local_mappings_path(config);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&cleaned)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn default_device_label() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Casy-{}", std::env::consts::OS))
}

fn ensure_webdav_remote_allowed(config: &AppConfig) -> Result<()> {
    if config.sandbox_mode {
        anyhow::bail!("沙盒演练模式下已物理隔离远程 WebDAV 同步，请切回真实库后再推送或拉取");
    }
    Ok(())
}

fn normalize_remote_dir(raw: &str) -> String {
    let cleaned: Vec<&str> = raw
        .trim()
        .trim_matches('/')
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .collect();
    if cleaned.is_empty() {
        "CasySync".into()
    } else {
        cleaned.join("/")
    }
}

pub fn get_webdav_status(config: &AppConfig) -> WebDavConfigStatus {
    let stored = read_stored_config(config);
    let mappings = read_local_mappings(config);
    let remote_dir = normalize_remote_dir(&stored.remote_dir);
    let device_label = if stored.device_label.trim().is_empty() {
        default_device_label()
    } else {
        stored.device_label.clone()
    };
    WebDavConfigStatus {
        configured: !stored.endpoint.trim().is_empty() && !stored.username.trim().is_empty(),
        endpoint: stored.endpoint,
        username: stored.username,
        has_password: !stored.password.is_empty(),
        remote_dir,
        device_label,
        auto_audit_cloud_roots: stored.auto_audit_cloud_roots,
        last_push_at: stored.last_push_at,
        last_pull_at: stored.last_pull_at,
        last_remote_manifest: stored.last_remote_manifest,
        local_root_mappings: mappings,
    }
}

pub fn save_webdav_config(
    config: &AppConfig,
    input: SaveWebDavConfigInput,
) -> Result<WebDavConfigStatus> {
    let mut stored = read_stored_config(config);
    let endpoint = input.endpoint.trim().trim_end_matches('/').to_string();
    if !endpoint.is_empty()
        && !endpoint.starts_with("http://")
        && !endpoint.starts_with("https://")
    {
        anyhow::bail!("WebDAV 地址需以 http:// 或 https:// 开头");
    }
    stored.endpoint = endpoint;
    stored.username = input.username.trim().to_string();
    stored.remote_dir = normalize_remote_dir(&input.remote_dir);

    if input.clear_password.unwrap_or(false) {
        stored.password.clear();
    } else if let Some(pw) = input.password {
        if !pw.is_empty() {
            stored.password = pw;
        }
    }
    if let Some(dl) = input.device_label {
        stored.device_label = dl.trim().to_string();
    } else if stored.device_label.is_empty() {
        stored.device_label = default_device_label();
    }
    if let Some(auto) = input.auto_audit_cloud_roots {
        stored.auto_audit_cloud_roots = auto;
    }

    write_stored_config(config, &stored)?;
    if let Some(mappings) = input.local_root_mappings {
        write_local_mappings(config, &mappings)?;
    }
    Ok(get_webdav_status(config))
}

struct WebDavClient {
    http: Client,
    endpoint: String,
    username: String,
    password: String,
    remote_dir: String,
}

impl WebDavClient {
    fn from_config(config: &AppConfig) -> Result<Self> {
        let stored = read_stored_config(config);
        let endpoint = stored.endpoint.trim().trim_end_matches('/').to_string();
        if endpoint.is_empty() {
            anyhow::bail!("尚未配置 WebDAV 服务地址");
        }
        if stored.username.trim().is_empty() {
            anyhow::bail!("尚未填写 WebDAV 用户名 / 账号");
        }
        let http = Client::builder()
            .timeout(StdDuration::from_secs(60))
            .build()?;
        Ok(Self {
            http,
            endpoint,
            username: stored.username,
            password: stored.password,
            remote_dir: normalize_remote_dir(&stored.remote_dir),
        })
    }

    fn url_for_segments(&self, extra_segments: &[&str]) -> Result<String> {
        let mut parsed = url::Url::parse(&self.endpoint)
            .with_context(|| format!("WebDAV URL 格式无效: {}", self.endpoint))?;
        {
            let mut segs = parsed
                .path_segments_mut()
                .map_err(|_| anyhow!("WebDAV URL 不支持路径拼接"))?;
            segs.pop_if_empty();
            for part in self.remote_dir.split('/').filter(|s| !s.is_empty()) {
                segs.push(part);
            }
            for extra in extra_segments {
                if !extra.trim().is_empty() {
                    segs.push(extra.trim());
                }
            }
        }
        Ok(parsed.to_string())
    }

    fn collection_url(&self) -> Result<String> {
        let mut u = self.url_for_segments(&[])?;
        if !u.ends_with('/') {
            u.push('/');
        }
        Ok(u)
    }

    async fn ensure_remote_dir(&self) -> Result<()> {
        let mkcol = Method::from_bytes(b"MKCOL")?;
        let parts: Vec<&str> = self
            .remote_dir
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        let mut base = url::Url::parse(&self.endpoint)?;
        for part in parts {
            {
                let mut segs = base
                    .path_segments_mut()
                    .map_err(|_| anyhow!("WebDAV URL 不支持路径拼接"))?;
                segs.pop_if_empty();
                segs.push(part);
            }
            let target = format!("{}/", base.as_str().trim_end_matches('/'));
            let resp = self
                .http
                .request(mkcol.clone(), &target)
                .basic_auth(&self.username, Some(&self.password))
                .send()
                .await
                .with_context(|| format!("MKCOL 创建远程目录失败: {target}"))?;
            let code = resp.status();
            // 405/301/302 indicate the collection already exists per RFC 4918
            if !(code.is_success()
                || code == StatusCode::METHOD_NOT_ALLOWED
                || code.is_redirection())
            {
                anyhow::bail!("创建远程目录 {target} 失败 (HTTP {code})");
            }
        }
        Ok(())
    }

    async fn propfind_collection(&self) -> Result<(u16, String)> {
        let propfind = Method::from_bytes(b"PROPFIND")?;
        let target = self.collection_url()?;
        let body = r#"<?xml version="1.0" encoding="utf-8" ?>
<D:propfind xmlns:D="DAV:">
  <D:prop>
    <D:resourcetype/>
    <D:getcontentlength/>
    <D:getlastmodified/>
  </D:prop>
</D:propfind>"#;
        let resp = self
            .http
            .request(propfind, &target)
            .basic_auth(&self.username, Some(&self.password))
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(body)
            .send()
            .await
            .with_context(|| format!("WebDAV PROPFIND 请求失败: {target}"))?;
        let code = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        Ok((code, text))
    }

    async fn put_bytes(&self, filename: &str, data: Vec<u8>) -> Result<()> {
        let target = self.url_for_segments(&[filename])?;
        let resp = self
            .http
            .put(&target)
            .basic_auth(&self.username, Some(&self.password))
            .header("Content-Type", "application/octet-stream")
            .body(data)
            .send()
            .await
            .with_context(|| format!("WebDAV 上传失败: {target}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            anyhow::bail!("上传 {filename} 失败 (HTTP {status}): {}", err_body.trim());
        }
        Ok(())
    }

    async fn atomic_put_bundle(&self, filename: &str, tmp_name: &str, data: Vec<u8>) -> Result<()> {
        self.put_bytes(tmp_name, data.clone()).await?;
        let src_url = self.url_for_segments(&[tmp_name])?;
        let dst_url = self.url_for_segments(&[filename])?;
        let mv = Method::from_bytes(b"MOVE")?;
        let move_resp = self
            .http
            .request(mv, &src_url)
            .basic_auth(&self.username, Some(&self.password))
            .header("Destination", &dst_url)
            .header("Overwrite", "T")
            .send()
            .await;

        let move_ok = matches!(&move_resp, Ok(r) if r.status().is_success());
        if move_ok {
            return Ok(());
        }

        // Fallback if server disallows MOVE (e.g. minimal WebDAV/proxy): direct PUT + cleanup
        self.put_bytes(filename, data).await?;
        let _ = self
            .http
            .delete(&src_url)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await;
        Ok(())
    }

    async fn get_bytes(&self, filename: &str) -> Result<Option<Vec<u8>>> {
        let target = self.url_for_segments(&[filename])?;
        let resp = self
            .http
            .get(&target)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await
            .with_context(|| format!("WebDAV 下载失败: {target}"))?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            anyhow::bail!("下载 {filename} 失败 (HTTP {})", resp.status());
        }
        let bytes = resp.bytes().await?.to_vec();
        Ok(Some(bytes))
    }
}

pub async fn webdav_test_connection(config: &AppConfig) -> Result<WebDavTestResult> {
    ensure_webdav_remote_allowed(config)?;
    let client = WebDavClient::from_config(config)?;
    let t0 = Instant::now();
    let target_url = client.collection_url()?;
    client.ensure_remote_dir().await?;
    let (status_code, prop_body) = client.propfind_collection().await?;
    let ok = (200..300).contains(&status_code) || status_code == 207;
    if !ok {
        anyhow::bail!("WebDAV 目录探测返回异常状态码 HTTP {status_code}");
    }
    let has_bundle_in_listing = prop_body.contains(BUNDLE_FILE_NAME);
    let remote_manifest = client
        .get_bytes(MANIFEST_FILE_NAME)
        .await?
        .and_then(|raw| serde_json::from_slice::<WebDavSyncManifest>(&raw).ok());
    let has_existing_bundle = has_bundle_in_listing || remote_manifest.is_some();
    let latency_ms = t0.elapsed().as_millis() as u64;
    Ok(WebDavTestResult {
        ok: true,
        status_code,
        remote_url: target_url,
        has_existing_bundle,
        remote_manifest,
        latency_ms,
        message: if has_existing_bundle {
            "连接正常 · 云端已存在同步数据包".into()
        } else {
            "连接正常 · 远端同步目录就绪（尚未推送过数据包）".into()
        },
    })
}

fn vacuum_into_snapshot(conn: &Connection, dest: &Path) -> Result<()> {
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    let escaped = dest.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))?;
    Ok(())
}

fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

fn sqlite_integrity_ok(path: &Path) -> Result<()> {
    let conn = Connection::open(path)?;
    let res: String = conn.query_row("PRAGMA integrity_check;", [], |r| r.get(0))?;
    if !res.eq_ignore_ascii_case("ok") {
        anyhow::bail!("SQLite 完整性校验失败 ({}): {res}", path.display());
    }
    Ok(())
}

fn remove_wal_sidecars(db_path: &Path) {
    let base = db_path.to_string_lossy();
    let _ = fs::remove_file(format!("{base}-wal"));
    let _ = fs::remove_file(format!("{base}-shm"));
}

fn build_sync_bundle_bytes(
    config: &AppConfig,
    device_label: &str,
) -> Result<(Vec<u8>, WebDavSyncManifest)> {
    let tmp = tempfile::tempdir()?;
    let pepin_snap = tmp.path().join("pepin.db");
    let wb_snap = tmp.path().join("casy_workbench.db");

    let (matters_count, nodes_count) = {
        let pepin = open_conn(&config.db_path)?;
        let mc: i64 = pepin
            .query_row("SELECT COUNT(*) FROM matters", [], |r| r.get(0))
            .unwrap_or(0);
        let nc: i64 = pepin
            .query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))
            .unwrap_or(0);
        vacuum_into_snapshot(&pepin, &pepin_snap)?;
        (mc, nc)
    };

    let (dossier_count, cloud_roots) = {
        let wb = open_workbench_conn(&config.workbench_db_path)?;
        let dc: i64 = wb
            .query_row("SELECT COUNT(*) FROM dossier_entries", [], |r| r.get(0))
            .unwrap_or(0);
        let roots = list_roots(&wb)?
            .into_iter()
            .filter(|r| !r.sync_key.trim().is_empty() || !r.cloud_provider.trim().is_empty())
            .map(|r| CloudRootManifestEntry {
                sync_key: if r.sync_key.trim().is_empty() {
                    r.label.clone()
                } else {
                    r.sync_key
                },
                label: r.label,
                cloud_provider: r.cloud_provider,
                default_matter_code: r.default_matter_code,
            })
            .collect::<Vec<_>>();
        vacuum_into_snapshot(&wb, &wb_snap)?;
        (dc, roots)
    };

    sqlite_integrity_ok(&pepin_snap)?;
    sqlite_integrity_ok(&wb_snap)?;

    // Collect up to 30 most recent AI conversation files + diagnostic log for cross-device debugging
    let mut session_entries: Vec<(String, PathBuf, std::time::SystemTime)> = Vec::new();
    if config.sessions_dir.is_dir() {
        if let Ok(rd) = fs::read_dir(&config.sessions_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if !p.is_file() {
                    continue;
                }
                let fname = ent.file_name().to_string_lossy().to_string();
                if fname == "index.json" || fname.ends_with(".jsonl") {
                    let mtime = ent
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    session_entries.push((fname, p, mtime));
                }
            }
        }
    }
    session_entries.sort_by(|a, b| {
        if a.0 == "index.json" {
            std::cmp::Ordering::Less
        } else if b.0 == "index.json" {
            std::cmp::Ordering::Greater
        } else {
            b.2.cmp(&a.2)
        }
    });
    session_entries.truncate(31);
    let sessions_count = session_entries
        .iter()
        .filter(|(n, _, _)| n.ends_with(".jsonl"))
        .count();

    let manifest = WebDavSyncManifest {
        bundle_version: 2,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        device_label: device_label.to_string(),
        pushed_at: now_iso(),
        matters_count,
        nodes_count,
        dossier_count,
        pepin_sha256: sha256_file_hex(&pepin_snap)?,
        workbench_sha256: sha256_file_hex(&wb_snap)?,
        sessions_count,
        cloud_roots,
    };

    let manifest_json = serde_json::to_vec_pretty(&manifest)?;
    let zip_path = tmp.path().join(BUNDLE_FILE_NAME);
    {
        let f = File::create(&zip_path)?;
        let mut zw = ZipWriter::new(f);
        let opts = FileOptions::default().compression_method(CompressionMethod::Deflated);

        zw.start_file("pepin.db", opts)?;
        io::copy(&mut File::open(&pepin_snap)?, &mut zw)?;

        zw.start_file("casy_workbench.db", opts)?;
        io::copy(&mut File::open(&wb_snap)?, &mut zw)?;

        for (fname, path, _) in &session_entries {
            if let Ok(mut sf) = File::open(path) {
                zw.start_file(format!("sessions/{fname}"), opts)?;
                io::copy(&mut sf, &mut zw)?;
            }
        }

        let agent_log_path = config.casy_data_dir.join("logs/agent_runs.jsonl");
        if agent_log_path.is_file() {
            if let Ok(mut lf) = File::open(&agent_log_path) {
                zw.start_file("logs/agent_runs.jsonl", opts)?;
                io::copy(&mut lf, &mut zw)?;
            }
        }

        zw.start_file(MANIFEST_FILE_NAME, opts)?;
        zw.write_all(&manifest_json)?;

        zw.finish()?;
    }

    let bytes = fs::read(&zip_path)?;
    Ok((bytes, manifest))
}

pub async fn webdav_sync_push(config: &AppConfig) -> Result<WebDavSyncResult> {
    ensure_webdav_remote_allowed(config)?;
    let client = WebDavClient::from_config(config)?;
    let mut stored = read_stored_config(config);
    let device_label = if stored.device_label.trim().is_empty() {
        default_device_label()
    } else {
        stored.device_label.clone()
    };

    let cfg_clone = config.clone();
    let dl_clone = device_label.clone();
    let (bundle_bytes, manifest) = tokio::task::spawn_blocking(move || {
        build_sync_bundle_bytes(&cfg_clone, &dl_clone)
    })
    .await
    .map_err(|e| anyhow!("{e}"))??;

    client.ensure_remote_dir().await?;
    let total_bytes = bundle_bytes.len();
    client
        .atomic_put_bundle(BUNDLE_FILE_NAME, BUNDLE_TMP_NAME, bundle_bytes)
        .await?;
    client
        .put_bytes(MANIFEST_FILE_NAME, serde_json::to_vec_pretty(&manifest)?)
        .await?;

    let synced_at = now_iso();
    stored.last_push_at = synced_at.clone();
    stored.last_remote_manifest = Some(manifest.clone());
    let _ = write_stored_config(config, &stored);

    Ok(WebDavSyncResult {
        direction: "push".into(),
        synced_at,
        bytes: total_bytes,
        backup_dir: String::new(),
        rebased_roots: 0,
        manifest,
        cloud_audit: None,
    })
}

fn install_pulled_bundle(
    config: &AppConfig,
    zip_bytes: &[u8],
    remote_manifest: Option<WebDavSyncManifest>,
) -> Result<(String, usize, WebDavSyncManifest, Option<CloudAuditSummary>)> {
    let tmp = tempfile::tempdir()?;
    let zip_path = tmp.path().join(BUNDLE_FILE_NAME);
    fs::write(&zip_path, zip_bytes)?;

    let extracted_pepin = tmp.path().join("pepin.db");
    let extracted_wb = tmp.path().join("casy_workbench.db");
    let extracted_sessions_dir = tmp.path().join("sessions");
    let extracted_agent_log = tmp.path().join("remote_agent_runs.jsonl");
    let mut embedded_manifest: Option<WebDavSyncManifest> = None;

    {
        let mut archive = ZipArchive::new(File::open(&zip_path)?)
            .context("云端同步包格式无效，无法解析 ZIP")?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name().to_string();
            if name == "pepin.db" {
                let mut out = File::create(&extracted_pepin)?;
                io::copy(&mut entry, &mut out)?;
            } else if name == "casy_workbench.db" {
                let mut out = File::create(&extracted_wb)?;
                io::copy(&mut entry, &mut out)?;
            } else if name == MANIFEST_FILE_NAME {
                let mut buf = Vec::new();
                entry.read_to_end(&mut buf)?;
                embedded_manifest = serde_json::from_slice::<WebDavSyncManifest>(&buf).ok();
            } else if let Some(rel) = name.strip_prefix("sessions/") {
                if !rel.is_empty()
                    && !rel.contains('/')
                    && !rel.contains('\\')
                    && !rel.contains("..")
                    && (rel == "index.json" || rel.ends_with(".jsonl"))
                {
                    let _ = fs::create_dir_all(&extracted_sessions_dir);
                    if let Ok(mut out) = File::create(extracted_sessions_dir.join(rel)) {
                        let _ = io::copy(&mut entry, &mut out);
                    }
                }
            } else if name == "logs/agent_runs.jsonl" {
                if let Ok(mut out) = File::create(&extracted_agent_log) {
                    let _ = io::copy(&mut entry, &mut out);
                }
            }
        }
    }

    if !extracted_pepin.exists() || !extracted_wb.exists() {
        anyhow::bail!("云端同步包缺少 pepin.db 或 casy_workbench.db，已取消覆盖本地库");
    }

    sqlite_integrity_ok(&extracted_pepin)?;
    sqlite_integrity_ok(&extracted_wb)?;

    let manifest = embedded_manifest
        .or(remote_manifest)
        .unwrap_or_default();

    if !manifest.pepin_sha256.is_empty() {
        let actual = sha256_file_hex(&extracted_pepin)?;
        if actual != manifest.pepin_sha256 {
            anyhow::bail!("pepin.db 校验和不匹配，已中止替换以保护本地数据");
        }
    }
    if !manifest.workbench_sha256.is_empty() {
        let actual = sha256_file_hex(&extracted_wb)?;
        if actual != manifest.workbench_sha256 {
            anyhow::bail!("casy_workbench.db 校验和不匹配，已中止替换以保护本地数据");
        }
    }

    // Back up local databases before swapping
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let backup_dir = config
        .casy_data_dir
        .join("backups")
        .join(format!("pre-pull-{ts}"));
    fs::create_dir_all(&backup_dir)?;
    if config.db_path.exists() {
        let _ = fs::copy(&config.db_path, backup_dir.join("pepin.db"));
    }
    if config.workbench_db_path.exists() {
        let _ = fs::copy(&config.workbench_db_path, backup_dir.join("casy_workbench.db"));
    }

    if let Some(p) = config.db_path.parent() {
        fs::create_dir_all(p)?;
    }
    if let Some(p) = config.workbench_db_path.parent() {
        fs::create_dir_all(p)?;
    }
    remove_wal_sidecars(&config.db_path);
    remove_wal_sidecars(&config.workbench_db_path);
    fs::copy(&extracted_pepin, &config.db_path)?;
    fs::copy(&extracted_wb, &config.workbench_db_path)?;

    // Merge remote AI sessions & diagnostic logs non-destructively (never deleting local-only sessions)
    if extracted_sessions_dir.is_dir() {
        let _ = fs::create_dir_all(&config.sessions_dir);
        if let Ok(rd) = fs::read_dir(&extracted_sessions_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                    if let Some(fname) = p.file_name() {
                        let dest = config.sessions_dir.join(fname);
                        let remote_len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        let local_len = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                        if !dest.exists() || remote_len >= local_len {
                            let _ = fs::copy(&p, &dest);
                        }
                    }
                }
            }
        }
        let remote_metas: Vec<crate::agent::sessions::AgentSessionMeta> =
            fs::read_to_string(extracted_sessions_dir.join("index.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
        let _ = crate::agent::sessions::merge_remote_session_index(&config.sessions_dir, &remote_metas);
    }
    if extracted_agent_log.is_file() {
        let logs_dir = config.casy_data_dir.join("logs");
        let _ = fs::create_dir_all(&logs_dir);
        let _ = fs::copy(&extracted_agent_log, logs_dir.join("remote_agent_runs.jsonl"));
    }

    // Rebase mapped cloud dossier roots according to local_root_mappings.json
    let mappings = read_local_mappings(config);
    let mut rebased_roots = 0usize;
    {
        let wb = open_workbench_conn(&config.workbench_db_path)?;
        let roots = list_roots(&wb)?;
        for root in roots {
            let key = root.sync_key.trim();
            if key.is_empty() {
                continue;
            }
            if let Some(local_path) = mappings.get(key) {
                let clean_local = local_path.trim().trim_end_matches(['/', '\\']);
                let clean_cur = root.root_path.trim().trim_end_matches(['/', '\\']);
                if !clean_local.is_empty()
                    && clean_local != clean_cur
                    && Path::new(clean_local).is_dir()
                {
                    if relink_dossier_root(&wb, root.id, clean_local).is_ok() {
                        rebased_roots += 1;
                    }
                }
            }
        }
    }

    let stored = read_stored_config(config);
    let audit = if stored.auto_audit_cloud_roots {
        audit_cloud_dossier_sync(config, None).ok()
    } else {
        None
    };

    Ok((
        backup_dir.to_string_lossy().to_string(),
        rebased_roots,
        manifest,
        audit,
    ))
}

pub async fn webdav_sync_pull(config: &AppConfig) -> Result<WebDavSyncResult> {
    ensure_webdav_remote_allowed(config)?;
    let client = WebDavClient::from_config(config)?;
    let zip_bytes = client
        .get_bytes(BUNDLE_FILE_NAME)
        .await?
        .ok_or_else(|| anyhow!("云端目录尚未发现同步包 ({BUNDLE_FILE_NAME})，请先在源设备执行一次 Push"))?;
    let total_bytes = zip_bytes.len();
    let remote_manifest = client
        .get_bytes(MANIFEST_FILE_NAME)
        .await
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice::<WebDavSyncManifest>(&b).ok());

    let cfg_clone = config.clone();
    let (backup_dir, rebased_roots, manifest, cloud_audit) =
        tokio::task::spawn_blocking(move || {
            install_pulled_bundle(&cfg_clone, &zip_bytes, remote_manifest)
        })
        .await
        .map_err(|e| anyhow!("{e}"))??;

    let synced_at = now_iso();
    let mut stored = read_stored_config(config);
    stored.last_pull_at = synced_at.clone();
    stored.last_remote_manifest = Some(manifest.clone());
    let _ = write_stored_config(config, &stored);

    Ok(WebDavSyncResult {
        direction: "pull".into(),
        synced_at,
        bytes: total_bytes,
        backup_dir,
        rebased_roots,
        manifest,
        cloud_audit,
    })
}

pub fn configure_cloud_root(
    config: &AppConfig,
    root_id: i64,
    sync_key: &str,
    cloud_provider: &str,
    local_path_override: Option<&str>,
) -> Result<DossierRoot> {
    let wb = open_workbench_conn(&config.workbench_db_path)?;
    let clean_key = sync_key.trim().to_string();
    let clean_provider = cloud_provider.trim().to_string();

    let updated = wb.execute(
        "UPDATE dossier_roots SET sync_key = ?1, cloud_provider = ?2 WHERE id = ?3",
        params![clean_key, clean_provider, root_id],
    )?;
    if updated == 0 {
        anyhow::bail!("未找到存储目录 ID: {root_id}");
    }

    let root = if let Some(new_path) = local_path_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        relink_dossier_root(&wb, root_id, new_path)?
    } else {
        list_roots(&wb)?
            .into_iter()
            .find(|r| r.id == root_id)
            .ok_or_else(|| anyhow!("读取已配置目录失败"))?
    };

    if !clean_key.is_empty() {
        let mut mappings = read_local_mappings(config);
        mappings.insert(clean_key, root.root_path.clone());
        let _ = write_local_mappings(config, &mappings);
    }
    Ok(root)
}

fn should_skip_system_dir(name: &str) -> bool {
    matches!(
        name,
        ".git" | ".Spotlight-V100" | ".Trashes" | "__MACOSX" | ".TemporaryItems" | "node_modules"
    )
}

fn detect_cloud_placeholder_logical_name(file_name: &str, size_bytes: i64) -> Option<(String, &'static str)> {
    // 1. macOS iCloud Drive evicted stub: ".foo.pdf.icloud" -> "foo.pdf"
    if let Some(stripped) = file_name
        .strip_prefix('.')
        .and_then(|s| s.strip_suffix(".icloud"))
    {
        return Some((stripped.to_string(), "iCloud 云端占位待下载 (.icloud)"));
    }
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".icloud") {
        let logical = file_name[..file_name.len() - ".icloud".len()].to_string();
        return Some((logical, "iCloud 云端占位待下载"));
    }
    if lower.starts_with(".nutstore") || lower.ends_with(".nutstore") || lower.ends_with(".nuttmp") {
        return Some((file_name.to_string(), "坚果云正在同步中的临时占位文件"));
    }
    if lower.ends_with(".part")
        || lower.ends_with(".crdownload")
        || lower.ends_with(".downloading")
        || lower.ends_with(".cloud")
        || lower.ends_with(".odonline")
        || lower.ends_with(".baiduyun.p.downloading")
    {
        return Some((file_name.to_string(), "网盘未完成下载或云端占位文件"));
    }
    if !file_name.starts_with('.') && size_bytes == 0 {
        return Some((file_name.to_string(), "0 字节云端占位文件（待网盘客户端水合实体内容）"));
    }
    None
}

fn is_ignored_os_junk(file_name: &str) -> bool {
    matches!(file_name, ".DS_Store" | "Thumbs.db" | "desktop.ini")
        || file_name.starts_with("~$")
}

fn insert_or_refresh_sync_change(
    wb: &Connection,
    root_id: i64,
    sync_key: &str,
    rel_path: &str,
    file_name: &str,
    change_kind: &str,
    matter_code: &str,
    size_bytes: i64,
    old_sha256: &str,
    new_sha256: &str,
    detail: &str,
    now: &str,
) -> Result<bool> {
    let existing_id: Option<i64> = wb
        .query_row(
            "SELECT id FROM dossier_sync_changes
             WHERE root_id = ?1 AND rel_path = ?2 AND change_kind = ?3 AND new_sha256 = ?4 AND acknowledged = 0
             LIMIT 1",
            params![root_id, rel_path, change_kind, new_sha256],
            |r| r.get(0),
        )
        .ok();
    if let Some(eid) = existing_id {
        wb.execute(
            "UPDATE dossier_sync_changes SET detail = ?1, size_bytes = ?2, matter_code = ?3, detected_at = ?4 WHERE id = ?5",
            params![detail, size_bytes, matter_code, now, eid],
        )?;
        Ok(false)
    } else {
        wb.execute(
            "INSERT INTO dossier_sync_changes (
                root_id, sync_key, rel_path, file_name, change_kind, matter_code,
                size_bytes, old_sha256, new_sha256, detail, acknowledged, detected_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11)",
            params![
                root_id,
                sync_key,
                rel_path,
                file_name,
                change_kind,
                matter_code,
                size_bytes,
                old_sha256,
                new_sha256,
                detail,
                now
            ],
        )?;
        Ok(true)
    }
}

pub fn audit_cloud_dossier_sync(
    config: &AppConfig,
    root_id: Option<i64>,
) -> Result<CloudAuditSummary> {
    let pepin = open_conn(&config.db_path)?;
    let wb = open_workbench_conn(&config.workbench_db_path)?;
    let matcher = MatterMatcher::from_conn(&pepin).ok();
    let all_roots = list_roots(&wb)?;
    let has_explicit_cloud_roots = all_roots
        .iter()
        .any(|r| r.enabled && (!r.cloud_provider.trim().is_empty() || !r.sync_key.trim().is_empty()));

    let target_roots: Vec<DossierRoot> = all_roots
        .into_iter()
        .filter(|r| {
            if !r.enabled {
                return false;
            }
            if let Some(rid) = root_id {
                return r.id == rid;
            }
            if has_explicit_cloud_roots {
                !r.cloud_provider.trim().is_empty() || !r.sync_key.trim().is_empty()
            } else {
                true
            }
        })
        .collect();

    let now = now_iso();
    let mut total_added = 0usize;
    let mut total_modified = 0usize;
    let mut total_pending = 0usize;
    let mut total_missing = 0usize;
    let mut audited_roots = 0usize;

    for root in target_roots {
        if !root.online {
            continue;
        }
        audited_roots += 1;
        let base = Path::new(&root.root_path);
        let mut root_added = 0usize;
        let mut root_modified = 0usize;
        let mut root_pending = 0usize;
        let mut root_missing = 0usize;

        struct ExistingEntry {
            id: i64,
            full_path: String,
            parent_rel_dir: String,
            original_name: String,
            size_bytes: i64,
            file_mtime: String,
            sha256: String,
            matter_code: String,
            path_online: bool,
        }

        let mut existing_by_path: HashMap<String, ExistingEntry> = HashMap::new();
        {
            let mut stmt = wb.prepare(
                "SELECT id, full_path, parent_rel_dir, original_name, size_bytes, file_mtime, sha256, matter_code, path_online
                 FROM dossier_entries WHERE root_id = ?1",
            )?;
            let rows = stmt.query_map(params![root.id], |r| {
                Ok(ExistingEntry {
                    id: r.get(0)?,
                    full_path: r.get(1)?,
                    parent_rel_dir: r.get(2)?,
                    original_name: r.get(3)?,
                    size_bytes: r.get(4)?,
                    file_mtime: r.get(5)?,
                    sha256: r.get(6)?,
                    matter_code: r.get(7)?,
                    path_online: r.get::<_, i64>(8)? != 0,
                })
            })?;
            for row in rows {
                let item = row?;
                existing_by_path.insert(item.full_path.clone(), item);
            }
        }

        let mut seen_real_paths: HashSet<String> = HashSet::new();
        let mut pending_logical_rels: HashSet<String> = HashSet::new();

        for entry in WalkDir::new(base)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                e.depth() == 0 || (!e.file_type().is_dir() || !should_skip_system_dir(&name))
            })
            .take(50_000)
        {
            let Ok(de) = entry else {
                continue;
            };
            if !de.file_type().is_file() {
                continue;
            }
            let p = de.path();
            let file_name = de.file_name().to_string_lossy().to_string();
            if is_ignored_os_junk(&file_name) {
                continue;
            }
            let md = match fs::metadata(p) {
                Ok(m) => m,
                Err(_) => continue,
            };
            let size_bytes = md.len() as i64;
            let rel_parent = p
                .parent()
                .and_then(|par| par.strip_prefix(base).ok())
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let rel_full = p
                .strip_prefix(base)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| file_name.clone());

            if let Some((logical_name, reason)) =
                detect_cloud_placeholder_logical_name(&file_name, size_bytes)
            {
                let logical_rel = if rel_parent.is_empty() {
                    logical_name.clone()
                } else {
                    format!("{rel_parent}/{logical_name}")
                };
                pending_logical_rels.insert(logical_rel.clone());
                let guessed_matter = matcher
                    .as_ref()
                    .map(|m| m.match_text(&format!("{rel_full} {logical_name}")).0)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| root.default_matter_code.clone());
                let _ = insert_or_refresh_sync_change(
                    &wb,
                    root.id,
                    &root.sync_key,
                    &rel_full,
                    &logical_name,
                    "pending_cloud",
                    &guessed_matter,
                    size_bytes,
                    "",
                    "",
                    reason,
                    &now,
                )?;
                root_pending += 1;
                continue;
            }

            if file_name.starts_with('.') {
                continue;
            }

            let full = p.to_string_lossy().to_string();
            seen_real_paths.insert(full.clone());

            let prev_opt = existing_by_path.get(&full);
            let old_sha = prev_opt.map(|x| x.sha256.clone()).unwrap_or_default();
            let old_size = prev_opt.map(|x| x.size_bytes).unwrap_or(-1);

            if prev_opt.is_none() {
                upsert_dossier_entry_from_disk(
                    &wb,
                    "root",
                    None,
                    Some(root.id),
                    &full,
                    &rel_parent,
                    &file_name,
                    &root.default_matter_code,
                    None,
                    None,
                    matcher.as_ref(),
                )?;
                let (new_sha, mc): (String, String) = wb
                    .query_row(
                        "SELECT sha256, matter_code FROM dossier_entries WHERE full_path = ?1",
                        params![full],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap_or_else(|_| (compute_sha256_bounded(p, size_bytes), root.default_matter_code.clone()));
                let _ = insert_or_refresh_sync_change(
                    &wb,
                    root.id,
                    &root.sync_key,
                    &rel_full,
                    &file_name,
                    "added",
                    &mc,
                    size_bytes,
                    "",
                    &new_sha,
                    "同步盘发现新增文件并自动纳入案卷台账",
                    &now,
                )?;
                root_added += 1;
            } else if let Some(prev) = prev_opt {
                let new_mtime = md
                    .modified()
                    .ok()
                    .map(|st| chrono::DateTime::<chrono::Local>::from(st).to_rfc3339())
                    .unwrap_or_default();
                let maybe_changed = old_size != size_bytes || prev.file_mtime != new_mtime;
                if maybe_changed {
                    let new_sha = compute_sha256_bounded(p, size_bytes);
                    upsert_dossier_entry_from_disk(
                        &wb,
                        "root",
                        None,
                        Some(root.id),
                        &full,
                        &rel_parent,
                        &file_name,
                        &root.default_matter_code,
                        None,
                        None,
                        matcher.as_ref(),
                    )?;
                    if !new_sha.is_empty() && !old_sha.is_empty() && new_sha != old_sha {
                        let _ = insert_or_refresh_sync_change(
                            &wb,
                            root.id,
                            &root.sync_key,
                            &rel_full,
                            &file_name,
                            "modified",
                            &prev.matter_code,
                            size_bytes,
                            &old_sha,
                            &new_sha,
                            "文件内容哈希变化（同步盘新版本已自动刷新索引）",
                            &now,
                        )?;
                        root_modified += 1;
                    }
                }
            }
        }

        // Check previously indexed files missing on local disk (unless represented by an .icloud stub)
        for prev in existing_by_path.values() {
            if seen_real_paths.contains(&prev.full_path) {
                continue;
            }
            let rel_full = if prev.parent_rel_dir.trim().is_empty() {
                prev.original_name.clone()
            } else {
                format!("{}/{}", prev.parent_rel_dir.trim_matches('/'), prev.original_name)
            };
            if pending_logical_rels.contains(&rel_full) {
                continue;
            }
            if prev.path_online {
                wb.execute(
                    "UPDATE dossier_entries SET path_online = 0, updated_at = ?1 WHERE id = ?2",
                    params![now, prev.id],
                )?;
                let _ = insert_or_refresh_sync_change(
                    &wb,
                    root.id,
                    &root.sync_key,
                    &rel_full,
                    &prev.original_name,
                    "missing_local",
                    &prev.matter_code,
                    prev.size_bytes,
                    &prev.sha256,
                    "",
                    "本机磁盘暂未找到该已入库文件（可能被网盘回收或远端删除）",
                    &now,
                )?;
                root_missing += 1;
            }
        }

        let summary_json = serde_json::json!({
            "auditedAt": now,
            "added": root_added,
            "modified": root_modified,
            "pendingCloud": root_pending,
            "missingLocal": root_missing,
        })
        .to_string();
        wb.execute(
            "UPDATE dossier_roots SET last_scanned_at = ?1, last_sync_summary_json = ?2 WHERE id = ?3",
            params![now, summary_json, root.id],
        )?;

        total_added += root_added;
        total_modified += root_modified;
        total_pending += root_pending;
        total_missing += root_missing;
    }

    let unacknowledged_total: i64 = wb
        .query_row(
            "SELECT COUNT(*) FROM dossier_sync_changes WHERE acknowledged = 0",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    Ok(CloudAuditSummary {
        audited_roots,
        added_count: total_added,
        modified_count: total_modified,
        pending_cloud_count: total_pending,
        missing_local_count: total_missing,
        unacknowledged_total: unacknowledged_total as usize,
        audited_at: now,
    })
}

pub fn list_sync_changes(
    config: &AppConfig,
    root_id: Option<i64>,
    include_acknowledged: bool,
    limit: usize,
) -> Result<Vec<DossierSyncChange>> {
    let wb = open_workbench_conn(&config.workbench_db_path)?;
    let max_rows = limit.clamp(1, 500) as i64;
    let sql = "SELECT c.id, c.root_id, COALESCE(r.label, ''), c.sync_key, c.rel_path, c.file_name,
                      c.change_kind, c.matter_code, c.size_bytes, c.old_sha256, c.new_sha256,
                      c.detail, c.acknowledged, c.detected_at
               FROM dossier_sync_changes c
               LEFT JOIN dossier_roots r ON r.id = c.root_id
               WHERE (?1 IS NULL OR c.root_id = ?1)
                 AND (?2 = 1 OR c.acknowledged = 0)
               ORDER BY c.acknowledged ASC, c.id DESC
               LIMIT ?3";
    let mut stmt = wb.prepare(sql)?;
    let rows = stmt
        .query_map(
            params![root_id, if include_acknowledged { 1 } else { 0 }, max_rows],
            |r| {
                Ok(DossierSyncChange {
                    id: r.get(0)?,
                    root_id: r.get(1)?,
                    root_label: r.get(2)?,
                    sync_key: r.get(3)?,
                    rel_path: r.get(4)?,
                    file_name: r.get(5)?,
                    change_kind: r.get(6)?,
                    matter_code: r.get(7)?,
                    size_bytes: r.get(8)?,
                    old_sha256: r.get(9)?,
                    new_sha256: r.get(10)?,
                    detail: r.get(11)?,
                    acknowledged: r.get::<_, i64>(12)? != 0,
                    detected_at: r.get(13)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn ack_sync_changes(
    config: &AppConfig,
    ids: Option<Vec<i64>>,
    root_id: Option<i64>,
) -> Result<usize> {
    let wb = open_workbench_conn(&config.workbench_db_path)?;
    let changed = if let Some(id_list) = ids.filter(|v| !v.is_empty()) {
        let mut total = 0usize;
        for id in id_list {
            total += wb.execute(
                "UPDATE dossier_sync_changes SET acknowledged = 1 WHERE id = ?1 AND acknowledged = 0",
                params![id],
            )?;
        }
        total
    } else if let Some(rid) = root_id {
        wb.execute(
            "UPDATE dossier_sync_changes SET acknowledged = 1 WHERE root_id = ?1 AND acknowledged = 0",
            params![rid],
        )?
    } else {
        wb.execute(
            "UPDATE dossier_sync_changes SET acknowledged = 1 WHERE acknowledged = 0",
            [],
        )?
    };
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dossier::add_dossier_root;
    use crate::models::CreateNodeInput;
    use chrono::NaiveDate;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    fn make_test_cfg(dir: &Path) -> AppConfig {
        let casy_dir = dir.join(".casy-next");
        let db_path = dir.join("pepin.db");
        let wb_path = dir.join("casy_workbench.db");
        let _ = fs::create_dir_all(&casy_dir);
        let mut cfg = AppConfig::load();
        cfg.sandbox_mode = false;
        cfg.casy_data_dir = casy_dir;
        cfg.db_path = db_path;
        cfg.workbench_db_path = wb_path;
        cfg.reports_dir = dir.join("reports");
        cfg
    }

    async fn spawn_mock_webdav() -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let store: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let store_clone = store.clone();

        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let st = store_clone.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end;
                    loop {
                        let n = match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = pos + 4;
                            break;
                        }
                    }
                    let header_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let mut lines = header_str.lines();
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("/");

                    let mut content_len = 0usize;
                    let mut dest_path: Option<String> = None;
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                content_len = v.trim().parse().unwrap_or(0);
                            } else if k.trim().eq_ignore_ascii_case("destination") {
                                let raw_dest = v.trim();
                                dest_path = url::Url::parse(raw_dest)
                                    .map(|u| u.path().to_string())
                                    .ok()
                                    .or_else(|| Some(raw_dest.to_string()));
                            }
                        }
                    }

                    while buf.len() < header_end + content_len {
                        let n = match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = if buf.len() >= header_end + content_len {
                        buf[header_end..header_end + content_len].to_vec()
                    } else {
                        Vec::new()
                    };

                    let (status_line, resp_body): (&str, Vec<u8>) = match method {
                        "MKCOL" => ("201 Created", Vec::new()),
                        "PROPFIND" => {
                            let guard = st.lock().await;
                            let xml = format!(
                                r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:"><D:response><D:href>{path}</D:href>{}</D:response></D:multistatus>"#,
                                guard.keys().cloned().collect::<Vec<_>>().join(" ")
                            );
                            ("207 Multi-Status", xml.into_bytes())
                        }
                        "PUT" => {
                            st.lock().await.insert(path.to_string(), body);
                            ("201 Created", Vec::new())
                        }
                        "MOVE" => {
                            let mut guard = st.lock().await;
                            if let (Some(dst), Some(data)) = (dest_path, guard.remove(path)) {
                                guard.insert(dst, data);
                                ("201 Created", Vec::new())
                            } else {
                                ("404 Not Found", Vec::new())
                            }
                        }
                        "GET" => {
                            let guard = st.lock().await;
                            if let Some(data) = guard.get(path) {
                                ("200 OK", data.clone())
                            } else {
                                ("404 Not Found", Vec::new())
                            }
                        }
                        _ => ("405 Method Not Allowed", Vec::new()),
                    };

                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        resp_body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.write_all(&resp_body).await;
                });
            }
        });

        (format!("http://{addr}/dav"), handle)
    }

    #[tokio::test]
    async fn test_webdav_roundtrip_rebase_and_cloud_dossier_follower() {
        let (endpoint, server_handle) = spawn_mock_webdav().await;

        // Device A setup
        let dev_a_tmp = tempfile::tempdir().unwrap();
        let cfg_a = make_test_cfg(dev_a_tmp.path());
        let vault_a = dev_a_tmp.path().join("VaultA");
        fs::create_dir_all(&vault_a).unwrap();
        fs::write(
            vault_a.join("S-01_起诉状定稿.pdf"),
            b"%PDF-1.4\nInitial evidence on Device A",
        )
        .unwrap();

        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        {
            let pepin = open_conn(&cfg_a.db_path).unwrap();
            pepin
                .execute(
                    "INSERT INTO matters (matter_code, client_group, case_type, title, created_at, updated_at)
                     VALUES ('S-01', '云端测试客户', '民事诉讼', '跨机 WebDAV 同步案', '2026-12-01', '2026-12-01')",
                    [],
                )
                .unwrap();
            crate::db::create_node(
                &pepin,
                today,
                CreateNodeInput {
                    matter_code: "S-01".into(),
                    title: "提交证据补充清单".into(),
                    due_date: Some("2026-12-20".into()),
                    date_certainty: Some("正式日期".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        {
            let wb = open_workbench_conn(&cfg_a.workbench_db_path).unwrap();
            let root = add_dossier_root(
                &wb,
                "团队 iCloud 卷宗库",
                vault_a.to_str().unwrap(),
                "S-01",
            )
            .unwrap();
            configure_cloud_root(&cfg_a, root.id, "team-ip-vault", "icloud", None).unwrap();
        }
        let audit_a = audit_cloud_dossier_sync(&cfg_a, None).unwrap();
        assert_eq!(audit_a.added_count, 1);

        save_webdav_config(
            &cfg_a,
            SaveWebDavConfigInput {
                endpoint: endpoint.clone(),
                username: "casy-user".into(),
                password: Some("secret-token".into()),
                clear_password: None,
                remote_dir: "TeamVault".into(),
                device_label: Some("MacStudio-Office".into()),
                auto_audit_cloud_roots: Some(true),
                local_root_mappings: None,
            },
        )
        .unwrap();

        let probe = webdav_test_connection(&cfg_a).await.unwrap();
        assert!(probe.ok);
        assert!(!probe.has_existing_bundle);

        let push_res = webdav_sync_push(&cfg_a).await.unwrap();
        assert_eq!(push_res.direction, "push");
        assert_eq!(push_res.manifest.matters_count, 1);
        assert_eq!(push_res.manifest.nodes_count, 1);
        assert_eq!(push_res.manifest.cloud_roots.len(), 1);

        // Device B setup with different local mount path & new cloud files/stubs
        let dev_b_tmp = tempfile::tempdir().unwrap();
        let cfg_b = make_test_cfg(dev_b_tmp.path());
        let vault_b = dev_b_tmp.path().join("iCloudDrive").join("TeamIP");
        fs::create_dir_all(&vault_b).unwrap();
        fs::write(
            vault_b.join("S-01_起诉状定稿.pdf"),
            b"%PDF-1.4\nInitial evidence on Device A",
        )
        .unwrap();
        // New file added by colleague via cloud drive + evicted iCloud placeholder
        fs::write(
            vault_b.join("S-01_法官来函通知.pdf"),
            b"%PDF-1.4\nNewly arrived court letter on B",
        )
        .unwrap();
        fs::write(
            vault_b.join(".S-01_大体积证据包.pdf.icloud"),
            b"bplist00icloud-stub",
        )
        .unwrap();

        let mut map_b = HashMap::new();
        map_b.insert("team-ip-vault".into(), vault_b.to_string_lossy().to_string());
        save_webdav_config(
            &cfg_b,
            SaveWebDavConfigInput {
                endpoint: endpoint.clone(),
                username: "casy-user".into(),
                password: Some("secret-token".into()),
                clear_password: None,
                remote_dir: "TeamVault".into(),
                device_label: Some("MacBook-Home".into()),
                auto_audit_cloud_roots: Some(true),
                local_root_mappings: Some(map_b),
            },
        )
        .unwrap();

        let pull_res = webdav_sync_pull(&cfg_b).await.unwrap();
        assert_eq!(pull_res.direction, "pull");
        assert_eq!(pull_res.rebased_roots, 1);
        assert!(Path::new(&pull_res.backup_dir).exists());

        let pepin_b = open_conn(&cfg_b.db_path).unwrap();
        let matters_b = crate::db::list_matters(&pepin_b, today, None, None, false).unwrap();
        assert_eq!(matters_b.len(), 1);
        assert_eq!(matters_b[0].matter_code, "S-01");

        let wb_b = open_workbench_conn(&cfg_b.workbench_db_path).unwrap();
        let roots_b = list_roots(&wb_b).unwrap();
        assert_eq!(roots_b[0].root_path, vault_b.to_string_lossy().to_string());

        let changes = list_sync_changes(&cfg_b, None, false, 50).unwrap();
        assert!(changes
            .iter()
            .any(|c| c.change_kind == "added" && c.file_name == "S-01_法官来函通知.pdf"));
        assert!(changes
            .iter()
            .any(|c| c.change_kind == "pending_cloud" && c.file_name == "S-01_大体积证据包.pdf"));

        let acked = ack_sync_changes(&cfg_b, None, None).unwrap();
        assert!(acked >= 2);
        assert!(list_sync_changes(&cfg_b, None, false, 50).unwrap().is_empty());

        server_handle.abort();
    }
}
