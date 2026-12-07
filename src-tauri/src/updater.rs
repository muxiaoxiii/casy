use crate::config::AppConfig;
use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use futures_util::StreamExt;
use reqwest::{redirect::Policy, Client};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const DEFAULT_GITHUB_REPO: &str = "muxiaoxiii/casy";
const USER_AGENT: &str = concat!("Casy-Desktop/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterConfig {
    #[serde(default = "default_true")]
    pub auto_check: bool,
    #[serde(default = "default_repo")]
    pub github_repo: String,
    #[serde(default)]
    pub mirror_prefix: String,
    #[serde(default)]
    pub skipped_version: String,
    #[serde(default)]
    pub last_checked_at: String,
}

fn default_true() -> bool {
    true
}

fn default_repo() -> String {
    DEFAULT_GITHUB_REPO.to_string()
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self {
            auto_check: true,
            github_repo: default_repo(),
            mirror_prefix: String::new(),
            skipped_version: String::new(),
            last_checked_at: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveUpdaterConfigInput {
    pub auto_check: Option<bool>,
    pub mirror_prefix: Option<String>,
    pub skipped_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub can_auto_install: bool,
    pub install_mode: String,
    pub target_path: String,
    pub release_name: String,
    pub release_notes: String,
    pub release_url: String,
    pub published_at: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    pub asset_sha256: String,
    pub auto_check: bool,
    pub mirror_prefix: String,
    pub skipped_version: String,
    pub last_checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressEvent {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInstallResult {
    pub installed_version: String,
    pub target_path: String,
    pub will_relaunch: bool,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

fn config_path(cfg: &AppConfig) -> PathBuf {
    cfg.casy_data_dir.join("updater_config.json")
}

pub fn load_updater_config(cfg: &AppConfig) -> UpdaterConfig {
    let p = config_path(cfg);
    let mut loaded: UpdaterConfig = fs::read_to_string(&p)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    if loaded.github_repo.trim().is_empty() {
        loaded.github_repo = DEFAULT_GITHUB_REPO.to_string();
    }
    loaded
}

pub fn save_updater_config_raw(cfg: &AppConfig, next: &UpdaterConfig) -> Result<()> {
    let p = config_path(cfg);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(next)?;
    fs::write(&p, body.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn save_updater_config(cfg: &AppConfig, input: SaveUpdaterConfigInput) -> Result<UpdaterConfig> {
    let mut cur = load_updater_config(cfg);
    if let Some(v) = input.auto_check {
        cur.auto_check = v;
    }
    if let Some(mp) = input.mirror_prefix {
        cur.mirror_prefix = mp.trim().to_string();
    }
    if let Some(sv) = input.skipped_version {
        cur.skipped_version = sv.trim().trim_start_matches(['v', 'V']).to_string();
    }
    save_updater_config_raw(cfg, &cur)?;
    Ok(cur)
}

#[derive(Debug, Clone)]
struct SemverParts {
    major: u64,
    minor: u64,
    patch: u64,
    pre: String,
}

fn parse_semver(raw: &str) -> Option<SemverParts> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    if clean.is_empty() {
        return None;
    }
    let (core, pre) = match clean.split_once('-') {
        Some((c, p)) => (c, p.to_string()),
        None => (clean, String::new()),
    };
    let mut nums = core.split('.');
    let major = nums.next()?.parse::<u64>().ok()?;
    let minor = nums.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = nums.next().unwrap_or("0").parse::<u64>().ok()?;
    Some(SemverParts {
        major,
        minor,
        patch,
        pre,
    })
}

pub fn normalize_version_str(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

pub fn is_newer_semver(current: &str, candidate: &str) -> bool {
    let Some(cur) = parse_semver(current) else {
        return false;
    };
    let Some(cand) = parse_semver(candidate) else {
        return false;
    };
    let cur_tuple = (cur.major, cur.minor, cur.patch);
    let cand_tuple = (cand.major, cand.minor, cand.patch);
    if cand_tuple != cur_tuple {
        return cand_tuple > cur_tuple;
    }
    // Identical X.Y.Z: stable release (empty pre) beats pre-release
    match (cur.pre.is_empty(), cand.pre.is_empty()) {
        (false, true) => true,
        (true, false) => false,
        (true, true) => false,
        (false, false) => cand.pre > cur.pre,
    }
}

pub fn extract_sha256_digest(digest: Option<&str>) -> String {
    let Some(raw) = digest else {
        return String::new();
    };
    let hex = raw
        .trim()
        .strip_prefix("sha256:")
        .or_else(|| raw.trim().strip_prefix("SHA256:"))
        .unwrap_or(raw.trim());
    if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        hex.to_ascii_lowercase()
    } else {
        String::new()
    }
}

pub fn select_platform_asset<'a>(
    os: &str,
    arch: &str,
    assets: &'a [GhAsset],
) -> Option<(&'a GhAsset, bool)> {
    match os {
        "macos" => {
            let prefer_arch_token = if arch == "aarch64" { "aarch64" } else { "x64" };
            let primary = assets.iter().find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with(".app.tar.gz") && low.contains(prefer_arch_token)
            });
            if let Some(a) = primary {
                return Some((a, true));
            }
            let dmg = assets.iter().find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with(".dmg") && low.contains(prefer_arch_token)
            });
            dmg.map(|a| (a, false))
        }
        "windows" => {
            let setup = assets.iter().find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with("-setup.exe") || low.ends_with(".exe")
            });
            if let Some(a) = setup {
                return Some((a, true));
            }
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".msi"))
                .map(|a| (a, false))
        }
        "linux" => {
            let appimage = assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".appimage"));
            if let Some(a) = appimage {
                return Some((a, true));
            }
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".deb"))
                .map(|a| (a, false))
        }
        _ => None,
    }
}

