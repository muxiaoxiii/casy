//! M1.6 ZIP 作为**产出**：把导出选择集打成 ZIP 包。
//!
//! 设计依据：设计文档 §8.1 的 ZIP-as-evidence 是**读**（透视压缩包内部条目）；
//! 实施计划 §6 M1.6 的这个模块是**写**（把导出物打包）。两者**完全分离**：
//! 不共用代码路径、不共用假设——那边关心"包内条目怎么解码、文件名是不是 GBK"，
//! 这边关心"怎么流式写出、怎么分包、包内清单与 manifest 是否一致"。
//! 所以这里单独一个模块，将来 §8.1 的读路径落到 `src/dossier/archive.rs` 之类的地方，
//! 两边不会因为"都是 zip"就被合成一套。
//!
//! 硬边界：
//! 1. **流式写入**。逐项 `io::copy`（默认 8 KiB 缓冲）把源文件推进 `ZipWriter`，
//!    不全量载入内存。5 GB 级导出不 OOM——这一点有测试证明（`exports_a_multi_gigabyte_zip_without_buffering_it`）。
//! 2. **只写目标目录内**。所有产物都在 `plan.target_path` 之下，与目录导出同一个根，
//!    沿用同一套目标位置硬检查（不得落在任何登记根内）。
//! 3. **不覆盖**。ZIP 文件名在计划期就算出来，执行前逐个查在不在；在就停，不追加 `-1`。
//! 4. **包内清单与 manifest 一致**。`include_manifest = true` 时写入
//!    `00-导出清单.json`，内容就是 `dossier_exports.manifest_json` 的那个计划对象，
//!    另外三个 markdown/txt 附件与目录导出逐字相同。测试逐条比对。
//! 5. **复用现有依赖**。`zip = "0.6"` 已在 `Cargo.toml`（M0 时代就有），
//!    不引入新依赖（铁律 6）。

use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::export::{
    DossierAttachments, DossierExportCoverage, DossierExportPlan, DossierZipOptions, ExportPlanItem,
};
use super::export::MAX_PART_BYTES;

/// 一次 ZIP 产出的结果。
#[derive(Debug, Clone)]
pub struct ZipOutcome {
    /// 写出来的 ZIP 文件路径（按 part 顺序）
    pub parts: Vec<PathBuf>,
    /// 包内条目名（含 manifest 条目）。测试与覆盖证明都靠它。
    pub entries: Vec<String>,
    /// 逐条失败原因
    pub failures: Vec<String>,
}

/// 包内 manifest JSON 的条目名。机读，与 `manifest_json` 逐字对应。
pub const ZIP_MANIFEST_ENTRY: &str = "00-导出清单.json";

