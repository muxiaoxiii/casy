use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_LOCAL_MAIIA_URL: &str = "http://127.0.0.1:8788";
pub const DEFAULT_LOCAL_MYNA_URL: &str = "http://127.0.0.1:18600";
pub const DEFAULT_EXTERNAL_PORT: &str = "44";
pub const DEFAULT_REMOTE_MAIIA_URL: &str = "https://maiia4.muxiaoxi.top:44";
pub const DEFAULT_REMOTE_MYNA_URL: &str = "https://myna4.muxiaoxi.top:44";

pub const DEFAULT_MIMO_BASE_URL: &str = "https://token-plan-cn.xiaomimimo.com/v1";
pub const AVAILABLE_MIMO_MODELS: [&str; 2] = ["mimo-v2.6-pro", "mimo-v2.6-flash"];

pub fn is_local_ai_endpoint(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://127.0.0.1")
        || lower.starts_with("http://localhost")
        || lower.starts_with("http://[::1]")
}

pub fn mask_secret_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

fn dedup_non_empty_models(candidates: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in candidates {
        let s = raw.trim().to_string();
        if !s.is_empty() && !out.iter().any(|x| x == &s) {
            out.push(s);
        }
    }
    if out.is_empty() {
        out.push(AVAILABLE_MIMO_MODELS[0].to_string());
    }
    out
}

/// Resolves a Python 3 interpreter that works both from Terminal and Finder-launched `.app` bundles.
pub fn resolve_python_bin() -> String {
    if let Ok(env_py) = std::env::var("PEPIN_PYTHON") {
        if !env_py.trim().is_empty() && Path::new(env_py.trim()).exists() {
            return env_py.trim().to_string();
        }
    }
    let candidates = [
        "/Library/Frameworks/Python.framework/Versions/3.13/bin/python3",
        "/Library/Frameworks/Python.framework/Versions/3.12/bin/python3",
        "/Library/Frameworks/Python.framework/Versions/Current/bin/python3",
        "/opt/homebrew/bin/python3",
        "/usr/local/bin/python3",
    ];
    for c in candidates {
        if Path::new(c).exists() {
            return c.to_string();
        }
    }
    "python3".to_string()
}

pub const EMBEDDED_SKILL_LEGAL_SCHEDULE: &str =
    include_str!("../../skills/legal-schedule.md");
pub const EMBEDDED_LEGAL_PLAYBOOKS: &str =
    include_str!("../../skills/legal-playbooks.json");
pub const EMBEDDED_PAPER_FIBER_WARM: &[u8] =
    include_bytes!("../../public/assets/paper-fiber-warm.png");
pub const EMBEDDED_WAX_SEAL_OXBLOOD: &[u8] =
    include_bytes!("../../public/assets/wax-seal-oxblood.png");
pub const EMBEDDED_WAX_SEAL_GOLD: &[u8] =
    include_bytes!("../../public/assets/wax-seal-antique-gold.png");
pub const EMBEDDED_FONT_PLAYFAIR: &[u8] =
    include_bytes!("../../public/fonts/PlayfairDisplay-Bold.woff2");
pub const EMBEDDED_FONT_CINZEL: &[u8] =
    include_bytes!("../../public/fonts/Cinzel-Bold.woff2");
pub const EMBEDDED_FONT_GARAMOND: &[u8] =
    include_bytes!("../../public/fonts/EBGaramond-SemiBold.woff2");
pub const EMBEDDED_FONT_JAKARTA: &[u8] =
    include_bytes!("../../public/fonts/PlusJakartaSans-Bold.woff2");
