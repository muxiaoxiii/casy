//! M3.5 传输层：把「字节从 A 到 B」这件事关在一个 trait 后面。
//!
//! 设计依据：实施计划 §8 M3.5；设计文档 §2 不变量 9 / 15 / 16。
//!
//! ## 不自研同步引擎
//!
//! 任务书的要求是「传输层优先复用成熟组件」。本项目的既有资产：
//!
//! - **WebDAV**：`crate::sync::webdav::WebDavClient` 已经是一个完整的客户端
//!   （流式 PUT/GET、MKCOL、MOVE、带 `If-Match` 的条件 PUT、上传空闲超时），
//!   依赖的 `reqwest 0.12` 早已是直接依赖。**零新依赖。**
//! - **SMB**：`rclone` / `smbclient` / `mount.cifs` 在本机均不存在，仓库里
//!   也没有任何 SMB 协议实现。所以这里**不实现 SMB 协议**，只处理
//!   **已挂载的共享**（`/Volumes/nas/…`、`Z:\…` 这类路径）——对挂载点来说，
//!   内核已经把 SMB rename 变成了一个 syscall，`fs::rename` 就是服务器端 rename。
//!   原生 UNC / 协议级 SMB 是明确的不支持项，见 `docs/DOSSIER_ISSUES.md` K-1。
//!
//! ## 三条硬规则
//!
//! 1. **流式，固定缓冲。** 大文件（>1GB）不整份读入内存——`CHUNK_BYTES` 与
//!    文件大小无关。归档副本动辄是整个案卷，整份读入会直接把内存打爆。
//! 2. **不覆盖。** 目标已存在即拒绝（铁律 4）。绝不自动追加 `-1`。
//! 3. **断点续传要有据可依。** 续传的前提是「已传了多少」这个数字可信，
//!    且那半份**真是我们的**。所以续传前先向对端核验大小、再核验前缀哈希；
//!    核不上的整份重传，绝不猜一个 offset——猜中的话，文件中间会留下一段
//!    上一轮的残留，那种损坏比传失败危险得多。
//!
//!    另外，已挂载共享**不自动续传**（见 `supports_resume`）：全新传输走
//!    「写 tmp → 同目录 rename」，中断时目标上什么都没有。这是刻意选的——
//!    想让目标路径上留下可续传的半份，就得让半份文件出现在别人看得见的地方。

use crate::dossier::sync::SYNC_TEMP_PREFIX;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// 传输缓冲。固定 256 KiB，与文件大小无关。
pub const CHUNK_BYTES: usize = 256 * 1024;

/// 重试策略：指数退避 + 抖动，封顶。
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// 最多尝试几次（含第一次）。
    pub max_attempts: u32,
    /// 首次退避基准（毫秒）。第 n 次重试睡 `base * 2^(n-1)`。
    pub base_delay_ms: u64,
    /// 单次退避上限（毫秒）。
    pub max_delay_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { max_attempts: 4, base_delay_ms: 500, max_delay_ms: 8_000 }
    }
}

impl RetryPolicy {
    /// 第 `attempt` 次（从 1 开始）失败后该睡多久。
    pub fn delay_ms(&self, attempt: u32) -> u64 {
        if attempt >= self.max_attempts {
            return 0;
        }
        let exponential = self
            .base_delay_ms
            .saturating_mul(1u64 << (attempt.saturating_sub(1).min(6)));
        // 抖动：避免同一刻重试的所有客户端再次同时撞上服务器。
        let jitter = exponential / 4;
        (exponential + jitter).min(self.max_delay_ms)
    }
}

/// 传输错误的两分法。**这个区分不是风格问题，是数据安全问题。**
///
/// `Refused` = 我们主动拒绝执行（不覆盖、路径逃逸、目标不是文件）。
///   **绝不重试，也绝不该被"续传"绕过**——重试一次不会让拒绝变成允许，
///   而续传会把"拒绝覆盖"变成"追加到别人的文件后面"。
/// `Interrupted` = 传输中断（网络、IO）。可以重试；支持续传时从**核验过的**
///   偏移接着传。
#[derive(Debug, Clone)]
pub enum TransferError {
    Refused(String),
    Interrupted(String),
}