pub fn apply_mirror_prefix(mirror_prefix: &str, url: &str) -> String {
    let mp = mirror_prefix.trim();
    if mp.is_empty() {
        return url.to_string();
    }
    if mp.ends_with('=') || mp.ends_with('/') {
        format!("{mp}{url}")
    } else {
        format!("{mp}/{url}")
    }
}

#[derive(Debug, Clone)]
pub struct InstallTarget {
    pub install_mode: String,
    pub target_path: PathBuf,
    pub running_inside_bundle: bool,
    pub supports_relaunch: bool,
}

pub fn detect_install_target() -> InstallTarget {
    let os = std::env::consts::OS;
    let exe_opt = std::env::current_exe().ok();

    if os == "macos" {
        if let Some(exe) = &exe_opt {
            for ancestor in exe.ancestors() {
                if ancestor.extension().and_then(|e| e.to_str()) == Some("app") {
                    if ancestor.starts_with("/Volumes/") {
                        return InstallTarget {
                            install_mode: "macos_app_bundle".into(),
                            target_path: PathBuf::from("/Applications/Casy.app"),
                            running_inside_bundle: true,
                            supports_relaunch: true,
                        };
                    }
                    return InstallTarget {
                        install_mode: "macos_app_bundle".into(),
                        target_path: ancestor.to_path_buf(),
                        running_inside_bundle: true,
                        supports_relaunch: true,
                    };
                }
            }
        }
        let sys_app = PathBuf::from("/Applications/Casy.app");
        if sys_app.exists() {
            return InstallTarget {
                install_mode: "macos_app_bundle".into(),
                target_path: sys_app,
                running_inside_bundle: false,
                supports_relaunch: false,
            };
        }
        return InstallTarget {
            install_mode: "manual_download".into(),
            target_path: PathBuf::new(),
            running_inside_bundle: false,
            supports_relaunch: false,
        };
    }

    if os == "windows" {
        if let Some(exe) = exe_opt {
            return InstallTarget {
                install_mode: "windows_nsis".into(),
                target_path: exe,
                running_inside_bundle: true,
                supports_relaunch: true,
            };
        }
    }

    if os == "linux" {
        if let Ok(appimage) = std::env::var("APPIMAGE") {
            let trimmed = appimage.trim();
            if !trimmed.is_empty() {
                return InstallTarget {
                    install_mode: "linux_appimage".into(),
                    target_path: PathBuf::from(trimmed),
                    running_inside_bundle: true,
                    supports_relaunch: true,
                };
            }
        }
    }

    InstallTarget {
        install_mode: "manual_download".into(),
        target_path: PathBuf::new(),
        running_inside_bundle: false,
        supports_relaunch: false,
    }
}