pub const EMBEDDED_FONT_JETBRAINS: &[u8] =
    include_bytes!("../../public/fonts/JetBrainsMono-Regular.woff2");

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub sandbox_mode: bool,
    pub casy_data_dir: PathBuf,
    pub pepin_root: PathBuf,
    pub db_path: PathBuf,
    pub workbench_db_path: PathBuf,
    pub myna_library_root: PathBuf,
    pub pepin_cli_path: PathBuf,
    pub reports_dir: PathBuf,
    pub sessions_dir: PathBuf,
    pub skills_dir: PathBuf,
    pub playbooks_path: PathBuf,
    pub maiia_url: String,
    pub maiia_tenant: String,
    pub myna_url: String,
    pub myna_web_url: String,
    pub myna_api_token: String,
    pub federation_mode: String,
    pub local_maiia_url: String,
    pub local_myna_url: String,
    pub external_port: String,
    pub remote_maiia_url: String,
    pub remote_myna_url: String,
    pub federation_token: String,
    pub federation_token_source: String,
    pub mimo_base_url: String,
    pub mimo_api_key: String,
    pub mimo_default_model: String,
    pub mimo_fast_model: String,
    pub ai_provider_label: String,
    pub ai_source: String,
    pub ai_available_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicConfigStatus {
    pub sandbox_mode: bool,
    pub casy_data_dir: String,
    pub mimo_configured: bool,
    pub mimo_base_url: String,
    pub available_models: Vec<String>,
    pub default_model: String,
    pub fast_model: String,
    pub provider_label: String,
    pub ai_source: String,
    pub db_path: String,
    pub workbench_db_path: String,
    pub db_exists: bool,
    pub reports_dir: String,
    pub sessions_dir: String,
    pub maiia_url: String,
    pub myna_url: String,
    pub myna_web_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredAiConfig {
    #[serde(default)]
    provider_label: String,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    default_model: String,
    #[serde(default)]
    fast_model: String,
    #[serde(default)]
    extra_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfigStatus {
    pub configured: bool,
    pub source: String,
    pub provider_label: String,
    pub base_url: String,
    pub has_api_key: bool,
    pub api_key_masked: String,
    pub default_model: String,
    pub fast_model: String,
    pub available_models: Vec<String>,
    pub extra_models: Vec<String>,
    pub config_path: String,
    pub sandbox_mode: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAiConfigInput {
    #[serde(default)]
    pub provider_label: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: Option<bool>,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub fast_model: String,
    #[serde(default)]
    pub extra_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTestResult {
    pub ok: bool,
    pub model: String,
    pub latency_ms: u64,
    pub reply_preview: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredFederationConfig {
    #[serde(default)]
    mode: String,
    #[serde(default)]
    local_maiia_url: String,
    #[serde(default)]
    local_myna_url: String,
    #[serde(default)]
    external_port: String,
    #[serde(default)]
    remote_maiia_url: String,
    #[serde(default)]
    remote_myna_url: String,
    #[serde(default)]
    tenant: String,
    #[serde(default)]
    auth_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederationConfigStatus {
    pub mode: String,
    pub local_maiia_url: String,
    pub local_myna_url: String,
    pub external_port: String,
    pub remote_maiia_url: String,
    pub remote_myna_url: String,
    pub tenant: String,
    pub has_auth_token: bool,
    pub auth_token_masked: String,
    pub token_source: String,
    pub config_path: String,
    pub sandbox_mode: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveFederationConfigInput {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub local_maiia_url: String,
    #[serde(default)]
    pub local_myna_url: String,
    #[serde(default)]
    pub external_port: String,
    #[serde(default)]
    pub remote_maiia_url: String,
    #[serde(default)]
    pub remote_myna_url: String,
    #[serde(default)]
    pub tenant: String,
    #[serde(default)]
    pub auth_token: Option<String>,
    #[serde(default)]
    pub clear_auth_token: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederationLoginInput {
    #[serde(default)]
    pub tenant_id: String,
    #[serde(default)]
    pub passcode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederationServiceProbe {
    pub ok: bool,
    pub route: String,
    pub resolved_url: String,
    pub latency_ms: u64,
    pub status_code: u16,
    pub principal: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederationTestResult {
    pub maiia: FederationServiceProbe,
    pub myna: FederationServiceProbe,
}

pub fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String {
    let mut k_block = [0u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        k_block[..32].copy_from_slice(&digest);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    let out = outer.finalize();
    let mut hex_out = String::with_capacity(out.len() * 2);
    for b in out {
        use std::fmt::Write;
        let _ = write!(&mut hex_out, "{b:02x}");
    }
    hex_out
}

pub fn derive_maiia_gate_token(secret_hex: &str) -> String {
    let trimmed = secret_hex.trim();
    if trimmed.len() < 32 {
        return String::new();
    }
    hmac_sha256_hex(trimmed.as_bytes(), b"maiia-stealth-gate-v3")
        .chars()
        .take(24)
        .collect()
}

pub fn normalize_federation_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "local" => "local".to_string(),
        "remote" => "remote".to_string(),
        _ => "auto".to_string(),
    }
}

pub fn normalize_external_port(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        DEFAULT_EXTERNAL_PORT.to_string()
    } else {
        digits
    }
}

pub fn format_remote_host_with_port(host: &str, port: &str) -> String {
    let clean_port = normalize_external_port(port);
    if clean_port.is_empty() || clean_port == "443" {
        format!("https://{host}")
    } else {
        format!("https://{host}:{clean_port}")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SandboxFlagFile {
    #[serde(default)]
    enabled: bool,
}

pub fn base_casy_home_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".casy-next")
}

pub fn sandbox_flag_path() -> PathBuf {
    if let Ok(custom) = std::env::var("CASY_SANDBOX_FLAG_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    base_casy_home_dir().join("sandbox_mode.json")
}

pub fn resolve_sandbox_enabled() -> bool {
    if let Ok(v) = std::env::var("CASY_SANDBOX_MODE") {
        let lower = v.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "1" | "true" | "yes" | "on") {
            return true;
        }
        if matches!(lower.as_str(), "0" | "false" | "no" | "off") {
            return false;
        }
    }
    let path = sandbox_flag_path();
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<SandboxFlagFile>(&s).ok())
        .map(|f| f.enabled)
        .unwrap_or(false)
}

pub fn set_sandbox_enabled_flag(enabled: bool) -> anyhow::Result<()> {
    let path = sandbox_flag_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(&SandboxFlagFile { enabled })?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, format!("{body}\n"))?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn parse_dotenv(path: &Path) -> HashMap<String, String> {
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

#[derive(Default)]
struct MynaExtracted {
    translate_base_url: String,
    translate_api_key: String,
    security_api_token: String,
}

fn extract_myna_yaml_fields(path: &Path) -> MynaExtracted {
    let mut out = MynaExtracted::default();
    let Ok(text) = fs::read_to_string(path) else {
        return out;
    };
    let mut section = String::new();
    let kv_re = Regex::new(r#"^\s+([A-Za-z0-9_]+)\s*:\s*(.+?)\s*$"#).ok();
    for raw in text.lines() {
        let trimmed = raw.trim_end();
        if trimmed.trim().is_empty() || trimmed.trim_start().starts_with('#') {
            continue;
        }
        if !raw.starts_with(' ') && !raw.starts_with('\t') && trimmed.ends_with(':') {
            section = trimmed.trim_end_matches(':').trim().to_string();
            continue;
        }
        if let Some(ref re) = kv_re {
            if let Some(caps) = re.captures(trimmed) {
                let key = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let mut val = caps.get(2).map(|m| m.as_str()).unwrap_or("").trim().to_string();
                if (val.starts_with('\'') && val.ends_with('\''))
                    || (val.starts_with('"') && val.ends_with('"'))
                {
                    if val.len() >= 2 {
                        val = val[1..val.len() - 1].to_string();
                    }
                }
                if section == "translate" {
                    if key == "base_url" && out.translate_base_url.is_empty() {
                        out.translate_base_url = val.trim_end_matches('/').to_string();
                    } else if key == "api_key" && out.translate_api_key.is_empty() {
                        out.translate_api_key = val;
                    }
                } else if section == "security" && key == "api_token" && out.security_api_token.is_empty() {
                    out.security_api_token = val;
                }
            }
        }
    }
    out
}

impl AppConfig {
    pub fn load() -> Self {
        let home_dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
        let sandbox_mode = resolve_sandbox_enabled();

        let casy_data_dir = std::env::var("CASY_DATA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let base = home_dir.join(".casy-next");
                if sandbox_mode {
                    base.join("sandbox")
                } else {
                    base
                }
            });

        let pepin_root = std::env::var("CASY_PEPIN_ROOT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                if sandbox_mode {
                    casy_data_dir.join("pepin")
                } else {
                    let home_pepin = home_dir.join("Documents").join("ProjectX").join("pepin");
                    if home_pepin.exists() {
                        home_pepin
                    } else {
                        casy_data_dir.join("pepin")
                    }
                }
            });

        // In sandbox mode, never read real Pepin .env secrets.
        let dotenv = if sandbox_mode {
            HashMap::new()
        } else {
            parse_dotenv(&pepin_root.join(".env"))
        };
        let env_get = |key: &str| -> String {
            std::env::var(key)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .or_else(|| dotenv.get(key).cloned().filter(|v| !v.trim().is_empty()))
                .unwrap_or_default()
        };

        let db_path = std::env::var("CASY_DB_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                if sandbox_mode {
                    None
                } else {
                    let v = env_get("PEPIN_DB_PATH");
                    if v.is_empty() {
                        None
                    } else {
                        Some(PathBuf::from(v))
                    }
                }
            })
            .unwrap_or_else(|| {
                if sandbox_mode {
                    casy_data_dir.join("data").join("pepin.db")
                } else {
                    pepin_root.join("data").join("pepin.db")
                }
            });
        if let Some(parent) = db_path.parent() {
            let _ = fs::create_dir_all(parent);
        }

        let pepin_cli_path = pepin_root.join("scripts").join("pepin_cli.py");
        let reports_dir = std::env::var("CASY_REPORTS_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                if sandbox_mode {
                    casy_data_dir.join("reports")
                } else {
                    dirs::download_dir()
                        .unwrap_or_else(|| home_dir.join("Downloads"))
                        .join("Casy")
                        .join("reports")
                }
            });

        let workbench_db_path = std::env::var("CASY_WORKBENCH_DB_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| casy_data_dir.join("casy_workbench.db"));
        let myna_library_root = std::env::var("CASY_MYNA_LIBRARY_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                if sandbox_mode {
                    casy_data_dir.join("mock_library")
                } else {
                    home_dir.join("Documents").join("MynaLibrary")
                }
            });
        let sessions_dir = casy_data_dir.join("sessions");
        let skills_dir = std::env::current_dir()
            .ok()
            .map(|cwd| cwd.join("skills"))
            .filter(|p| p.exists())
            .unwrap_or_else(|| casy_data_dir.join("skills"));
        let playbooks_path = std::env::var("CASY_PLAYBOOKS_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| casy_data_dir.join("legal_playbooks.json"));

        let _ = fs::create_dir_all(&casy_data_dir);
        let _ = fs::create_dir_all(&sessions_dir);
        let _ = fs::create_dir_all(&reports_dir);

        let myna = if sandbox_mode {
            MynaExtracted::default()
        } else {
            let home_myna_cfg = home_dir
                .join("Documents")
                .join("PythonProgram")
                .join("Myna")
                .join("config")
                .join("app.yaml");
            let myna_cfg_path = std::env::var("CASY_MYNA_CONFIG_PATH")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or(home_myna_cfg);
            extract_myna_yaml_fields(&myna_cfg_path)
        };

        let mut ai_provider_label = "Xiaomi MiMo".to_string();
        let mut mimo_base_url = env_get("PEPIN_AI_BASE_URL").trim_end_matches('/').to_string();
        let mut mimo_api_key = if sandbox_mode {
            std::env::var("CASY_SANDBOX_MIMO_KEY").unwrap_or_default()
        } else {
            env_get("PEPIN_AI_API_KEY")
        };
        let mut mimo_default_model = env_get("PEPIN_AI_MODEL");
        let mut mimo_fast_model = env_get("PEPIN_AI_FAST_MODEL");
        let mut ai_source = if !mimo_api_key.trim().is_empty() || !mimo_base_url.is_empty() {
            "env".to_string()
        } else {
            "none".to_string()
        };

        if mimo_base_url.is_empty() && !myna.translate_base_url.is_empty() {
            mimo_base_url = myna.translate_base_url;
        }
        if mimo_base_url.is_empty() {
            mimo_base_url = DEFAULT_MIMO_BASE_URL.to_string();
        }
        if mimo_api_key.is_empty() && !myna.translate_api_key.is_empty() {
            mimo_api_key = myna.translate_api_key;
            if ai_source == "none" {
                ai_source = "myna".to_string();
            }
        }
        if mimo_default_model.trim().is_empty() {
            mimo_default_model = AVAILABLE_MIMO_MODELS[0].to_string();
        }
        if mimo_fast_model.trim().is_empty() {
            mimo_fast_model = AVAILABLE_MIMO_MODELS[1].to_string();
        }

        let mut extra_models: Vec<String> = Vec::new();
        let stored_path = casy_data_dir.join("ai_config.json");
        if let Some(stored) = read_stored_ai_config(&stored_path) {
            if !stored.provider_label.trim().is_empty() {
                ai_provider_label = stored.provider_label.trim().to_string();
            }
            if !stored.base_url.trim().is_empty() {
                mimo_base_url = stored.base_url.trim().trim_end_matches('/').to_string();
            }
            mimo_api_key = stored.api_key.trim().to_string();
            if !stored.default_model.trim().is_empty() {
                mimo_default_model = stored.default_model.trim().to_string();
            }
            if !stored.fast_model.trim().is_empty() {
                mimo_fast_model = stored.fast_model.trim().to_string();
            } else if !stored.default_model.trim().is_empty()
                && mimo_fast_model == AVAILABLE_MIMO_MODELS[1]
            {
                mimo_fast_model = stored.default_model.trim().to_string();
            }
            extra_models = stored.extra_models;
            ai_source = "local_ui".to_string();
        }

        let mut model_candidates = vec![mimo_default_model.clone(), mimo_fast_model.clone()];
        model_candidates.extend(extra_models);
        let ai_available_models = dedup_non_empty_models(model_candidates);

        let mut myna_api_token = if sandbox_mode {
            String::new()
        } else {
            env_get("MYNA_API_TOKEN")
        };
        if myna_api_token.is_empty() && !myna.security_api_token.is_empty() {
            myna_api_token = myna.security_api_token;
        }

        let local_maiia_default = {
            let v = env_get("MAIIA_BASE_URL");
            if v.is_empty() {
                DEFAULT_LOCAL_MAIIA_URL.to_string()
            } else {
                v.trim_end_matches('/').to_string()
            }
        };
        let mut maiia_tenant = {
            let v = env_get("MAIIA_TENANT");
            if v.is_empty() {
                "jade".to_string()
            } else {
                v
            }
        };
        let local_myna_default = {
            let v = env_get("MYNA_BASE_URL");
            if v.is_empty() {
                DEFAULT_LOCAL_MYNA_URL.to_string()
            } else {
                v.trim_end_matches('/').to_string()
            }
        };
        let myna_web_url = {
            let v = env_get("MYNA_WEB_URL");
            if v.is_empty() {
                "http://127.0.0.1:18620".to_string()
            } else {
                v.trim_end_matches('/').to_string()
            }
        };

        let fed_path = casy_data_dir.join("federation_config.json");
        let stored_fed = read_stored_federation_config(&fed_path);

        let federation_mode = stored_fed
            .as_ref()
            .map(|s| s.mode.trim())
            .filter(|s| !s.is_empty())
            .map(normalize_federation_mode)
            .unwrap_or_else(|| normalize_federation_mode(&env_get("CASY_FEDERATION_MODE")));

        let local_maiia_url = stored_fed
            .as_ref()
            .map(|s| s.local_maiia_url.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(local_maiia_default);
        let local_myna_url = stored_fed
            .as_ref()
            .map(|s| s.local_myna_url.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(local_myna_default);

        let external_port = stored_fed
            .as_ref()
            .filter(|s| !s.external_port.trim().is_empty() || !s.remote_maiia_url.trim().is_empty())
            .map(|s| normalize_external_port(&s.external_port))
            .unwrap_or_else(|| {
                let env_port = env_get("CASY_EXTERNAL_PORT");
                if env_port.is_empty() {
                    DEFAULT_EXTERNAL_PORT.to_string()
                } else {
                    normalize_external_port(&env_port)
                }
            });

        let remote_maiia_url = stored_fed
            .as_ref()
            .map(|s| s.remote_maiia_url.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let v = env_get("MAIIA_REMOTE_URL");
                if v.is_empty() {
                    format_remote_host_with_port("maiia4.muxiaoxi.top", &external_port)
                } else {
                    v.trim_end_matches('/').to_string()
                }
            });
        let remote_myna_url = stored_fed
            .as_ref()
            .map(|s| s.remote_myna_url.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let v = env_get("MYNA_REMOTE_URL");
                if v.is_empty() {
                    format_remote_host_with_port("myna4.muxiaoxi.top", &external_port)
                } else {
                    v.trim_end_matches('/').to_string()
                }
            });

        if let Some(t) = stored_fed
            .as_ref()
            .map(|s| s.tenant.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            maiia_tenant = t;
        }

        let mut federation_token = String::new();
        let mut federation_token_source = "none".to_string();
        if let Some(tok) = stored_fed
            .as_ref()
            .map(|s| s.auth_token.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            federation_token = tok;
            federation_token_source = "local_ui".to_string();
        } else if !sandbox_mode {
            let env_tok = {
                let a = env_get("CASY_FEDERATION_TOKEN");
                if !a.is_empty() {
                    a
                } else {
                    env_get("MAIIA_CASY_TOKEN")
                }
            };
            if !env_tok.is_empty() {
                federation_token = env_tok;
                federation_token_source = "env".to_string();
            } else if !myna_api_token.is_empty() {
                federation_token = myna_api_token.clone();
                federation_token_source = "myna".to_string();
            } else {
                let maiia_secret_path = std::env::var("CASY_MAIIA_SECRET_PATH")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        home_dir
                            .join("Maiia")
                            .join("data")
                            .join("raw_eml")
                            .join(".maiia_gate_secret")
                    });
                if let Ok(raw_secret) = fs::read_to_string(&maiia_secret_path) {
                    let gate = derive_maiia_gate_token(&raw_secret);
                    if !gate.is_empty() {
                        federation_token = gate;
                        federation_token_source = "maiia_gate".to_string();
                    }
                }
            }
        }
        if myna_api_token.is_empty() && !federation_token.is_empty() {
            myna_api_token = federation_token.clone();
        }

        let maiia_url = if federation_mode == "remote" {
            remote_maiia_url.clone()
        } else {
            local_maiia_url.clone()
        };
        let myna_url = if federation_mode == "remote" {
            remote_myna_url.clone()
        } else {
            local_myna_url.clone()
        };

        Self {
            sandbox_mode,
            casy_data_dir,
            pepin_root,
            db_path,
            workbench_db_path,
            myna_library_root,
            pepin_cli_path,
            reports_dir,
            sessions_dir,
            skills_dir,
            playbooks_path,
            maiia_url,
            maiia_tenant,
            myna_url,
            myna_web_url,
            myna_api_token,
            federation_mode,
            local_maiia_url,
            local_myna_url,
            external_port,
            remote_maiia_url,
            remote_myna_url,
            federation_token,
            federation_token_source,
            mimo_base_url,
            mimo_api_key,
            mimo_default_model,
            mimo_fast_model,
            ai_provider_label,
            ai_source,
            ai_available_models,
        }
    }

    pub fn is_ai_ready(&self) -> bool {
        !self.mimo_api_key.trim().is_empty() || is_local_ai_endpoint(&self.mimo_base_url)
    }

    pub fn resolved_fast_model(&self) -> &str {
        if !self.mimo_fast_model.trim().is_empty() {
            self.mimo_fast_model.trim()
        } else if !self.mimo_default_model.trim().is_empty() {
            self.mimo_default_model.trim()
        } else {
            AVAILABLE_MIMO_MODELS[1]
        }
    }

    pub fn post_chat_completions(&self, client: &reqwest::Client) -> reqwest::RequestBuilder {
        let base = self.mimo_base_url.trim().trim_end_matches('/');
        let req = client.post(format!("{base}/chat/completions"));
        if self.mimo_api_key.trim().is_empty() {
            req
        } else {
            req.bearer_auth(self.mimo_api_key.trim())
        }
    }

    pub fn fast_chat_payload(
        &self,
        messages: serde_json::Value,
        temperature: f64,
        max_tokens: u32,
    ) -> serde_json::Value {
        let model = self.resolved_fast_model();
        let mut payload = serde_json::json!({
            "model": model,
            "messages": messages,
            "temperature": temperature,
            "max_tokens": max_tokens
        });
        if model == "mimo-v2.6-flash" {
            payload["thinking"] = serde_json::json!({ "type": "disabled" });
        }
        payload
    }

    pub fn load_legal_skill_prompt(&self) -> String {
        let local_skill = self.skills_dir.join("legal-schedule.md");
        if let Ok(content) = fs::read_to_string(&local_skill) {
            if !content.trim().is_empty() {
                return content;
            }
        }
        let user_skill = self
            .casy_data_dir
            .join("skills")
            .join("legal-schedule.md");
        if let Ok(content) = fs::read_to_string(&user_skill) {
            if !content.trim().is_empty() {
                return content;
            }
        }
        EMBEDDED_SKILL_LEGAL_SCHEDULE.to_string()
    }

    pub fn public_status(&self) -> PublicConfigStatus {
        PublicConfigStatus {
            sandbox_mode: self.sandbox_mode,
            casy_data_dir: self.casy_data_dir.to_string_lossy().to_string(),
            mimo_configured: self.is_ai_ready(),
            mimo_base_url: self.mimo_base_url.clone(),
            available_models: self.ai_available_models.clone(),
            default_model: self.mimo_default_model.clone(),
            fast_model: self.mimo_fast_model.clone(),
            provider_label: self.ai_provider_label.clone(),
            ai_source: self.ai_source.clone(),
            db_path: self.db_path.to_string_lossy().to_string(),
            workbench_db_path: self.workbench_db_path.to_string_lossy().to_string(),
            db_exists: self.db_path.exists(),
            reports_dir: self.reports_dir.to_string_lossy().to_string(),
            sessions_dir: self.sessions_dir.to_string_lossy().to_string(),
            maiia_url: self.maiia_url.clone(),
            myna_url: self.myna_url.clone(),
            myna_web_url: self.myna_web_url.clone(),
        }
    }
}