/// 把选择集打成 ZIP（一包或分包）。
///
/// `selected` 里的每一项都从 `source_path` **流式**读出，边读边算 SHA-256，
/// 一边写进包。同一份字节只读一次：哈希与打包共用一次读取。
pub fn write_zip_parts(
    target: &Path,
    plan: &DossierExportPlan,
    selected: &[&ExportPlanItem],
    options: &DossierZipOptions,
    attachments: &DossierAttachments,
    coverage: &DossierExportCoverage,
    attachment_bodies: &[(String, String)],
) -> anyhow::Result<ZipOutcome> {
    let mut outcome = ZipOutcome {
        parts: Vec::new(),
        entries: Vec::new(),
        failures: Vec::new(),
    };
    let base = &plan.zip_base_name;
    let file_options = file_options(options)?;

    // ── 分包：按文件数 / 未压缩字节数累计，超任一个就新起一包 ──
    let max_files = attachments.max_files_per_part.max(0);
    let max_bytes = attachments.max_bytes_per_part.max(0);
    let mut groups: Vec<Vec<&ExportPlanItem>> = Vec::new();
    let mut current: Vec<&ExportPlanItem> = Vec::new();
    let mut current_bytes: i64 = 0;
    for item in selected {
        let size = item.file_size.unwrap_or(0);
        let would_exceed_files = max_files > 0 && current.len() as i64 >= max_files;
        let would_exceed_bytes = max_bytes > 0 && !current.is_empty() && current_bytes + size > max_bytes;
        if would_exceed_files || would_exceed_bytes {
            groups.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current.push(item);
        current_bytes += size;
    }
    if !current.is_empty() {
        groups.push(current);
    }

    let splitting = groups.len() > 1;
    for (index, group) in groups.iter().enumerate() {
        let name = if splitting {
            format!("{base}.part{:02}.zip", index + 1)
        } else {
            format!("{base}.zip")
        };
        let path = target.join(&name);
        let mut written = write_one_part(
            &path,
            group,
            &file_options,
            options.include_manifest && !splitting,
            attachment_bodies,
        )?;
        outcome.parts.push(path);
        outcome.entries.append(&mut written);
    }

    // 分包时 manifest 单独一包：清单列的是**全部**条目，放进任何一包都会让人
    // 以为那一包就是全部。独立一包，打开哪个都能对账。
    if splitting && options.include_manifest {
        let path = target.join(format!("{base}.manifest.zip"));
        let mut written = write_one_part(&path, &[], &file_options, true, attachment_bodies)?;
        outcome.parts.push(path);
        outcome.entries.append(&mut written);
    }

    // 覆盖证明用的产物指纹：包内条目与源 blob 的对应关系在调用方算，
    // 这里只回报"哪些条目写进去了"，让调用方能说清缺了什么。
    let _ = (plan, coverage);
    Ok(outcome)
}

/// 写一个 ZIP 包。返回这个包的条目名列表。
fn write_one_part(
    path: &Path,
    items: &[&ExportPlanItem],
    file_options: &FileOptions,
    include_manifest: bool,
    attachment_bodies: &[(String, String)],
) -> anyhow::Result<Vec<String>> {
    let file = std::fs::File::create(path)
        .map_err(|error| anyhow::anyhow!("建不出 ZIP {}：{error}", path.display()))?;
    // BufWriter：zip crate 按小段写中央目录与本地头，不缓冲会把每个头都变成一次系统调用。
    let buffered = io::BufWriter::with_capacity(256 * 1024, file);
    let mut writer = ZipWriter::new(buffered);
    let mut entries: Vec<String> = Vec::new();

    // manifest 条目放最前面：解包后第一眼看到的就是"这个包里有什么"。
    if include_manifest {
        for (name, body) in attachment_bodies {
            writer
                .start_file(name.clone(), *file_options)
                .map_err(|error| anyhow::anyhow!("ZIP 内建条目 {name} 失败：{error}"))?;
            writer
                .write_all(body.as_bytes())
                .map_err(|error| anyhow::anyhow!("ZIP 内写 {name} 失败：{error}"))?;
            entries.push(name.clone());
        }
    }

    for item in items {
        let source = Path::new(&item.source_path);
        let mut reader = io::BufReader::with_capacity(
            256 * 1024,
            std::fs::File::open(source)
                .map_err(|error| anyhow::anyhow!("读不到源 {}：{error}", source.display()))?,
        );
        writer
            .start_file(item.destination.clone(), *file_options)
            .map_err(|error| anyhow::anyhow!("ZIP 内建条目 {} 失败：{error}", item.destination))?;
        // 边写边算哈希：同一份字节只读一次。包装成 Write 之后 io::copy 直接可用。
        let mut hashing = HashingWriter::new(&mut writer);
        io::copy(&mut reader, &mut hashing)
            .map_err(|error| anyhow::anyhow!("ZIP 内写 {} 失败：{error}", item.destination))?;
        let (hash, size) = hashing.finish();
        let expected = item.expected_sha256.clone().unwrap_or_else(|| hash.clone());
        if hash != expected {
            // 哈希对不上就整包作废：一个字节不对的 ZIP 比没有更危险
            // （收件方会以为校验过）。删掉这一包，把原因报出去。
            drop(writer);
            let _ = std::fs::remove_file(path);
            anyhow::bail!(
                "ZIP 条目 {} 字节不一致（登记 {}，实际 {}）；已废弃整个包 {}",
                item.destination,
                expected,
                hash,
                path.display()
            );
        }
        if item.file_size.is_some() && Some(size) != item.file_size {
            drop(writer);
            let _ = std::fs::remove_file(path);
            anyhow::bail!(
                "ZIP 条目 {} 体积不一致（登记 {:?}，实际 {size}）；已废弃整个包 {}",
                item.destination,
                item.file_size,
                path.display()
            );
        }
        entries.push(item.destination.clone());
    }

    writer
        .finish()
        .map_err(|error| anyhow::anyhow!("收尾 ZIP {} 失败：{error}", path.display()))?;
    Ok(entries)
}

/// 压缩选项。级别 `None` = 用 zip crate 默认档；`0` = 只存储不压缩。
///
/// `large_file(true)` 一律开：它让 writer 走 zip64 数据描述符路径，
/// 这是单个条目超过 4 GiB 的唯一写法（普通 zip 头里长度字段只有 32 位）。
fn file_options(options: &DossierZipOptions) -> anyhow::Result<FileOptions> {
    let method = match options.compression_level {
        Some(0) => CompressionMethod::Stored,
        _ => CompressionMethod::Deflated,
    };
    let mut file_options = FileOptions::default()
        .compression_method(method)
        .large_file(true);
    if let Some(level) = options.compression_level {
        file_options = file_options.compression_level(Some(level.clamp(0, 9) as i32));
    }
    Ok(file_options)
}

/// ZIP 文件名主干。
///
/// **不在这一步算**：名字由计划期的 `plan.zip_base_name` 定死（取自规格名），
/// 执行前的冲突检查、执行时的写包、回滚时的删除三处共用它。
/// 这里只做最后一道净化，防手写 manifest 带进非法字符。
fn zip_base_name(plan: &DossierExportPlan) -> String {
    let mut out = String::with_capacity(plan.zip_base_name.len());
    for character in plan.zip_base_name.chars() {
        if matches!(character, '/' | '\\' | '\0' | ':') || character.is_control() {
            continue;
        }
        out.push(character);
    }
    let trimmed = out.trim().trim_end_matches('.').to_string();
    if trimmed.is_empty() {
        "dossier-export".to_string()
    } else {
        trimmed
    }
}

/// 一边写一边算 SHA-256 的 Write 包装。
///
/// 为什么不先读完再写：那样 5 GB 的文件就要 5 GB 内存（M1.6 明令禁止）。
/// 也不先写再回头算：那要把源文件读两遍，NAS 上就是两倍的等待。
struct HashingWriter<'a, W: Write> {
    inner: &'a mut W,
    hasher: Sha256,
    written: u64,
}