fn default_asset_name_for_platform(os: &str, arch: &str, version: &str) -> String {
    match os {
        "macos" => {
            let tok = if arch == "aarch64" { "aarch64" } else { "x64" };
            format!("Casy_{tok}.app.tar.gz")
        }
        "windows" => format!("Casy_{version}_x64-setup.exe"),
        "linux" => format!("Casy_{version}_amd64.AppImage"),
        _ => String::new(),
    }
}

async fn fetch_latest_release(repo: &str) -> Result<GhRelease> {
    let client = Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(USER_AGENT)
        .build()?;
    let api_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => {
            let rel: GhRelease = r.json().await.context("解析 GitHub Release 元数据失败")?;
            return Ok(rel);
        }
        Ok(r) if r.status().as_u16() == 404 => {
            bail!("仓库尚未发布正式版本 Release");
        }
        Ok(r) if matches!(r.status().as_u16(), 403 | 429) => {
            // Rate-limited on GitHub REST API -> fall through to redirect discovery
        }
        Ok(r) => {
            let code = r.status();
            let txt = r.text().await.unwrap_or_default();
            bail!("GitHub Release 查询失败 ({code}): {}", txt.chars().take(180).collect::<String>());
        }
        Err(e) => {
            return Err(anyhow!("连接 GitHub Release 失败: {e}"));
        }
    }

    // Fallback: follow HTTP 302 redirect on /releases/latest to extract tag name
    let no_redir = Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(Policy::none())
        .user_agent(USER_AGENT)
        .build()?;
    let web_latest = format!("https://github.com/{repo}/releases/latest");
    let r2 = no_redir.get(&web_latest).send().await?;
    let loc = r2
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let tag = loc
        .rsplit('/')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("GitHub API 限流且重定向地址无有效版本标签"))?
        .to_string();
    let ver = normalize_version_str(&tag);
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let asset_name = default_asset_name_for_platform(os, arch, &ver);
    let dl_url = format!("https://github.com/{repo}/releases/download/{tag}/{asset_name}");
    Ok(GhRelease {
        tag_name: tag.clone(),
        name: format!("Casy {tag}"),
        body: "通过 GitHub Releases 重定向检测到新版本；详细更新说明请查看发布页。".into(),
        html_url: format!("https://github.com/{repo}/releases/tag/{tag}"),
        published_at: String::new(),
        assets: if asset_name.is_empty() {
            vec![]
        } else {
            vec![GhAsset {
                name: asset_name,
                browser_download_url: dl_url,
                size: 0,
                digest: None,
            }]
        },
    })
}

pub async fn check_for_update(cfg: &AppConfig) -> Result<AppUpdateStatus> {
    let mut ucfg = load_updater_config(cfg);
    let repo = if ucfg.github_repo.trim().is_empty() {
        DEFAULT_GITHUB_REPO.to_string()
    } else {
        ucfg.github_repo.trim().to_string()
    };

    let rel = fetch_latest_release(&repo).await?;
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let latest_version = normalize_version_str(&rel.tag_name);
    let has_update = is_newer_semver(&current_version, &latest_version);

    let target = detect_install_target();
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let picked = select_platform_asset(os, arch, &rel.assets);

    let (asset_name, asset_url, asset_size, asset_sha256, asset_auto) = match picked {
        Some((a, auto_ok)) => (
            a.name.clone(),
            a.browser_download_url.clone(),
            a.size,
            extract_sha256_digest(a.digest.as_deref()),
            auto_ok,
        ),
        None => (String::new(), rel.html_url.clone(), 0, String::new(), false),
    };

    let can_auto_install = has_update && asset_auto && target.install_mode != "manual_download";
    let now_str = Utc::now().format("%Y-%m-%d %H:%M:%S UTC").to_string();
    ucfg.last_checked_at = now_str.clone();
    let _ = save_updater_config_raw(cfg, &ucfg);

    Ok(AppUpdateStatus {
        current_version,
        latest_version,
        has_update,
        can_auto_install,
        install_mode: target.install_mode,
        target_path: target.target_path.to_string_lossy().to_string(),
        release_name: if rel.name.trim().is_empty() {
            format!("v{}", normalize_version_str(&rel.tag_name))
        } else {
            rel.name
        },
        release_notes: rel.body,
        release_url: if rel.html_url.is_empty() {
            format!("https://github.com/{repo}/releases/latest")
        } else {
            rel.html_url
        },
        published_at: rel.published_at,
        asset_name,
        asset_url,
        asset_size,
        asset_sha256,
        auto_check: ucfg.auto_check,
        mirror_prefix: ucfg.mirror_prefix,
        skipped_version: ucfg.skipped_version,
        last_checked_at: now_str,
    })
}