pub fn federation_config_file_path(cfg: &AppConfig) -> PathBuf {
    cfg.casy_data_dir.join("federation_config.json")
}

fn read_stored_federation_config(path: &Path) -> Option<StoredFederationConfig> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<StoredFederationConfig>(&raw).ok()
}

pub fn get_federation_config_status(cfg: &AppConfig) -> FederationConfigStatus {
    let path = federation_config_file_path(cfg);
    let stored = read_stored_federation_config(&path);
    let active_tok = stored
        .as_ref()
        .map(|s| s.auth_token.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.federation_token.trim().to_string());
    let token_source = if stored
        .as_ref()
        .map(|s| !s.auth_token.trim().is_empty())
        .unwrap_or(false)
    {
        "local_ui".to_string()
    } else {
        cfg.federation_token_source.clone()
    };

    FederationConfigStatus {
        mode: stored
            .as_ref()
            .map(|s| s.mode.trim())
            .filter(|s| !s.is_empty())
            .map(normalize_federation_mode)
            .unwrap_or_else(|| cfg.federation_mode.clone()),
        local_maiia_url: stored
            .as_ref()
            .map(|s| s.local_maiia_url.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cfg.local_maiia_url.clone()),
        local_myna_url: stored
            .as_ref()
            .map(|s| s.local_myna_url.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cfg.local_myna_url.clone()),
        external_port: stored
            .as_ref()
            .filter(|s| !s.external_port.trim().is_empty() || !s.remote_maiia_url.trim().is_empty())
            .map(|s| normalize_external_port(&s.external_port))
            .unwrap_or_else(|| cfg.external_port.clone()),
        remote_maiia_url: stored
            .as_ref()
            .map(|s| s.remote_maiia_url.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cfg.remote_maiia_url.clone()),
        remote_myna_url: stored
            .as_ref()
            .map(|s| s.remote_myna_url.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cfg.remote_myna_url.clone()),
        tenant: stored
            .as_ref()
            .map(|s| s.tenant.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cfg.maiia_tenant.clone()),
        has_auth_token: !active_tok.is_empty(),
        auth_token_masked: mask_secret_key(&active_tok),
        token_source,
        config_path: path.to_string_lossy().to_string(),
        sandbox_mode: cfg.sandbox_mode,
    }
}