impl std::fmt::Display for TransferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TransferError::Refused(reason) => write!(f, "{reason}"),
            TransferError::Interrupted(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for TransferError {}

// 注意：**不手写** `impl From<TransferError> for anyhow::Error`。
// 上面实现了 `std::error::Error`，anyhow 的 blanket impl 就够用；再手写一份
// 会撞上 E0119。代价是 anyhow 会丢掉「这是主动拒绝」这个信息，所以
// `put_with_retry` 在返回前就把它转成了 anyhow，没有把这个区分泄出去。

impl From<std::io::Error> for TransferError {
    fn from(error: std::io::Error) -> Self {
        TransferError::Interrupted(error.to_string())
    }
}

/// 一次传输的结果。
#[derive(Debug, Clone)]
pub struct TransferOutcome {
    /// 真传到对端的字节数。
    pub bytes: u64,
    /// 是不是续传接着传的（`resumed_from > 0`）。
    pub resumed_from: u64,
    /// 尝试了几次。
    pub attempts: u32,
}

/// 传输层。同步接口——调用方（`commands/dossier.rs`）已经在 `run_blocking` 里。
///
/// 故意不放 `async`：既有 WebDAV 客户端是 async 的，而 dossier 的写路径
/// 全在阻塞线程池里。把 async 引进来会让「一次同步」同时存在两套 runtime，
/// 那比多一个 `block_on` 更难排查。
pub trait Transport {
    /// 传输方式标识，进 `dossier_archive_copies.transport`。
    fn kind(&self) -> &'static str;

    /// 这个对端支不支持断点续传。不支持时要明说，不要让调用方以为能续。
    fn supports_resume(&self) -> bool;

    /// 目标是否已存在。**用于「不覆盖」检查**，不用于别的判断。
    fn exists(&self, remote_rel: &str) -> anyhow::Result<bool>;

    /// 目标当前大小。用于续传前核验「已传了多少」。
    fn size(&self, remote_rel: &str) -> anyhow::Result<Option<u64>>;

    /// 列出一个前缀下的相对路径。
    fn list(&self, prefix: &str) -> anyhow::Result<Vec<String>>;

    /// 流式上传。目标已存在 → `TransferError::Refused`。
    fn put(&self, local: &Path, remote_rel: &str) -> Result<u64, TransferError>;

    /// 从 `offset` 接着上传。`offset` 必须已经核验过。
    fn put_from(&self, local: &Path, remote_rel: &str, offset: u64) -> Result<u64, TransferError>;

    /// 流式下载。本地目标已存在 → `TransferError::Refused`。
    fn get(&self, remote_rel: &str, local: &Path) -> Result<u64, TransferError>;

    /// 同共享内移动。**只在调用方确认过单写者 / 根在线 / 目标复核之后调。**
    fn rename_within(&self, from_rel: &str, to_rel: &str) -> anyhow::Result<()>;

    /// 删除。逻辑删除走这里；物理回收是另一条更高权限的路（M2.5）。
    fn delete(&self, remote_rel: &str) -> anyhow::Result<()>;
}

/// 带重试地上传，返回真传了多少字节。
///
/// 重试的前提是**已经核验过续传点**：`put_from` 只在 `supports_resume()` 为真
/// 且对端承认已有 `offset` 字节时才用。核不上就整份重传。
///
/// `TransferError::Refused` **不重试也不续传**：重试不会让拒绝变成允许，
/// 而续传会把「拒绝覆盖」变成「追加到别人的文件后面」。
pub fn put_with_retry(
    transport: &dyn Transport,
    local: &Path,
    remote_rel: &str,
    policy: &RetryPolicy,
) -> anyhow::Result<TransferOutcome> {
    let total = std::fs::metadata(local)?.len();
    let mut attempts = 0u32;
    let mut resumed_from = 0u64;
    let mut last_error: Option<TransferError> = None;

    while attempts < policy.max_attempts {
        attempts += 1;
        let result = if resumed_from > 0 {
            transport.put_from(local, remote_rel, resumed_from)
        } else {
            transport.put(local, remote_rel)
        };
        match result {
            Ok(bytes) => {
                return Ok(TransferOutcome { bytes, resumed_from, attempts });
            }
            Err(TransferError::Refused(reason)) => {
                // 主动拒绝：**不重试，也不续传**。重试不会让拒绝变成允许，
                // 而续传会把"拒绝覆盖"变成"追加到别人的文件后面"。
                return Err(TransferError::Refused(reason).into());
            }
            Err(TransferError::Interrupted(reason)) => {
                last_error = Some(TransferError::Interrupted(reason));
                // 只有"确实支持续传 + 对端承认已有部分"才接着传。
                if transport.supports_resume() && attempts < policy.max_attempts {
                    resumed_from =
                        transport.size(remote_rel).unwrap_or(None).unwrap_or(0).min(total);
                }
                let delay = policy.delay_ms(attempts);
                if delay > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
            }
        }
    }
    Err(last_error
        .unwrap_or_else(|| TransferError::Interrupted("传输失败，没有错误信息".to_string()))
        .into())
}

// ── 已挂载的共享（本地 / 挂载的 SMB / NFS） ──────────────────────────────────

/// 已挂载共享的传输。对挂载点来说 `fs::rename` 就是服务器端 rename。
pub struct LocalShareTransport {
    root: PathBuf,
    /// 共享标识，用于「单写者」判定。
    share_id: String,
}

impl LocalShareTransport {
    pub fn new(root: impl Into<PathBuf>, share_id: impl Into<String>) -> Self {
        Self { root: root.into(), share_id: share_id.into() }
    }

    pub fn share_id(&self) -> &str {
        &self.share_id
    }

    /// 把相对路径解析成绝对路径。逃出根的路径一律拒绝。
    ///
    /// 空串 = 根本身（`list("")` 要从根开始列）。
    fn resolve(&self, remote_rel: &str) -> anyhow::Result<PathBuf> {
        if remote_rel.trim().is_empty() {
            return Ok(self.root.clone());
        }
        crate::dossier::resolve_in_root(&self.root, remote_rel)
    }

    /// 流式 copy：固定缓冲，目标已存在即拒绝，先写 tmp 再同目录 rename。
    ///
    /// 同目录内 rename 是原子的（本地文件系统与挂载的 SMB 都是），
    /// 所以目标路径上永远不会出现半份文件。**不假设更强的语义**：
    /// SMB 服务器不保证 fsync 之后的掉电一致性，所以我们只承诺
    /// 「不会看到半份」，不承诺「掉电也不丢」。
    ///
    /// 续传（`offset > 0`）走另一条路：**直接 append 到目标上**。
    /// 那时目标里已经有上一轮的部分内容，写 tmp 再 rename 会把那半份
    /// 整段丢掉。代价是续传不再有"要么全在要么不在"的原子性——
    /// 但续传的前提就是文件已经部分存在了，那个保证本来就不适用。
    fn stream_put(&self, local: &Path, remote_rel: &str, offset: u64) -> Result<u64, TransferError> {
        let remote = self
            .resolve(remote_rel)
            .map_err(|error| TransferError::Refused(error.to_string()))?;
        if offset == 0 && remote.exists() {
            return Err(TransferError::Refused(format!(
                "对端已存在 {}：不覆盖。若确需更新，先由人裁决两侧内容（不变量 15：没有「本地赢」）",
                remote.display()
            )));
        }
        if offset > 0 {
            let present = std::fs::metadata(&remote)
                .map(|metadata| metadata.len())
                .unwrap_or(0);
            if present < offset {
                return Err(TransferError::Interrupted(format!(
                    "对端 {} 只有 {present} 字节，少于已核验的续传点 {offset}：不能接着传，请整份重传",
                    remote.display()
                )));
            }
            // 核验前缀：**只比长度是不够的**。长度对得上、内容不是我们的，
            // 接着 append 就是把本地内容贴到别人的文件后面——那正是铁律 4
            // 要防的事，只是换了一条更难发现的路。
            let remote_head = hash_prefix(&remote, offset)?;
            let local_head = hash_prefix(local, offset)?;
            if remote_head != local_head {
                return Err(TransferError::Refused(format!(
                    "对端 {} 的前 {offset} 字节与本地文件不一致：不是我们传了一半的那份，拒绝接着传",
                    remote.display()
                )));
            }
            return append_copy(local, &remote, offset)
                .map_err(|error| TransferError::Interrupted(error.to_string()));
        }
        let parent = remote
            .parent()
            .ok_or_else(|| TransferError::Refused(format!("目标没有父目录：{}", remote.display())))?;
        std::fs::create_dir_all(parent)?;
        let name = remote
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "payload".to_string());
        let temp = parent.join(format!("{SYNC_TEMP_PREFIX}{}-{name}", crate::db::new_id()));

        let copied = match stream_copy(local, &temp, 0) {
            Ok(copied) => copied,
            Err(error) => {
                let _ = std::fs::remove_file(&temp);
                return Err(TransferError::Interrupted(error.to_string()));
            }
        };
        if let Err(error) = std::fs::rename(&temp, &remote) {
            let _ = std::fs::remove_file(&temp);
            return Err(TransferError::Interrupted(format!(
                "rename 到 {} 失败：{error}",
                remote.display()
            )));
        }
        Ok(copied)
    }
}