async fn download_with_progress<F>(
    urls: &[String],
    dest_path: &Path,
    expected_total: u64,
    progress_cb: &mut F,
) -> Result<String>
where
    F: FnMut(UpdateProgressEvent),
{
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent(USER_AGENT)
        .build()?;

    let mut last_err: Option<anyhow::Error> = None;
    for (idx, url) in urls.iter().enumerate() {
        let resp = match client.get(url).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                last_err = Some(anyhow!("下载请求失败 (HTTP {})", r.status()));
                continue;
            }
            Err(e) => {
                last_err = Some(anyhow!("下载连接失败: {e}"));
                continue;
            }
        };

        let total = resp.content_length().unwrap_or(expected_total);
        let tmp_part = dest_path.with_extension("download.part");
        let mut file = fs::File::create(&tmp_part)?;
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut stream = resp.bytes_stream();
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut stream_ok = true;

        while let Some(chunk_res) = stream.next().await {
            match chunk_res {
                Ok(chunk) => {
                    file.write_all(&chunk)?;
                    hasher.update(&chunk);
                    downloaded += chunk.len() as u64;
                    if last_emit.elapsed() >= Duration::from_millis(120) {
                        let pct = if total > 0 {
                            ((downloaded.saturating_mul(75)) / total).min(75) as u8
                        } else {
                            20
                        };
                        progress_cb(UpdateProgressEvent {
                            stage: "downloading".into(),
                            downloaded_bytes: downloaded,
                            total_bytes: total,
                            percent: 5 + pct,
                            message: if idx > 0 {
                                format!("正在通过直连通道下载更新包（{:.1} MB）…", downloaded as f64 / 1_048_576.0)
                            } else {
                                format!("正在下载更新包（{:.1} MB）…", downloaded as f64 / 1_048_576.0)
                            },
                        });
                        last_emit = Instant::now();
                    }
                }
                Err(e) => {
                    stream_ok = false;
                    last_err = Some(anyhow!("下载流中断: {e}"));
                    break;
                }
            }
        }
        file.flush()?;
        drop(file);

        if stream_ok {
            let _ = fs::rename(&tmp_part, dest_path);
            let digest = hasher.finalize();
            let mut hex = String::with_capacity(64);
            for b in digest {
                use std::fmt::Write;
                let _ = write!(hex, "{b:02x}");
            }
            return Ok(hex);
        } else {
            let _ = fs::remove_file(&tmp_part);
        }
    }

    Err(last_err.unwrap_or_else(|| anyhow!("下载更新包失败")))
}