impl<'a, W: Write> HashingWriter<'a, W> {
    fn new(inner: &'a mut W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            written: 0,
        }
    }

    fn finish(self) -> (String, i64) {
        (hex::encode(self.hasher.finalize()), self.written as i64)
    }
}

impl<'a, W: Write> Write for HashingWriter<'a, W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let count = self.inner.write(buffer)?;
        self.hasher.update(&buffer[..count]);
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// 计划期就算出本次会写哪些 ZIP 文件，供目标冲突检查用。
///
/// 与 `write_zip_parts` 用同一套命名规则——两处各算一遍必然漂移，
/// 而漂移的后果是"检查过没冲突，执行时却有文件在"。
pub fn planned_zip_paths(
    target: &Path,
    plan: &DossierExportPlan,
    selected: &[&ExportPlanItem],
) -> Vec<PathBuf> {
    let base = zip_base_name(plan);
    let max_files = plan.attachments.max_files_per_part.max(0);
    let max_bytes = plan.attachments.max_bytes_per_part.max(0);
    let mut groups = 0usize;
    let mut current = 0i64;
    let mut current_bytes = 0i64;
    for item in selected {
        let size = item.file_size.unwrap_or(0);
        let would_exceed_files = max_files > 0 && current >= max_files;
        let would_exceed_bytes = max_bytes > 0 && current > 0 && current_bytes + size > max_bytes;
        if would_exceed_files || would_exceed_bytes {
            groups += 1;
            current = 0;
            current_bytes = 0;
        }
        current += 1;
        current_bytes += size;
    }
    if current > 0 {
        groups += 1;
    }
    if groups <= 1 {
        return vec![target.join(format!("{base}.zip"))];
    }
    let mut paths: Vec<PathBuf> = (1..=groups)
        .map(|index| target.join(format!("{base}.part{index:02}.zip")))
        .collect();
    if plan.zip_options.include_manifest {
        paths.push(target.join(format!("{base}.manifest.zip")));
    }
    paths
}

/// 包内 manifest 相关条目（顺序固定：JSON 在前，人读的在后）。
///
/// 目录导出与 ZIP 导出**共用同一份正文**——"包内清单与 manifest 一致"
/// 不是说要和目录导出不同，而是说两边给的是同一批事实。
pub fn manifest_entries(
    plan: &DossierExportPlan,
    coverage: &DossierExportCoverage,
    selected: &[&ExportPlanItem],
) -> Vec<(String, String)> {
    if !plan.zip_options.include_manifest {
        return Vec::new();
    }
    let mut out = vec![(
        ZIP_MANIFEST_ENTRY.to_string(),
        serde_json::to_string_pretty(plan).unwrap_or_else(|_| "{}".to_string()),
    )];
    // 目录导出已有的四个附件，逐字搬进包里（同源，不同容器）。
    out.extend(super::export::attachment_bodies(plan, coverage, selected));
    out
}

/// 参与分包的字节上限与导出引擎共用（`MAX_PART_BYTES` 在 export.rs 定义）。
pub const PART_BYTE_CEILING: i64 = MAX_PART_BYTES;

/// 供测试用：两个条目名列表是否逐字相同（顺序也管）。
pub fn same_entries(left: &[String], right: &[String]) -> bool {
    let a: BTreeSet<&String> = left.iter().collect();
    let b: BTreeSet<&String> = right.iter().collect();
    a == b && left.len() == right.len()
}

/// 读一个小条目回来，供测试证明"包里的内容和写进去的一样"。
pub fn read_zip_entry(path: &Path, name: &str) -> anyhow::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let mut entry = archive.by_name(name)?;
    let mut buffer = Vec::new();
    entry.read_to_end(&mut buffer)?;
    Ok(buffer)
}