pub fn save_federation_config_to_path(
    path: &Path,
    cfg: &AppConfig,
    input: SaveFederationConfigInput,
) -> anyhow::Result<FederationConfigStatus> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let existing = read_stored_federation_config(path);
    let mode = normalize_federation_mode(if input.mode.trim().is_empty() {
        &cfg.federation_mode
    } else {
        &input.mode
    });
    let external_port = normalize_external_port(&input.external_port);
    let local_maiia_url = {
        let v = input.local_maiia_url.trim().trim_end_matches('/');
        if v.is_empty() {
            cfg.local_maiia_url.clone()
        } else {
            v.to_string()
        }
    };
    let local_myna_url = {
        let v = input.local_myna_url.trim().trim_end_matches('/');
        if v.is_empty() {
            cfg.local_myna_url.clone()
        } else {
            v.to_string()
        }
    };
    let remote_maiia_url = {
        let v = input.remote_maiia_url.trim().trim_end_matches('/');
        if v.is_empty() {
            format_remote_host_with_port("maiia4.muxiaoxi.top", &external_port)
        } else {
            v.to_string()
        }
    };
    let remote_myna_url = {
        let v = input.remote_myna_url.trim().trim_end_matches('/');
        if v.is_empty() {
            format_remote_host_with_port("myna4.muxiaoxi.top", &external_port)
        } else {
            v.to_string()
        }
    };
    let tenant = {
        let v = input.tenant.trim();
        if v.is_empty() {
            cfg.maiia_tenant.clone()
        } else {
            v.to_string()
        }
    };
    let auth_token = if input.clear_auth_token.unwrap_or(false) {
        String::new()
    } else if let Some(raw) = input.auth_token.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        raw.to_string()
    } else if let Some(prev) = existing.as_ref() {
        prev.auth_token.trim().to_string()
    } else {
        String::new()
    };

    let next = StoredFederationConfig {
        mode,
        local_maiia_url,
        local_myna_url,
        external_port,
        remote_maiia_url,
        remote_myna_url,
        tenant,
        auth_token,
    };

    let body = serde_json::to_string_pretty(&next)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, format!("{body}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)?;
    Ok(get_federation_config_status(cfg))
}