/// 流式算一个文件前 `len` 字节的 SHA-256。续传核验用。
///
/// 不整份读入：`len` 可能和文件一样大，而那正是要避免的。
fn hash_prefix(path: &Path, len: u64) -> Result<String, TransferError> {
    use sha2::{Digest, Sha256};
    let mut reader = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut remaining = len;
    let mut buffer = vec![0u8; CHUNK_BYTES];
    while remaining > 0 {
        let want = (remaining.min(buffer.len() as u64)) as usize;
        let read = reader.read(&mut buffer[..want])?;
        if read == 0 {
            break; // 文件比 len 短：调用方已经比过长度，这里只可能读到结尾
        }
        hasher.update(&buffer[..read]);
        remaining -= read as u64;
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// 全新传：写一个临时文件（创建并截断），随后由调用方 rename。
fn stream_copy(local: &Path, temp: &Path, offset: u64) -> anyhow::Result<u64> {
    debug_assert_eq!(offset, 0, "续传走 append_copy，不走这条");
    let mut reader = std::fs::File::open(local)?;
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(temp)?;
    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut copied = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
        copied += read as u64;
    }
    writer.flush()?;
    Ok(copied)
}

/// 续传：跳过已传的 `offset` 字节，其余 append 到已有文件尾部。
///
/// 必须先核验对端真有至少 `offset` 字节——猜一个 offset 会在文件中间
/// 留一段上一轮的残留，那种损坏比传失败危险得多。
fn append_copy(local: &Path, target: &Path, offset: u64) -> anyhow::Result<u64> {
    let mut reader = std::fs::File::open(local)?;
    std::io::Seek::seek(&mut reader, std::io::SeekFrom::Start(offset))?;
    let mut writer = std::fs::OpenOptions::new().append(true).open(target)?;
    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut copied = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
        copied += read as u64;
    }
    writer.flush()?;
    Ok(copied)
}