pub fn install_macos_tar_gz_atomically(
    archive_path: &Path,
    target_app: &Path,
    stage_parent_fallback: &Path,
) -> Result<()> {
    let stage_root = target_app
        .parent()
        .filter(|p| p.exists())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| stage_parent_fallback.to_path_buf());
    let mut stage_dir = stage_root.join(format!(".casy-update-stage-{}", uuid::Uuid::new_v4()));
    if fs::create_dir_all(&stage_dir).is_err() {
        stage_dir = stage_parent_fallback.join(format!("stage-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&stage_dir)?;
    }

    let cleanup = |dir: &Path| {
        let _ = fs::remove_dir_all(dir);
    };

    let tar_out = Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(archive_path)
        .arg("-C")
        .arg(&stage_dir)
        .output();
    match tar_out {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            cleanup(&stage_dir);
            bail!(
                "解压 macOS 更新包失败: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            );
        }
        Err(e) => {
            cleanup(&stage_dir);
            bail!("无法启动 tar 解压更新包: {e}");
        }
    }

    let mut staged_app_opt: Option<PathBuf> = None;
    for entry in fs::read_dir(&stage_dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() && p.extension().and_then(|e| e.to_str()) == Some("app") {
            staged_app_opt = Some(p);
            break;
        }
    }
    let staged_app = match staged_app_opt {
        Some(p) => p,
        None => {
            cleanup(&stage_dir);
            bail!("更新包内未找到有效的 .app 应用包");
        }
    };

    if !staged_app.join("Contents/Info.plist").exists()
        || !staged_app.join("Contents/MacOS/casy-next").exists()
    {
        cleanup(&stage_dir);
        bail!("更新包结构不完整（缺少 Info.plist 或 casy-next 主程序）");
    }

    // Preserve local dev_bridge sidecar binary if installed inside existing app bundle
    let old_bridge = target_app.join("Contents/MacOS/dev_bridge");
    let new_bridge = staged_app.join("Contents/MacOS/dev_bridge");
    if old_bridge.exists() && !new_bridge.exists() {
        let _ = fs::copy(&old_bridge, &new_bridge);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&new_bridge, fs::Permissions::from_mode(0o755));
        }
    }

    let _ = Command::new("/usr/bin/xattr")
        .args(["-cr"])
        .arg(&staged_app)
        .output();

    if Path::new("/usr/bin/codesign").exists() {
        let sign_out = Command::new("/usr/bin/codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(&staged_app)
            .output()?;
        if !sign_out.status.success() {
            cleanup(&stage_dir);
            bail!(
                "本地代码签名失败: {}",
                String::from_utf8_lossy(&sign_out.stderr).trim()
            );
        }
    }

    if let Some(parent) = target_app.parent() {
        fs::create_dir_all(parent)?;
    }

    let backup_app = target_app.with_extension(format!("app.backup-{}", std::process::id()));
    if backup_app.exists() {
        let _ = fs::remove_dir_all(&backup_app);
    }

    let had_existing = target_app.exists();
    if had_existing {
        if let Err(e) = fs::rename(target_app, &backup_app) {
            cleanup(&stage_dir);
            bail!("无法备份现有 Casy.app（请确认目录可写）: {e}");
        }
    }

    let swap_ok = match fs::rename(&staged_app, target_app) {
        Ok(()) => Ok(()),
        Err(_) => {
            let ditto_out = Command::new("/usr/bin/ditto")
                .arg(&staged_app)
                .arg(target_app)
                .output();
            match ditto_out {
                Ok(o) if o.status.success() => Ok(()),
                Ok(o) => Err(anyhow!(
                    "写入新版本失败: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                )),
                Err(e) => Err(anyhow!("调用 ditto 安装新版本失败: {e}")),
            }
        }
    };

    if let Err(err) = swap_ok {
        if had_existing && backup_app.exists() {
            let _ = fs::remove_dir_all(target_app);
            let _ = fs::rename(&backup_app, target_app);
        }
        cleanup(&stage_dir);
        return Err(err);
    }

    if backup_app.exists() {
        let _ = fs::remove_dir_all(&backup_app);
    }
    cleanup(&stage_dir);
    Ok(())
}

pub async fn install_update<F>(
    cfg: &AppConfig,
    mut progress_cb: F,
) -> Result<(AppUpdateInstallResult, bool)>
where
    F: FnMut(UpdateProgressEvent),
{
    progress_cb(UpdateProgressEvent {
        stage: "checking".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        percent: 2,
        message: "正在确认最新版本与校验摘要…".into(),
    });

    let status = check_for_update(cfg).await?;
    if !status.has_update {
        bail!("当前 v{} 已是最新版本，无需更新", status.current_version);
    }
    if !status.can_auto_install {
        bail!("当前安装方式（{}）暂不支持直接覆盖，请前往发布页下载安装包", status.install_mode);
    }

    let mut urls = Vec::new();
    if !status.mirror_prefix.trim().is_empty() {
        urls.push(apply_mirror_prefix(&status.mirror_prefix, &status.asset_url));
    }
    urls.push(status.asset_url.clone());

    let updates_dir = cfg.casy_data_dir.join("updates");
    let archive_path = updates_dir.join(&status.asset_name);

    let actual_sha = download_with_progress(
        &urls,
        &archive_path,
        status.asset_size,
        &mut progress_cb,
    )
    .await?;

    progress_cb(UpdateProgressEvent {
        stage: "verifying".into(),
        downloaded_bytes: status.asset_size,
        total_bytes: status.asset_size,
        percent: 84,
        message: "正在校验 SHA-256 完整性…".into(),
    });

    if !status.asset_sha256.is_empty() && !actual_sha.eq_ignore_ascii_case(&status.asset_sha256) {
        let _ = fs::remove_file(&archive_path);
        bail!(
            "更新包 SHA-256 校验未通过（期望 {}，实际 {}），已中止安装",
            &status.asset_sha256[..12],
            &actual_sha[..12]
        );
    }

    progress_cb(UpdateProgressEvent {
        stage: "installing".into(),
        downloaded_bytes: status.asset_size,
        total_bytes: status.asset_size,
        percent: 92,
        message: "校验通过，正在原子替换应用版本…".into(),
    });

    let target = detect_install_target();
    let target_path = PathBuf::from(&status.target_path);
    match status.install_mode.as_str() {
        "macos_app_bundle" => {
            install_macos_tar_gz_atomically(&archive_path, &target_path, &updates_dir)?;
            let _ = fs::remove_file(&archive_path);
        }
        "linux_appimage" => {
            let tmp_exec = target_path.with_extension("AppImage.new");
            fs::copy(&archive_path, &tmp_exec)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&tmp_exec, fs::Permissions::from_mode(0o755))?;
            }
            fs::rename(&tmp_exec, &target_path)?;
            let _ = fs::remove_file(&archive_path);
        }
        "windows_nsis" => {
            // Keep verified installer at archive_path for execution during relaunch step
            let setup_keep = updates_dir.join(format!("Casy-setup-{}.exe", status.latest_version));
            let _ = fs::rename(&archive_path, &setup_keep);
            return Ok((
                AppUpdateInstallResult {
                    installed_version: status.latest_version,
                    target_path: setup_keep.to_string_lossy().to_string(),
                    will_relaunch: target.supports_relaunch,
                    message: "安装程序已下载并校验完成，即将启动升级向导。".into(),
                },
                target.supports_relaunch,
            ));
        }
        other => bail!("不支持的自动安装模式: {other}"),
    }

    progress_cb(UpdateProgressEvent {
        stage: "done".into(),
        downloaded_bytes: status.asset_size,
        total_bytes: status.asset_size,
        percent: 100,
        message: format!("v{} 已安装就绪", status.latest_version),
    });

    Ok((
        AppUpdateInstallResult {
            installed_version: status.latest_version.clone(),
            target_path: status.target_path,
            will_relaunch: target.supports_relaunch,
            message: format!("已更新至 v{}", status.latest_version),
        },
        target.supports_relaunch,
    ))
}