pub fn save_federation_config(
    cfg: &AppConfig,
    input: SaveFederationConfigInput,
) -> anyhow::Result<FederationConfigStatus> {
    let path = federation_config_file_path(cfg);
    save_federation_config_to_path(&path, cfg, input)
}

pub fn save_federation_login_token(
    cfg: &AppConfig,
    tenant_id: &str,
    session_token: &str,
) -> anyhow::Result<FederationConfigStatus> {
    let status = get_federation_config_status(cfg);
    save_federation_config(
        cfg,
        SaveFederationConfigInput {
            mode: status.mode,
            local_maiia_url: status.local_maiia_url,
            local_myna_url: status.local_myna_url,
            external_port: status.external_port,
            remote_maiia_url: status.remote_maiia_url,
            remote_myna_url: status.remote_myna_url,
            tenant: if tenant_id.trim().is_empty() {
                status.tenant
            } else {
                tenant_id.trim().to_string()
            },
            auth_token: Some(session_token.trim().to_string()),
            clear_auth_token: Some(false),
        },
    )
}

pub fn ai_config_file_path(cfg: &AppConfig) -> PathBuf {
    cfg.casy_data_dir.join("ai_config.json")
}

fn read_stored_ai_config(path: &Path) -> Option<StoredAiConfig> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: StoredAiConfig = serde_json::from_str(&raw).ok()?;
    if parsed.base_url.trim().is_empty()
        && parsed.api_key.trim().is_empty()
        && parsed.default_model.trim().is_empty()
        && parsed.fast_model.trim().is_empty()
        && parsed.provider_label.trim().is_empty()
    {
        return None;
    }
    Some(parsed)
}