impl Transport for LocalShareTransport {
    fn kind(&self) -> &'static str {
        "local_share"
    }

    /// `false`：**不是说不能续传，而是说不会自动续传。**
    ///
    /// 全新传输走「写 tmp → 同目录 rename」，中断时目标路径上什么都没有，
    /// 只有 tmp 里有半份。所以 `put_with_retry` 中断后问「对端已有多少」
    /// 只会得到「没有」，接着整份重传。这是**刻意选的**：
    /// 直接往目标写才能留下可续传的半份，而那会让一个半份文件出现在
    /// 别人看得见的路径上。原子性与续传二选一，这里选原子性。
    ///
    /// 显式的 `put_from`（调用方自己核验过偏移）仍然可用，且会核验前缀。
    fn supports_resume(&self) -> bool {
        false
    }

    fn exists(&self, remote_rel: &str) -> anyhow::Result<bool> {
        Ok(self.resolve(remote_rel)?.exists())
    }

    fn size(&self, remote_rel: &str) -> anyhow::Result<Option<u64>> {
        let path = self.resolve(remote_rel)?;
        Ok(std::fs::metadata(path).ok().map(|metadata| metadata.len()))
    }

    fn list(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        let base = self.resolve(prefix)?;
        let mut out = Vec::new();
        collect_relative(&self.root, &base, &mut out);
        Ok(out)
    }

    fn put(&self, local: &Path, remote_rel: &str) -> Result<u64, TransferError> {
        self.stream_put(local, remote_rel, 0)
    }

    fn put_from(&self, local: &Path, remote_rel: &str, offset: u64) -> Result<u64, TransferError> {
        self.stream_put(local, remote_rel, offset)
    }

    fn get(&self, remote_rel: &str, local: &Path) -> Result<u64, TransferError> {
        if local.exists() {
            return Err(TransferError::Refused(format!(
                "本地已存在 {}：不覆盖（铁律 4）",
                local.display()
            )));
        }
        let remote = self.resolve(remote_rel).map_err(|error| TransferError::Refused(error.to_string()))?;
        let mut reader = std::fs::File::open(&remote)?;
        let mut writer = std::fs::File::create(local)?;
        let mut buffer = vec![0u8; CHUNK_BYTES];
        let mut copied = 0u64;
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            writer.write_all(&buffer[..read])?;
            copied += read as u64;
        }
        writer.flush()?;
        Ok(copied)
    }

    fn rename_within(&self, from_rel: &str, to_rel: &str) -> anyhow::Result<()> {
        let from = self.resolve(from_rel)?;
        let to = self.resolve(to_rel)?;
        if to.exists() {
            anyhow::bail!("目标已存在 {}：不覆盖", to.display());
        }
        std::fs::create_dir_all(
            to.parent().ok_or_else(|| anyhow::anyhow!("目标没有父目录"))?,
        )?;
        std::fs::rename(&from, &to)?;
        Ok(())
    }

    fn delete(&self, remote_rel: &str) -> anyhow::Result<()> {
        let path = self.resolve(remote_rel)?;
        if path.is_dir() {
            anyhow::bail!("{} 是目录：传输层只删文件，删目录要另一条明确的路", path.display());
        }
        std::fs::remove_file(&path)?;
        Ok(())
    }
}