pub fn spawn_detached_relaunch(install_mode: &str, target_path: &str) {
    match install_mode {
        "macos_app_bundle" => {
            let _ = Command::new("/bin/sh")
                .args(["-c", r#"sleep 0.9 && /usr/bin/open -n "$1""#, "--", target_path])
                .spawn();
        }
        "windows_nsis" => {
            let escaped = target_path.replace('"', "");
            let script = format!("ping 127.0.0.1 -n 2 > nul && start \"\" \"{escaped}\"");
            let _ = Command::new("cmd").args(["/C", &script]).spawn();
        }
        "linux_appimage" => {
            let _ = Command::new("/bin/sh")
                .args(["-c", r#"sleep 0.9 && exec "$1""#, "--", target_path])
                .spawn();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_newer_semver() {
        assert!(is_newer_semver("2.2.0", "2.2.1"));
        assert!(is_newer_semver("v2.2.0", "v2.3.0"));
        assert!(is_newer_semver("2.2.9", "3.0.0"));
        assert!(is_newer_semver("2.2.1-beta.1", "2.2.1"));
        assert!(!is_newer_semver("2.2.1", "2.2.1"));
        assert!(!is_newer_semver("2.3.0", "2.2.9"));
        assert!(!is_newer_semver("2.2.1", "2.2.1-rc.1"));
    }

    #[test]
    fn test_select_platform_asset_and_sha_and_mirror() {
        let assets = vec![
            GhAsset {
                name: "Casy_2.2.1_aarch64.dmg".into(),
                browser_download_url: "https://github.com/muxiaoxiii/casy/releases/download/v2.2.1/Casy_2.2.1_aarch64.dmg".into(),
                size: 27_000_000,
                digest: None,
            },
            GhAsset {
                name: "Casy_aarch64.app.tar.gz".into(),
                browser_download_url: "https://github.com/muxiaoxiii/casy/releases/download/v2.2.1/Casy_aarch64.app.tar.gz".into(),
                size: 26_100_000,
                digest: Some(format!("sha256:{}", "ab".repeat(32))),
            },
            GhAsset {
                name: "Casy_2.2.1_x64-setup.exe".into(),
                browser_download_url: "https://github.com/muxiaoxiii/casy/releases/download/v2.2.1/Casy_2.2.1_x64-setup.exe".into(),
                size: 17_400_000,
                digest: Some(format!("SHA256:{}", "CD".repeat(32))),
            },
            GhAsset {
                name: "Casy_2.2.1_amd64.AppImage".into(),
                browser_download_url: "https://github.com/muxiaoxiii/casy/releases/download/v2.2.1/Casy_2.2.1_amd64.AppImage".into(),
                size: 104_000_000,
                digest: None,
            },
        ];

        let (mac_asset, mac_auto) = select_platform_asset("macos", "aarch64", &assets).unwrap();
        assert_eq!(mac_asset.name, "Casy_aarch64.app.tar.gz");
        assert!(mac_auto);
        assert_eq!(extract_sha256_digest(mac_asset.digest.as_deref()), "ab".repeat(32));

        let (win_asset, win_auto) = select_platform_asset("windows", "x86_64", &assets).unwrap();
        assert_eq!(win_asset.name, "Casy_2.2.1_x64-setup.exe");
        assert!(win_auto);
        assert_eq!(extract_sha256_digest(win_asset.digest.as_deref()), "cd".repeat(32));

        let (lin_asset, lin_auto) = select_platform_asset("linux", "x86_64", &assets).unwrap();
        assert_eq!(lin_asset.name, "Casy_2.2.1_amd64.AppImage");
        assert!(lin_auto);

        assert_eq!(
            apply_mirror_prefix("https://ghfast.top", "https://github.com/a/b.tar.gz"),
            "https://ghfast.top/https://github.com/a/b.tar.gz"
        );
        assert_eq!(
            apply_mirror_prefix("https://ghfast.top/", "https://github.com/a/b.tar.gz"),
            "https://ghfast.top/https://github.com/a/b.tar.gz"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_install_macos_tar_gz_atomically_preserves_dev_bridge_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let apps_dir = dir.path().join("Apps");
        let updates_dir = dir.path().join("updates");
        let build_dir = dir.path().join("build");
        fs::create_dir_all(&apps_dir).unwrap();
        fs::create_dir_all(&updates_dir).unwrap();
        fs::create_dir_all(build_dir.join("Casy.app/Contents/MacOS")).unwrap();

        // Existing target Casy.app with sidecar dev_bridge
        let target_app = apps_dir.join("Casy.app");
        fs::create_dir_all(target_app.join("Contents/MacOS")).unwrap();
        fs::write(target_app.join("Contents/Info.plist"), b"<plist>old</plist>").unwrap();
        fs::write(target_app.join("Contents/MacOS/casy-next"), b"old-main").unwrap();
        fs::write(target_app.join("Contents/MacOS/dev_bridge"), b"existing-bridge").unwrap();

        // New release bundle inside tar.gz (without dev_bridge)
        let src_app = build_dir.join("Casy.app");
        fs::write(src_app.join("Contents/Info.plist"), b"<plist>2.2.1</plist>").unwrap();
        fs::write(src_app.join("Contents/MacOS/casy-next"), b"#!/bin/sh\necho new\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(src_app.join("Contents/MacOS/casy-next"), fs::Permissions::from_mode(0o755)).unwrap();
        }

        let archive = updates_dir.join("Casy_aarch64.app.tar.gz");
        let tar_res = Command::new("/usr/bin/tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&build_dir)
            .arg("Casy.app")
            .output()
            .unwrap();
        assert!(tar_res.status.success());

        install_macos_tar_gz_atomically(&archive, &target_app, &updates_dir).unwrap();

        assert_eq!(fs::read_to_string(target_app.join("Contents/Info.plist")).unwrap(), "<plist>2.2.1</plist>");
        assert_eq!(fs::read(target_app.join("Contents/MacOS/dev_bridge")).unwrap(), b"existing-bridge");
        let leftover_backups: Vec<_> = fs::read_dir(&apps_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy() != "Casy.app")
            .collect();
        assert!(leftover_backups.is_empty());
    }
}