fn build_ai_status_with_stored(
    cfg: &AppConfig,
    stored_path: &Path,
    stored: Option<&StoredAiConfig>,
) -> AiConfigStatus {
    let provider_label = stored
        .map(|s| s.provider_label.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(&cfg.ai_provider_label)
        .to_string();
    let base_url = stored
        .map(|s| s.base_url.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty())
        .unwrap_or(cfg.mimo_base_url.trim().trim_end_matches('/'))
        .to_string();
    let active_key = match stored {
        Some(s) => s.api_key.trim(),
        None => cfg.mimo_api_key.trim(),
    };
    let default_model = stored
        .map(|s| s.default_model.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.mimo_default_model.trim())
        .to_string();
    let fast_model = stored
        .map(|s| s.fast_model.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.resolved_fast_model())
        .to_string();
    let extra_models = stored.map(|s| s.extra_models.clone()).unwrap_or_default();
    let mut cands = vec![default_model.clone(), fast_model.clone()];
    cands.extend(extra_models.clone());
    let available_models = dedup_non_empty_models(cands);

    let configured = !active_key.is_empty() || is_local_ai_endpoint(&base_url);
    let source = if stored.is_some() {
        "local_ui".to_string()
    } else {
        cfg.ai_source.clone()
    };

    AiConfigStatus {
        configured,
        source,
        provider_label,
        base_url,
        has_api_key: !active_key.is_empty(),
        api_key_masked: mask_secret_key(active_key),
        default_model,
        fast_model,
        available_models,
        extra_models,
        config_path: stored_path.to_string_lossy().to_string(),
        sandbox_mode: cfg.sandbox_mode,
    }
}

pub fn get_ai_config_status(cfg: &AppConfig) -> AiConfigStatus {
    let path = ai_config_file_path(cfg);
    let stored = read_stored_ai_config(&path);
    build_ai_status_with_stored(cfg, &path, stored.as_ref())
}

pub fn save_ai_config_to_path(
    path: &Path,
    cfg: &AppConfig,
    input: SaveAiConfigInput,
) -> anyhow::Result<AiConfigStatus> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let existing = read_stored_ai_config(path);
    let base_url = if !input.base_url.trim().is_empty() {
        input.base_url.trim().trim_end_matches('/').to_string()
    } else {
        cfg.mimo_base_url.trim().trim_end_matches('/').to_string()
    };
    let prev_base_url = existing
        .as_ref()
        .map(|e| e.base_url.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.mimo_base_url.trim().trim_end_matches('/').to_string());
    let same_base_url = base_url == prev_base_url;

    let resolved_key = if input.clear_api_key.unwrap_or(false) {
        String::new()
    } else if let Some(raw_key) = input.api_key.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        raw_key.to_string()
    } else if same_base_url {
        if let Some(prev) = existing.as_ref() {
            prev.api_key.trim().to_string()
        } else {
            cfg.mimo_api_key.trim().to_string()
        }
    } else {
        String::new()
    };
    let default_model = if !input.default_model.trim().is_empty() {
        input.default_model.trim().to_string()
    } else {
        cfg.mimo_default_model.clone()
    };
    let fast_model = if !input.fast_model.trim().is_empty() {
        input.fast_model.trim().to_string()
    } else {
        default_model.clone()
    };
    let provider_label = if !input.provider_label.trim().is_empty() {
        input.provider_label.trim().to_string()
    } else {
        "OpenAI Compatible".to_string()
    };
    let extra_models: Vec<String> = input
        .extra_models
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let next = StoredAiConfig {
        provider_label,
        base_url,
        api_key: resolved_key,
        default_model,
        fast_model,
        extra_models,
    };

    let body = serde_json::to_string_pretty(&next)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, format!("{body}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)?;
    Ok(build_ai_status_with_stored(cfg, path, Some(&next)))
}