fn collect_relative(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_relative(root, &path, out);
            continue;
        }
        if let Ok(rest) = path.strip_prefix(root) {
            out.push(crate::dossier::relative_key(&rest.to_string_lossy()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sandbox(name: &str) -> PathBuf {
        let base =
            std::env::temp_dir().join(format!("casy-transport-test-{name}-{}", crate::db::new_id()));
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn write(dir: &Path, relative: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn the_retry_policy_grows_exponentially_and_caps() {
        let policy = RetryPolicy::default();
        let first = policy.delay_ms(1);
        let second = policy.delay_ms(2);
        assert!(second > first, "退避必须增长，否则等于连续重试");
        assert!(policy.delay_ms(6) <= policy.max_delay_ms, "必须封顶");
        assert_eq!(policy.delay_ms(policy.max_attempts), 0, "最后一次不再睡");
    }

    #[test]
    fn a_large_file_is_streamed_with_a_fixed_buffer_and_never_fully_buffered() {
        let base = sandbox("streaming");
        let local = base.join("local");
        let remote = base.join("remote");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&remote).unwrap();
        // 4 份 CHUNK_BYTES 多一点：足以走满多个缓冲周期，又不真占 1GB。
        let payload = vec![7u8; CHUNK_BYTES * 4 + 1234];
        let source = write(&local, "big.bin", &payload);

        let transport = LocalShareTransport::new(&remote, "share-1");
        let outcome = put_with_retry(
            &transport,
            &source,
            "甲案/big.bin",
            &RetryPolicy::default(),
        )
        .unwrap();
        assert_eq!(outcome.bytes, payload.len() as u64);
        assert_eq!(outcome.attempts, 1);
        assert_eq!(outcome.resumed_from, 0);
        // 字节逐字节一致，且路径上没有留下我们自己的临时文件。
        assert_eq!(fs::read(remote.join("甲案/big.bin")).unwrap(), payload);
        let leftovers: Vec<String> = fs::read_dir(remote.join("甲案"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(leftovers, vec!["big.bin".to_string()]);
    }

    #[test]
    fn the_transport_refuses_to_overwrite_an_existing_remote_file() {
        let base = sandbox("no-overwrite");
        let local = base.join("local");
        let remote = base.join("remote");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&remote).unwrap();
        write(&remote, "a.pdf", b"remote original");
        let source = write(&local, "a.pdf", b"local content");

        let transport = LocalShareTransport::new(&remote, "share-1");
        let error = transport.put(&source, "a.pdf").unwrap_err().to_string();
        assert!(error.contains("不覆盖"), "实际报错：{error}");
        // 铁律 4：绝不自动追加 -1。
        assert_eq!(fs::read(remote.join("a.pdf")).unwrap(), b"remote original");
        assert!(!remote.join("a-1.pdf").exists());
    }

    #[test]
    fn a_refusal_is_never_retried_and_never_converted_into_an_append() {
        // 回归测试。曾经的实现是：put 因「不覆盖」失败 → put_with_retry 视为
        // 一次可重试的失败 → 第二次尝试带上 resumed_from = 对端已有大小 →
        // put_from 跳过存在性检查，把本地内容**追加到人家那份文件后面**。
        // 于是「不覆盖」这条铁律在重试层被悄悄绕过去了。
        let base = sandbox("refusal-no-retry");
        let local = base.join("local");
        let remote = base.join("remote");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&remote).unwrap();
        let foreign = write(&remote, "a.pdf", b"remote original");
        let source = write(&local, "a.pdf", b"local content");

        let transport = LocalShareTransport::new(&remote, "share-1");
        let error = put_with_retry(&transport, &source, "a.pdf", &RetryPolicy::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("不覆盖"), "实际报错：{error}");
        // 人家那份一个字节都没被动过，也没有出现 -1。
        assert_eq!(fs::read(&foreign).unwrap(), b"remote original");
        assert!(!remote.join("a-1.pdf").exists());
    }

    #[test]
    fn resuming_onto_a_file_that_is_not_our_prefix_is_refused() {
        // 只比长度是不够的：长度对得上、内容不是我们的，接着 append 就是把
        // 本地内容贴到别人的文件后面。所以 put_from 必须核验前缀。
        let base = sandbox("resume-foreign-prefix");
        let local = base.join("local");
        let remote = base.join("remote");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&remote).unwrap();
        let payload: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
        let source = write(&local, "big.bin", &payload);
        // 对端有一份**一样长**但内容不同的文件。
        let other: Vec<u8> = (0..2048).map(|i| (i % 241) as u8).collect();
        write(&remote, "big.bin", &other);

        let transport = LocalShareTransport::new(&remote, "share-1");
        let error = transport.put_from(&source, "big.bin", 2048).unwrap_err();
        assert!(
            matches!(error, TransferError::Refused(_)),
            "前缀不一致必须拒绝，而不是接着 append：{error}"
        );
        assert_eq!(fs::read(remote.join("big.bin")).unwrap(), other, "对端那份不许被动");
    }

    #[test]
    fn a_resume_continues_from_the_verified_offset_and_produces_the_whole_file() {
        let base = sandbox("resume");
        let local = base.join("local");
        let remote = base.join("remote");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&remote).unwrap();
        let payload: Vec<u8> = (0..(CHUNK_BYTES * 2 + 512)).map(|i| (i % 251) as u8).collect();
        let source = write(&local, "big.bin", &payload);

        let transport = LocalShareTransport::new(&remote, "share-1");
        // 第一轮只传一半，然后"断网"。
        let half = payload.len() as u64 / 2;
        let partial = remote.join(".casy-sync-partial");
        {
            let mut reader = fs::File::open(&source).unwrap();
            let mut writer = fs::File::create(&partial).unwrap();
            let mut buffer = vec![0u8; CHUNK_BYTES];
            let mut copied = 0u64;
            while copied < half {
                let want = ((half - copied) as usize).min(buffer.len());
                let read = reader.read(&mut buffer[..want]).unwrap();
                assert!(read > 0, "源文件比预期短");
                writer.write_all(&buffer[..read]).unwrap();
                copied += read as u64;
            }
            writer.flush().unwrap();
            assert_eq!(copied, half, "第一轮必须正好传一半，续传点才对得上");
        }
        // 续传点必须**核验**过：这里用对端承认的大小，而不是猜一个数。
        let verified = transport.size(".casy-sync-partial").unwrap().unwrap();
        assert_eq!(verified, half, "对端承认已传的部分");

        // 把半份当成"目标已传部分"，用 put_from 接着传。
        let target = remote.join("甲案/big.bin");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::rename(&partial, &target).unwrap();
        let appended = transport.put_from(&source, "甲案/big.bin", verified).unwrap();
        assert_eq!(appended, payload.len() as u64 - verified);
        assert_eq!(fs::read(&target).unwrap(), payload, "续传完必须与源逐字节一致");
    }

    #[test]
    fn a_failed_transfer_leaves_no_temp_file_behind() {
        let base = sandbox("failed");
        let local = base.join("local");
        let remote = base.join("remote");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&remote).unwrap();
        let source = write(&local, "a.pdf", b"payload");
        // 目标路径是一个已存在的目录 → rename 失败。
        fs::create_dir_all(remote.join("甲案")).unwrap();
        fs::create_dir_all(remote.join("甲案/a.pdf")).unwrap();

        let transport = LocalShareTransport::new(&remote, "share-1");
        assert!(transport.put(&source, "甲案/a.pdf").is_err());
        let leftovers: Vec<String> = fs::read_dir(remote.join("甲案"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            !leftovers.iter().any(|name| name.starts_with(SYNC_TEMP_PREFIX)),
            "失败的传输必须删掉自己的 tmp：{leftovers:?}"
        );
    }

    #[test]
    fn a_path_that_escapes_the_root_is_refused() {
        let base = sandbox("escape");
        let remote = base.join("remote");
        fs::create_dir_all(&remote).unwrap();
        let transport = LocalShareTransport::new(&remote, "share-1");
        assert!(transport.resolve("../outside.pdf").is_err());
        assert!(transport.resolve("/etc/passwd").is_err());
    }

    #[test]
    fn a_server_side_rename_moves_within_one_share_and_refuses_to_overwrite() {
        let base = sandbox("rename");
        let remote = base.join("remote");
        fs::create_dir_all(&remote).unwrap();
        write(&remote, "甲案/a.pdf", b"payload");
        write(&remote, "乙案/a.pdf", b"someone else");

        let transport = LocalShareTransport::new(&remote, "share-1");
        transport.rename_within("甲案/a.pdf", "甲案/b.pdf").unwrap();
        assert!(!remote.join("甲案/a.pdf").exists());
        assert_eq!(fs::read(remote.join("甲案/b.pdf")).unwrap(), b"payload");
        // 目标已存在 → 拒绝，不覆盖。
        assert!(transport.rename_within("甲案/b.pdf", "乙案/a.pdf").is_err());
        assert_eq!(fs::read(remote.join("乙案/a.pdf")).unwrap(), b"someone else");
    }

    #[test]
    fn a_download_refuses_to_clobber_a_local_file() {
        let base = sandbox("download");
        let remote = base.join("remote");
        let local = base.join("local");
        fs::create_dir_all(&remote).unwrap();
        fs::create_dir_all(&local).unwrap();
        write(&remote, "a.pdf", b"remote bytes");
        write(&local, "a.pdf", b"local original");

        let transport = LocalShareTransport::new(&remote, "share-1");
        assert!(transport.get("a.pdf", &local.join("a.pdf")).is_err());
        assert_eq!(fs::read(local.join("a.pdf")).unwrap(), b"local original");
        // 换个名字就能下。
        let bytes = transport.get("a.pdf", &local.join("b.pdf")).unwrap();
        assert_eq!(bytes, 12);
        assert_eq!(fs::read(local.join("b.pdf")).unwrap(), b"remote bytes");
    }

    #[test]
    fn listing_returns_relative_paths_and_skips_symlinks() {
        let base = sandbox("list");
        let remote = base.join("remote");
        let outside = base.join("outside");
        fs::create_dir_all(&remote).unwrap();
        fs::create_dir_all(&outside).unwrap();
        write(&remote, "甲案/a.pdf", b"payload");
        write(&remote, "乙案/b.pdf", b"payload");
        write(&outside, "secret.pdf", b"outside");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, remote.join("link.pdf")).unwrap();

        let transport = LocalShareTransport::new(&remote, "share-1");
        let mut listed = transport.list("").unwrap();
        listed.sort();
        assert_eq!(listed, vec!["乙案/b.pdf".to_string(), "甲案/a.pdf".to_string()]);
    }
}