pub fn save_ai_config(cfg: &AppConfig, input: SaveAiConfigInput) -> anyhow::Result<AiConfigStatus> {
    let path = ai_config_file_path(cfg);
    save_ai_config_to_path(&path, cfg, input)
}

pub async fn parse_json_response(resp: reqwest::Response) -> anyhow::Result<serde_json::Value> {
    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| anyhow::anyhow!("读取 AI 响应流失败 ({status}): {e:#}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        anyhow::bail!("AI 接口返回空响应 ({status})");
    }
    serde_json::from_str::<serde_json::Value>(trimmed).map_err(|e| {
        let snippet: String = trimmed.chars().take(240).collect();
        anyhow::anyhow!("AI 响应非合法 JSON ({status}): {e} · 原始内容: {snippet}")
    })
}

pub async fn test_ai_connection(
    cfg: &AppConfig,
    override_input: Option<SaveAiConfigInput>,
) -> AiTestResult {
    let base_url = override_input
        .as_ref()
        .map(|i| i.base_url.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.mimo_base_url.trim().trim_end_matches('/'))
        .to_string();
    let model = override_input
        .as_ref()
        .map(|i| i.default_model.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.mimo_default_model.trim())
        .to_string();
    let same_base_url = base_url == cfg.mimo_base_url.trim().trim_end_matches('/');
    let api_key = match override_input {
        Some(ref inp) if inp.clear_api_key.unwrap_or(false) => String::new(),
        Some(ref inp)
            if inp
                .api_key
                .as_ref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false) =>
        {
            inp.api_key.as_ref().unwrap().trim().to_string()
        }
        _ if same_base_url => cfg.mimo_api_key.trim().to_string(),
        _ => String::new(),
    };

    if api_key.is_empty() && !is_local_ai_endpoint(&base_url) {
        return AiTestResult {
            ok: false,
            model,
            latency_ms: 0,
            reply_preview: String::new(),
            error: Some("尚未填写 API Key（本地 Ollama 除外，需填写 http://127.0.0.1:11434/v1）".into()),
        };
    }

    let started = std::time::Instant::now();
    let client = match reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(20))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return AiTestResult {
                ok: false,
                model,
                latency_ms: 0,
                reply_preview: String::new(),
                error: Some(format!("创建 HTTP 客户端失败: {e}")),
            };
        }
    };

    let mut payload = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "user", "content": "Reply with OK"}
        ],
        "temperature": 0.0,
        "max_tokens": 16
    });
    if model == "mimo-v2.6-flash" {
        payload["thinking"] = serde_json::json!({ "type": "disabled" });
    }

    let mut req = client.post(format!("{base_url}/chat/completions")).json(&payload);
    if !api_key.is_empty() {
        req = req.bearer_auth(&api_key);
    }

    match req.send().await {
        Ok(resp) => {
            let latency_ms = started.elapsed().as_millis() as u64;
            let status = resp.status();
            let bytes = match resp.bytes().await {
                Ok(b) => b,
                Err(e) => {
                    return AiTestResult {
                        ok: false,
                        model,
                        latency_ms,
                        reply_preview: String::new(),
                        error: Some(format!("读取响应失败 ({status}): {e:#}")),
                    };
                }
            };
            let text = String::from_utf8_lossy(&bytes).to_string();
            if !status.is_success() {
                return AiTestResult {
                    ok: false,
                    model,
                    latency_ms,
                    reply_preview: String::new(),
                    error: Some(format!("HTTP {status}: {}", text.chars().take(240).collect::<String>())),
                };
            }
            let reply = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| {
                    v["choices"][0]["message"]["content"]
                        .as_str()
                        .map(|s| s.trim().to_string())
                })
                .unwrap_or_else(|| "Connected".into());
            AiTestResult {
                ok: true,
                model,
                latency_ms,
                reply_preview: reply.chars().take(120).collect(),
                error: None,
            }
        }
        Err(e) => AiTestResult {
            ok: false,
            model,
            latency_ms: started.elapsed().as_millis() as u64,
            reply_preview: String::new(),
            error: Some(format!("连接失败: {e}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_ai_config_save_preserves_secret_and_overrides_defaults() {
        let tmp = TempDir::new().unwrap();
        let mut cfg = AppConfig::load();
        cfg.casy_data_dir = tmp.path().to_path_buf();
        cfg.mimo_api_key = String::new();
        cfg.ai_source = "none".into();

        let ai_path = ai_config_file_path(&cfg);
        let saved = save_ai_config_to_path(
            &ai_path,
            &cfg,
            SaveAiConfigInput {
                provider_label: "DeepSeek".into(),
                base_url: "https://api.deepseek.com/v1/".into(),
                api_key: Some("sk-secret-example-123456".into()),
                clear_api_key: Some(false),
                default_model: "deepseek-reasoner".into(),
                fast_model: "deepseek-chat".into(),
                extra_models: vec!["deepseek-chat".into(), "deepseek-coder".into()],
            },
        )
        .unwrap();

        assert!(saved.configured);
        assert_eq!(saved.source, "local_ui");
        assert_eq!(saved.base_url, "https://api.deepseek.com/v1");
        assert_eq!(saved.api_key_masked, "sk-s****3456");
        assert_eq!(
            saved.available_models,
            vec!["deepseek-reasoner", "deepseek-chat", "deepseek-coder"]
        );

        // Re-save without passing api_key preserves the stored secret cleanly
        let saved2 = save_ai_config_to_path(
            &ai_path,
            &cfg,
            SaveAiConfigInput {
                provider_label: "DeepSeek".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                api_key: None,
                clear_api_key: Some(false),
                default_model: "deepseek-chat".into(),
                fast_model: "deepseek-chat".into(),
                extra_models: vec![],
            },
        )
        .unwrap();
        assert!(saved2.has_api_key);
        assert_eq!(saved2.api_key_masked, "sk-s****3456");

        // Clear key explicitly switches back to unconfigured for remote endpoints
        let cleared = save_ai_config_to_path(
            &ai_path,
            &cfg,
            SaveAiConfigInput {
                provider_label: "DeepSeek".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                api_key: None,
                clear_api_key: Some(true),
                default_model: "deepseek-chat".into(),
                fast_model: "deepseek-chat".into(),
                extra_models: vec![],
            },
        )
        .unwrap();
        assert!(!cleared.has_api_key);
        assert!(!cleared.configured);

        // Local Ollama endpoint is ready even without an API key
        assert!(is_local_ai_endpoint("http://127.0.0.1:11434/v1"));

        // With non-empty parent env/myna key and no local ai_config.json yet:
        // initial save on the same base_url inherits parent key cleanly,
        // clear_api_key clears it without falling back on subsequent saves,
        // and switching base_url without supplying a new key isolates the previous provider's key.
        let _ = fs::remove_file(&ai_path);
        cfg.mimo_base_url = "https://api.deepseek.com/v1".into();
        cfg.mimo_api_key = "sk-parent-env-secret-9999".into();

        let seeded_from_cfg = save_ai_config_to_path(
            &ai_path,
            &cfg,
            SaveAiConfigInput {
                provider_label: "DeepSeek".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                api_key: None,
                clear_api_key: Some(false),
                default_model: "deepseek-chat".into(),
                fast_model: "deepseek-chat".into(),
                extra_models: vec![],
            },
        )
        .unwrap();
        assert!(seeded_from_cfg.has_api_key);
        assert!(seeded_from_cfg.configured);

        let cleared_with_env = save_ai_config_to_path(
            &ai_path,
            &cfg,
            SaveAiConfigInput {
                provider_label: "DeepSeek".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                api_key: None,
                clear_api_key: Some(true),
                default_model: "deepseek-chat".into(),
                fast_model: "deepseek-chat".into(),
                extra_models: vec![],
            },
        )
        .unwrap();
        assert!(!cleared_with_env.has_api_key);
        assert!(!cleared_with_env.configured);

        // Re-saving same base_url after clear with api_key: None must stay cleared (not leak parent env key)
        let stay_cleared = save_ai_config_to_path(
            &ai_path,
            &cfg,
            SaveAiConfigInput {
                provider_label: "DeepSeek".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                api_key: None,
                clear_api_key: Some(false),
                default_model: "deepseek-chat".into(),
                fast_model: "deepseek-chat".into(),
                extra_models: vec![],
            },
        )
        .unwrap();
        assert!(!stay_cleared.has_api_key);
        assert!(!stay_cleared.configured);

        // Save key again for DeepSeek, then switch to OpenAI without passing api_key -> must not leak key
        save_ai_config_to_path(
            &ai_path,
            &cfg,
            SaveAiConfigInput {
                provider_label: "DeepSeek".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                api_key: Some("sk-deepseek-key-4321".into()),
                clear_api_key: Some(false),
                default_model: "deepseek-chat".into(),
                fast_model: "deepseek-chat".into(),
                extra_models: vec![],
            },
        )
        .unwrap();

        let switched = save_ai_config_to_path(
            &ai_path,
            &cfg,
            SaveAiConfigInput {
                provider_label: "OpenAI".into(),
                base_url: "https://api.openai.com/v1".into(),
                api_key: None,
                clear_api_key: Some(false),
                default_model: "gpt-4o".into(),
                fast_model: "gpt-4o-mini".into(),
                extra_models: vec![],
            },
        )
        .unwrap();
        assert!(!switched.has_api_key);
        assert!(!switched.configured);
    }

    #[test]
    fn test_reports_dir_defaults_to_downloads_casy_reports() {
        let cfg = AppConfig::load();
        if !cfg.sandbox_mode && std::env::var("CASY_REPORTS_DIR").is_err() {
            let suffix = Path::new("Downloads").join("Casy").join("reports");
            assert!(
                cfg.reports_dir.ends_with(&suffix),
                "expected reports_dir to end with {:?}, got {:?}",
                suffix,
                cfg.reports_dir
            );
        }
    }

    #[test]
    fn test_hmac_sha256_rfc4231_and_gate_token() {
        let key = [0x0bu8; 20];
        let mac = hmac_sha256_hex(&key, b"Hi There");
        assert_eq!(
            mac,
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        let gate = derive_maiia_gate_token("0123456789abcdef0123456789abcdef0123456789abcdef");
        assert_eq!(gate.len(), 24);
    }

    #[test]
    fn test_federation_config_save_preserves_token_and_port() {
        let tmp = TempDir::new().unwrap();
        let mut cfg = AppConfig::load();
        cfg.casy_data_dir = tmp.path().to_path_buf();
        let saved = save_federation_config(
            &cfg,
            SaveFederationConfigInput {
                mode: "remote".into(),
                local_maiia_url: "http://127.0.0.1:8788".into(),
                local_myna_url: "http://127.0.0.1:18600".into(),
                external_port: "8443".into(),
                remote_maiia_url: String::new(),
                remote_myna_url: String::new(),
                tenant: "morrie".into(),
                auth_token: Some("session-secret-token-123456".into()),
                clear_auth_token: Some(false),
            },
        )
        .unwrap();
        assert_eq!(saved.mode, "remote");
        assert_eq!(saved.external_port, "8443");
        assert_eq!(saved.remote_maiia_url, "https://maiia4.muxiaoxi.top:8443");
        assert_eq!(saved.remote_myna_url, "https://myna4.muxiaoxi.top:8443");
        assert!(saved.has_auth_token);
        assert_eq!(saved.auth_token_masked, "sess****3456");

        let resaved = save_federation_config(
            &cfg,
            SaveFederationConfigInput {
                mode: "auto".into(),
                local_maiia_url: "http://127.0.0.1:8788".into(),
                local_myna_url: "http://127.0.0.1:18600".into(),
                external_port: "44".into(),
                remote_maiia_url: "https://maiia.muxiaoxi.top".into(),
                remote_myna_url: "https://myna.muxiaoxi.top".into(),
                tenant: "jade".into(),
                auth_token: None,
                clear_auth_token: Some(false),
            },
        )
        .unwrap();
        assert!(resaved.has_auth_token);
        assert_eq!(resaved.mode, "auto");
        assert_eq!(resaved.remote_maiia_url, "https://maiia.muxiaoxi.top");
    }
}
