use super::{backup::calculate_file_sha256, backup::verify_db_file_integrity, run_blocking};
use crate::{db, runtime_paths};
use age::secrecy::SecretString;
use anyhow::{anyhow, bail, Context, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
use zip::{write::FileOptions, ZipArchive, ZipWriter};

#[derive(Serialize, Deserialize)]
struct Root {
    original: PathBuf,
    archived: String,
    /// 这个归档根是不是**导出机器的 documents 根**。
    ///
    /// 恢复时唯一的判据就是它：manifest 里记的是导出机器的路径，跟本机的
    /// documents 根没有半点关系，光靠比对路径永远认不出来（换机器恢复时
    /// 两者必然不同）。认不出来的后果是截图、标注图、便签贴图全部按
    /// `capture_assets.relative_path` 解析到一个空目录——界面表现是
    /// "图片加载失败"，而备份明明是好的。
    ///
    /// `#[serde(default)]`：旧备份没有这个字段，读出来是 false，行为与以前
    /// 一致（该根解包后留在 staging 里），不会因为格式升级而读不了旧档案。
    #[serde(default)]
    documents_root: bool,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    sha256: String,
    size: u64,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    database_key: String,
    roots: Vec<Root>,
    entries: Vec<Entry>,
}

fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn open_keyed(path: &Path, key: &str) -> Result<Connection> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("备份数据库密钥格式无效");
    }
    let conn = Connection::open(path)?;
    conn.execute_batch(&format!(
        "PRAGMA key = \"x'{key}'\"; PRAGMA busy_timeout=5000;"
    ))?;
    Ok(conn)
}

fn tables(conn: &Connection) -> Result<Vec<(String, Vec<String>)>> {
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_list WHERE schema='main' AND type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut result = Vec::new();
    for name in names {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", ident(&name)))?;
        let cols = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        result.push((name, cols));
    }
    Ok(result)
}

fn ident(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn local_reference(destination: &str) -> Option<PathBuf> {
    if destination.starts_with("file:") {
        reqwest::Url::parse(destination).ok()?.to_file_path().ok()
    } else {
        let path = PathBuf::from(destination);
        path.is_absolute().then_some(path)
    }
}

fn reference_source(destination: &str) -> Option<String> {
    if !destination.starts_with("file:") {
        return portable_absolute_path(destination).then(|| destination.to_owned());
    }
    let url = reqwest::Url::parse(destination).ok()?;
    let bytes = url.path().as_bytes();
    let mut decoded = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let path = String::from_utf8(decoded).ok()?;
    if let Some(host) = url.host_str().filter(|host| *host != "localhost") {
        return Some(format!("//{host}{path}"));
    }
    if path.len() >= 4 && path.as_bytes()[2] == b':' {
        Some(path[1..].to_owned())
    } else {
        Some(path)
    }
}

fn markdown_destination(path: &str) -> Option<String> {
    // File URLs avoid Markdown escapes, spaces and parentheses in native paths.
    let path = portable_path(path);
    let mut url = reqwest::Url::parse("file:///").ok()?;
    if let Some(unc) = path.strip_prefix("//") {
        let (host, tail) = unc.split_once('/')?;
        url.set_host(Some(host)).ok()?;
        url.set_path(&format!("/{tail}"));
    } else {
        url.set_path(&path);
    }
    Some(url.to_string().replace('(', "%28").replace(')', "%29"))
}

fn markdown_references(value: &str) -> Vec<(std::ops::Range<usize>, String)> {
    use pulldown_cmark::{Event, LinkType, Parser, Tag};
    let parser = Parser::new(value);
    let mut references: Vec<_> = parser
        .reference_definitions()
        .iter()
        .map(|(_, definition)| (definition.span.clone(), definition.dest.to_string()))
        .collect();
    for (event, range) in parser.into_offset_iter() {
        if let Event::Start(
            Tag::Link {
                link_type: LinkType::Inline,
                dest_url,
                ..
            }
            | Tag::Image {
                link_type: LinkType::Inline,
                dest_url,
                ..
            },
        ) = event
        {
            // Limit the search to the destination part, excluding the visible label.
            if let Some(offset) = value[range.clone()].find("](") {
                references.push((range.start + offset + 2..range.end, dest_url.to_string()));
            }
        }
    }
    references
}

/// 链接目标在原始文本中的精确范围。
///
/// Markdown 解析会把目标里的 `\.` 之类转义还原（点号是合法转义符），因此**不能**
/// 用解析后的目标串回查原始文本——Windows 路径含 `\.`（如 `.tmpXXXX` 临时目录）时
/// 回查必然落空，替换被静默跳过。这里直接按原始语法定位：尖括号形式取 `<` 到 `>`，
/// 裸目标取到空白（标题分隔）或区间结束。
fn raw_destination_span(
    value: &str,
    range: std::ops::Range<usize>,
    destination: &str,
) -> Option<std::ops::Range<usize>> {
    let raw = value.get(range.clone())?;
    // 1) 文本查找优先：区间可能覆盖整个链接或整个引用定义（`[ref]: /path`），
    //    此时目标文本原样出现在区间内，直接定位最稳妥。
    if let Some(offset) = raw.find(destination) {
        return Some(range.start + offset..range.start + offset + destination.len());
    }
    // 2) 语法定位兜底：Windows 路径里的 `\.` 被 Markdown 转义吃掉反斜杠，
    //    解析值与原文对不上，此时按原始语法取目标范围。
    if let Some(rest) = raw.strip_prefix('<') {
        let end = rest.find('>')?;
        return Some(range.start + 1..range.start + 1 + end);
    }
    // 裸目标：到空白（标题分隔）为止；区间末尾若带 ')' 是链接收尾符而非目标内容
    // （目标内的成对括号由 markdown_destination 百分号编码，不会以裸形式出现）。
    let mut end = raw.find(char::is_whitespace).unwrap_or(raw.len());
    if end == raw.len() && raw.ends_with(')') {
        end -= 1;
    }
    Some(range.start..range.start + end)
}

pub(crate) fn relocate_markdown(value: &str, mappings: &[(PathBuf, PathBuf)]) -> String {
    let mut replacements = Vec::new();
    for (range, destination) in markdown_references(value) {
        let Some(span) = raw_destination_span(value, range, &destination) else {
            continue;
        };
        let raw = value[span.clone()].to_string();
        // 两种形式都试：Markdown 转义会吃掉 Windows 路径里的 `\.`（如 `.tmpXXXX`
        // 临时目录），解析后的目标因此匹配不上真实根路径；而带空格的转义目标
        // （`a\ b.pdf`）只有解析后才是合法路径。谁命中映射根就用谁。
        let replacement = [Some(destination.as_str()), Some(raw.as_str())]
            .into_iter()
            .flatten()
            .filter_map(reference_source)
            .find_map(|path| {
                let relocated = relocate_string(&path, mappings);
                if relocated == path {
                    return None;
                }
                Some(if path.starts_with("file:")
                    || relocated.contains(['\\', ' ', '(', ')', '#', '%'])
                {
                    markdown_destination(&relocated)?
                } else {
                    relocated
                })
            });
        if let Some(replacement) = replacement {
            replacements.push((span, replacement));
        }
    }
    replacements.sort_by_key(|a| std::cmp::Reverse(a.0.start));
    let mut result = value.to_string();
    for (range, replacement) in replacements {
        result.replace_range(range, &replacement);
    }
    result
        .split_inclusive('\n')
        .map(|original| {
            let (line, ending) = if let Some(line) = original.strip_suffix("\r\n") {
                (line, "\r\n")
            } else if let Some(line) = original.strip_suffix('\n') {
                (line, "\n")
            } else {
                (original, "")
            };
            if let Some(path) = line.strip_prefix("> 可搜索 PDF：") {
                format!("> 可搜索 PDF：{}{ending}", relocate_string(path, mappings))
            } else {
                original.to_string()
            }
        })
        .collect()
}

/// 收集要进档案的根路径。
///
/// `strict` = 导出时。恢复时（`import_full_backup`）用同一函数给**恢复前保护档案**
/// 挑文件，那时必须宽松：用户来恢复，往往正是因为当前数据已经坏了（外置盘拔了、
/// 临时目录被清掉），原来这里一个 `bail!` 就让整个恢复中止，还报一句
/// "卷宗原件不存在，完整备份已中止"——用户会以为自己的 .casy 包是坏的，
/// 而恰恰是这份包才能救他。宽松模式下缺失只记日志，档案里放还存在的那部分。
fn collect_roots(conn: &Connection, strict: bool) -> Result<Vec<PathBuf>> {
    let running: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM document_processing_jobs WHERE status='running')",
        [],
        |r| r.get(0),
    )?;
    if running {
        bail!("文档处理进行中，请完成或取消后再备份、恢复");
    }
    let mut candidates = BTreeSet::new();
    let documents = runtime_paths::documents_root();
    if documents.exists() {
        candidates.insert(documents);
    }
    let data = runtime_paths::data_root();
    // Include user-created data directories, including earlier restored material, but no runtimes or backups.
    for item in fs::read_dir(&data)? {
        let item = item?;
        let name = item.file_name();
        if ["backups", "bin", "models", "logs", "indexes"]
            .iter()
            .any(|s| name == *s)
            || name.to_string_lossy().starts_with('.')
        {
            continue;
        }
        if item.file_type()?.is_dir() {
            candidates.insert(item.path());
        }
    }
    for (table, cols) in tables(conn)? {
        for col in cols
            .iter()
            .filter(|c| matches!(c.as_str(), "content" | "markdown"))
        {
            let mut stmt = conn.prepare(&format!(
                "SELECT {} FROM {} WHERE typeof({})='text'",
                ident(col),
                ident(&table),
                ident(col)
            ))?;
            for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                for (_, destination) in markdown_references(&row?) {
                    if let Some(path) = local_reference(&destination) {
                        if path.is_file() {
                            candidates.insert(path);
                        } else if strict {
                            bail!("笔记附件不存在，完整备份已中止：{}", path.display());
                        } else {
                            // 恢复路径：宁可少一份附件，也不能让恢复进行不下去。
                            log::warn!("恢复前保护档案跳过缺失的笔记附件: {}", path.display());
                        }
                    }
                }
            }
        }
        for col in cols.iter().filter(|c| c.ends_with("_path")) {
            let mut stmt = conn.prepare(&format!(
                "SELECT {} FROM {} WHERE {} IS NOT NULL",
                ident(col),
                ident(&table),
                ident(col)
            ))?;
            for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                let raw = row?;
                let path = PathBuf::from(&raw);
                if path.is_absolute() && path.exists() {
                    candidates.insert(path);
                }
            }
        }
    }
    // Missing originals must not produce a misleading successful full backup.
    // 恢复路径同样放宽：见 collect_roots 的文档注释。
    let mut stmt = conn.prepare("SELECT file_path FROM case_files WHERE deleted_at IS NULL")?;
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let path = row?;
        if !Path::new(&path).is_file() {
            if strict {
                bail!("卷宗原件不存在，完整备份已中止：{path}");
            }
            log::warn!("恢复前保护档案跳过缺失的卷宗原件: {path}");
        }
    }
    let all: Vec<_> = candidates
        .into_iter()
        .filter(|p| !p.starts_with(data.join("backups")))
        .collect();
    Ok(all
        .iter()
        .filter(|p| {
            !all.iter()
                .any(|parent| parent != *p && p.starts_with(parent))
        })
        .cloned()
        .collect())
}

fn add_file(
    zip: &mut ZipWriter<File>,
    path: &Path,
    name: &str,
    entries: &mut Vec<Entry>,
) -> Result<()> {
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        bail!("备份不支持符号链接，请先将原件归档：{}", path.display());
    }
    if path.is_dir() {
        zip.add_directory(
            format!("{name}/"),
            FileOptions::default().unix_permissions(0o700),
        )?;
        let mut children = fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
        children.sort_by_key(|c| c.file_name());
        for child in children {
            let filename = child
                .file_name()
                .into_string()
                .map_err(|_| anyhow!("文件名不是有效 Unicode"))?;
            add_file(zip, &child.path(), &format!("{name}/{filename}"), entries)?;
        }
    } else {
        if !path.is_file() {
            bail!("不能备份特殊文件：{}", path.display());
        }
        let before = calculate_file_sha256(path)?;
        zip.start_file(
            name,
            FileOptions::default()
                .large_file(true)
                .compression_method(zip::CompressionMethod::Stored)
                .unix_permissions(0o600),
        )?;
        let size = std::io::copy(&mut File::open(path)?, zip)?;
        if calculate_file_sha256(path)? != before {
            bail!(
                "备份时文件发生变化，请关闭外部编辑器后重试：{}",
                path.display()
            );
        }
        entries.push(Entry {
            path: name.to_owned(),
            sha256: before,
            size,
        });
    }
    Ok(())
}

pub fn write_archive(
    conn: &Connection,
    key: &str,
    roots: Vec<PathBuf>,
    dest: &Path,
    password: SecretString,
) -> Result<()> {
    if dest.exists() {
        bail!("目标文件已存在，请选择新文件名");
    }
    // 必须同时挡掉空 parent：`Path::new("backup.casy").parent()` 是 Some("") 而不是
    // None，只判 None 时这里会漏过去，然后 tempdir_in("") 抛一句裸的
    // "No such file or directory"，跟"备份目标目录不可用"没有一点关系。
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| anyhow!("备份目标目录不可用"))?;
    let temp = tempfile::Builder::new()
        .prefix(".casy-backup-")
        .tempdir_in(parent)?;
    private_dir(temp.path())?;
    let snapshot = temp.path().join("database.db");
    conn.execute("VACUUM INTO ?1", [snapshot.to_string_lossy().as_ref()])?;
    verify_db_file_integrity(&snapshot, key)?;
    let mut zip = ZipWriter::new(File::create(temp.path().join("payload.zip"))?);
    let mut manifest = Manifest {
        version: 1,
        database_key: key.to_owned(),
        roots: vec![],
        entries: vec![],
    };
    add_file(&mut zip, &snapshot, "database.db", &mut manifest.entries)?;
    for (index, path) in roots.into_iter().enumerate() {
        if dest.starts_with(&path) || temp.path().starts_with(&path) {
            bail!("请将备份保存到案件和应用数据目录以外的位置");
        }
        let archived = format!("files/{index}");
        add_file(&mut zip, &path, &archived, &mut manifest.entries)?;
        let canonical = path.canonicalize()?;
        // 两个变体都标上同一个角色：恢复时按哪个命中就按哪个落回本机 documents 根。
        let is_documents_root = portable_path(&path.to_string_lossy())
            == portable_path(&runtime_paths::documents_root().to_string_lossy());
        if canonical != path {
            manifest.roots.push(Root {
                original: canonical,
                archived: archived.clone(),
                documents_root: is_documents_root,
            });
        }
        manifest.roots.push(Root {
            original: path,
            archived,
            documents_root: is_documents_root,
        });
    }
    zip.start_file(
        "manifest.json",
        FileOptions::default().unix_permissions(0o600),
    )?;
    serde_json::to_writer(&mut zip, &manifest)?;
    zip.finish()?.sync_all()?;
    let mut encrypted = tempfile::NamedTempFile::new_in(parent)?;
    let mut writer =
        age::Encryptor::with_user_passphrase(password).wrap_output(encrypted.as_file_mut())?;
    std::io::copy(
        &mut File::open(temp.path().join("payload.zip"))?,
        &mut writer,
    )?;
    writer.finish()?;
    encrypted.as_file().sync_all()?;
    encrypted
        .persist_noclobber(dest)
        .map_err(|e| anyhow!("备份保存失败：{}", e.error))?;
    Ok(())
}

fn decrypt_archive(source: &Path, password: SecretString, target: &Path) -> Result<Manifest> {
    private_dir(target)?;
    let identity = age::scrypt::Identity::new(password);
    let decryptor = age::Decryptor::new(File::open(source)?).context("不是有效的 Casy 加密备份")?;
    let mut reader = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|_| anyhow!("备份密码错误或文件损坏"))?;
    let mut payload = tempfile::tempfile()?;
    std::io::copy(&mut reader, &mut payload).context("备份认证失败，文件可能被截断或损坏")?;
    let mut zip = ZipArchive::new(payload)?;
    let mut json = String::new();
    zip.by_name("manifest.json")?
        .take(32 * 1024 * 1024 + 1)
        .read_to_string(&mut json)?;
    if json.len() > 32 * 1024 * 1024 {
        bail!("备份清单过大");
    }
    let manifest: Manifest = serde_json::from_str(&json)?;
    if manifest.version != 1 {
        bail!("不支持此备份版本");
    }
    let mut seen = BTreeSet::new();
    let mut extracted_files = BTreeSet::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let relative = entry
            .enclosed_name()
            .ok_or_else(|| anyhow!("备份包含越界路径"))?
            .to_path_buf();
        if !seen.insert(relative.clone()) {
            bail!("备份包含重复路径");
        }
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            bail!("备份包含符号链接");
        }
        if relative == Path::new("manifest.json") {
            continue;
        }
        if relative != Path::new("database.db") && !relative.starts_with("files") {
            bail!("备份包含未声明的路径");
        }
        let path = target.join(&relative);
        // 导出时记的是 0600/0700（add_file），解包却用自己的 File::options 重建，
        // 于是恢复出来的卷宗按进程 umask 落盘（通常 0644）——共享机器上
        // 案件材料变成全局可读。这里把档案里记的权限读回来用。
        // symlink 那一支已经在上面 bail 掉了，这里只会是普通文件或目录。
        let recorded_mode = entry.unix_mode().map(|m| m & 0o777);
        if entry.is_dir() {
            private_dir(&path)?;
        } else {
            extracted_files.insert(relative.to_string_lossy().replace('\\', "/"));
            private_dir(path.parent().unwrap())?;
            let mut file = File::options().write(true).create_new(true).open(&path)?;
            std::io::copy(&mut entry, &mut file)?;
            file.sync_all()?;
            #[cfg(unix)]
            if let Some(mode) = recorded_mode {
                use std::os::unix::fs::PermissionsExt;
                if let Err(error) = file.set_permissions(fs::Permissions::from_mode(mode)) {
                    log::warn!("恢复 {} 的权限失败: {error}", path.display());
                }
            }
        }
    }
    let mut declared = BTreeSet::new();
    for entry in &manifest.entries {
        let path = Path::new(&entry.path);
        if path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
            || !declared.insert(entry.path.clone())
        {
            bail!("备份文件清单无效");
        }
        let restored = target.join(path);
        if fs::metadata(&restored)?.len() != entry.size
            || calculate_file_sha256(&restored)? != entry.sha256
        {
            bail!("备份文件校验失败：{}", entry.path);
        }
    }
    if declared != extracted_files || !declared.contains("database.db") {
        bail!("备份清单与实际文件不一致");
    }
    for root in &manifest.roots {
        if !portable_absolute_path(&root.original.to_string_lossy())
            || !root.archived.starts_with("files/")
            || Path::new(&root.archived)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            || !target.join(&root.archived).exists()
        {
            bail!("备份目录映射无效");
        }
    }
    verify_db_file_integrity(&target.join("database.db"), &manifest.database_key)?;
    Ok(manifest)
}

// Source roots in an archive belong to the exporting OS, not the restoring OS.
fn portable_absolute_path(value: &str) -> bool {
    let value = value.replace('\\', "/");
    value.starts_with('/')
        || (value.len() >= 3
            && value.as_bytes()[0].is_ascii_alphabetic()
            && &value.as_bytes()[1..3] == b":/")
}

fn portable_path(value: &str) -> String {
    let windows = cfg!(windows) || value.starts_with("\\\\")
        || (value.len() >= 2 && value.as_bytes()[1] == b':');
    let value = if windows { value.replace('\\', "/") } else { value.to_owned() };
    let value = value.strip_prefix("//?/UNC/")
        .map(|tail| format!("//{tail}"))
        .unwrap_or_else(|| value.strip_prefix("//?/").unwrap_or(&value).to_owned());
    value.trim_end_matches('/').to_owned()
}

fn relocate_string(value: &str, mappings: &[(PathBuf, PathBuf)]) -> String {
    let source = portable_path(value);
    let mut roots: Vec<_> = mappings.iter().collect();
    // Nested attachments must not accidentally resolve through a parent mapping.
    roots.sort_by_key(|(old, _)| std::cmp::Reverse(old.as_os_str().len()));
    for (old, new) in roots {
        let old = portable_path(&old.to_string_lossy());
        let prefix = format!("{old}/");
        let suffix = if source == old {
            ""
        } else if let Some(suffix) = source.strip_prefix(&prefix) {
            suffix
        } else {
            continue;
        };
        if suffix.split('/').any(|part| matches!(part, "." | "..")) {
            continue;
        }
        let mut target = new.clone();
        for part in suffix.split('/').filter(|part| !part.is_empty()) {
            target.push(part);
        }
        return target.to_string_lossy().into_owned();
    }
    value.to_owned()
}

fn relocate_json(value: &mut serde_json::Value, mappings: &[(PathBuf, PathBuf)]) {
    match value {
        serde_json::Value::String(s) => *s = relocate_string(s, mappings),
        serde_json::Value::Array(values) => {
            values.iter_mut().for_each(|v| relocate_json(v, mappings))
        }
        serde_json::Value::Object(values) => {
            values.values_mut().for_each(|v| relocate_json(v, mappings))
        }
        _ => {}
    }
}

fn relocate_database(conn: &mut Connection, mappings: &[(PathBuf, PathBuf)]) -> Result<()> {
    let tx = conn.transaction()?;
    for (table, cols) in tables(&tx)? {
        for col in cols {
            // 按 rowid 分批搬，不能一次性把整列读进 Vec：document_pages.plain_text /
            // knowledge_items.content 存的是 OCR 与笔记正文，几千页就是几百 MB 到 GB，
            // 而这一步跑在 run_blocking 的线程上、还持着维护锁——内存吃紧的机器上
            // 会在这里被 OOM kill，而此时库已经换到一半了。
            // 分批同时保证正确性：UPDATE 必须发生在对应 SELECT 语句结束之后
            //（同一张表上边读边写会让扫描跳行或重复），批与批的 rowid 区间不重叠。
            const BATCH: i64 = 500;
            let mut after: i64 = i64::MIN;
            loop {
                let batch: Vec<(i64, String)> = {
                    let mut stmt = tx.prepare(&format!(
                        "SELECT rowid, {} FROM {} WHERE typeof({})='text' AND rowid > ?1 ORDER BY rowid LIMIT {BATCH}",
                        ident(&col),
                        ident(&table),
                        ident(&col)
                    ))?;
                    let rows = stmt
                        .query_map([after], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    after = rows.last().map(|(id, _)| *id).unwrap_or(after);
                    rows
                };
                if batch.is_empty() {
                    break;
                }
                for (id, old) in batch {
                    let mut new = relocate_string(&old, mappings);
                    if new == old && matches!(col.as_str(), "content" | "markdown") {
                        new = relocate_markdown(&old, mappings);
                    }
                    if new == old && (old.starts_with('{') || old.starts_with('[')) {
                        if let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&old) {
                            let before = json.clone();
                            relocate_json(&mut json, mappings);
                            if json != before {
                                new = serde_json::to_string(&json)?;
                            }
                        }
                    }
                    if new != old {
                        tx.execute(
                            &format!(
                                "UPDATE {} SET {}=?1 WHERE rowid=?2",
                                ident(&table),
                                ident(&col)
                            ),
                            rusqlite::params![new, id],
                        )?;
                    }
                }
                if after == i64::MAX {
                    break;
                }
            }
        }
    }
    tx.execute("UPDATE document_processing_jobs SET status='queued',started_at=NULL WHERE status='running'", [])?;
    tx.commit()?;
    let foreign_keys: bool = conn
        .prepare("PRAGMA foreign_key_check")?
        .query([])?
        .next()?
        .is_none();
    if !foreign_keys {
        bail!("恢复数据库存在无效引用");
    }
    Ok(())
}

/// 把解包目录里的一个归档根**补**回它在本机的落点。
///
/// 两条纪律：
///  · **只补不覆盖。** 目标已存在就跳过。恢复不能覆盖用户在备份之后改过的
///    原件——那是他这几天的劳动成果，而档案里那份是备份时的旧版本。
///    （绝对路径本来就指向 staging 里的档案副本，不走这里，所以这条只影响
///    相对路径的资产；它们在同一台机器上恢复时通常已经存在，内容也相同。）
///  · **递归合并，不整目录替换。** documents 下可能已经有本机自己产生的文件，
///    替换会把它们抹掉。
fn materialize_root(source: &Path, destination: &Path) -> Result<()> {
    let children = fs::read_dir(source)?
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("无法读取恢复出来的资料目录 {}", source.display()))?;
    for child in children {
        let target = destination.join(child.file_name());
        if child.file_type()?.is_dir() {
            fs::create_dir_all(&target)?;
            materialize_root(&child.path(), &target)?;
        } else if !target.exists() {
            fs::create_dir_all(target.parent().unwrap())?;
            fs::copy(child.path(), &target)?;
        }
    }
    Ok(())
}

/// 全新资料库里还没有任何表：`open_db_encrypted` 只是建了个空文件，
/// 紧接着 `collect_roots` 查 `document_processing_jobs` 就会以
/// "no such table" 失败。而"恢复到另一台机器/另一个 Documents 目录"
/// 恰恰是这条命令最主要的用途——以前它只在同一台机器上（库已存在）
/// 才能成功，换机器第一次恢复直接报错。
fn ensure_live_schema(conn: &Connection) -> Result<()> {
    let tables: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        [],
        |r| r.get(0),
    )?;
    if tables == 0 {
        db::init_db(conn)?;
    }
    Ok(())
}

pub fn prepare_restore(
    source: &Path,
    password: SecretString,
    target: &Path,
    local_key: &str,
) -> Result<PathBuf> {
    let manifest = decrypt_archive(source, password, target)?;
    // 绝对路径的映射保持原样（documents 根 → target/files/N）：库里存的
    // `case_files.file_path` 之类的绝对路径继续指向档案里那一份，
    // **不碰本机 documents 树里已有的文件**——用户在备份之后改过的原件
    // 不能被一次恢复覆盖掉（webdav_full_backup_test 钉的就是这条）。
    let mappings: Vec<_> = manifest
        .roots
        .iter()
        .map(|r| (r.original.clone(), target.join(&r.archived)))
        .collect();
    // 但**相对路径**的资产（截图、标注派生图、便签贴图）解析不到 staging：
    // `capture_assets.relative_path` 运行时按 `documents_root()` 拼
    // （见 capture_assets::asset_root），而 relocate_database 的
    // relocate_string 按前缀匹配、只改得了绝对路径。于是换机器恢复之后，
    // 这些资产全部指向一个空目录——界面表现是"图片加载失败"，
    // 而备份明明是好的。所以另外把 documents 根这一份**补**回本机
    // documents 根（不覆盖已有文件，见 materialize_root）。
    let documents = runtime_paths::documents_root();
    let supplements: Vec<(PathBuf, PathBuf)> = manifest
        .roots
        .iter()
        // 判据是 manifest 里记的角色，**不是**拿 root.original 和本机 documents 根
        // 比对：前者是导出机器的路径，换机器恢复时两者必然不同，永远匹配不上。
        .filter(|root| root.documents_root)
        .map(|root| (target.join(&root.archived), documents.clone()))
        .collect();
    let database = target.join("database.db");
    let mut conn = open_keyed(&database, &manifest.database_key)?;
    relocate_database(&mut conn, &mappings)?;
    if local_key.len() != 64 || !local_key.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("本地数据库密钥无效");
    }
    conn.execute_batch(&format!(
        "PRAGMA journal_mode=DELETE; PRAGMA rekey = \"x'{local_key}'\";"
    ))?;
    drop(conn);
    verify_db_file_integrity(&database, local_key)?;
    // 补资料放在库改写并自检通过之后：半途失败的话，最坏情况是本机 documents 根
    // 多出几份用不到的文件，而不是"库说在 A、文件在 B"。
    for (staged, destination) in &supplements {
        fs::create_dir_all(destination)?;
        materialize_root(staged, destination)?;
    }
    Ok(database)
}

/// Complete an interrupted atomic database replacement before any connection is opened.
pub fn recover_interrupted_restore() -> Result<()> {
    let live = db::get_db_path();
    let previous = live.with_extension("restore-previous");
    if !live.exists() && previous.exists() {
        fs::rename(&previous, &live)?;
        // 回滚之后旧库的伴生文件才是对的，但 casy.restore-next 是那次中断
        // 留下的整份数据库副本，不清掉就永久占着磁盘（下次恢复又会覆盖写它）。
        // 现在检查点有 busy 守卫、WAL 必然是空的，删伴生文件只是防御性的。
        let _ = fs::remove_file(live.with_extension("restore-next"));
        super::backup::remove_db_sidecars(&live);
    }
    Ok(())
}

#[tauri::command]
pub async fn export_full_backup(destination: String, password: String) -> Result<bool, String> {
    run_blocking(move || {
        if password.chars().count() < 10 {
            bail!("备份密码至少需要 10 个字符");
        }
        let password = SecretString::from(password);
        let _guard = db::enter_maintenance()?;
        let key = db::get_or_create_encryption_key()?;
        let conn = db::open_db_encrypted()?;
        let roots = collect_roots(&conn, true)?;
        write_archive(&conn, &key, roots, Path::new(&destination), password)?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn import_full_backup(source: String, password: String) -> Result<bool, String> {
    run_blocking(move || {
        let password = SecretString::from(password);
        let root = runtime_paths::data_root().join("restored");
        private_dir(&root)?;
        let staging = tempfile::Builder::new()
            .prefix("restore-")
            .tempdir_in(&root)?;
        let key = db::get_or_create_encryption_key()?;
        let restored = prepare_restore(Path::new(&source), password.clone(), staging.path(), &key)?;
        let _guard = db::enter_maintenance()?;
        let conn = db::open_db_encrypted()?;
        // 全新资料库（换机器/换 Documents 目录后第一次恢复）里还没有任何表：
        // open_db_encrypted 只是建了个空文件，紧接着 collect_roots 查
        // document_processing_jobs 就会以 "no such table" 失败。
        // 而"恢复到另一台机器"恰恰是这条命令最主要的用途——以前它只在
        // 同一台机器上（库已存在）才能成功。
        ensure_live_schema(&conn)?;
        let backups = super::backup::backups_dir();
        private_dir(&backups)?;
        let protection = backups.join(format!("pre-restore-{}.casy", uuid::Uuid::new_v4()));
        let mut roots = collect_roots(&conn, false)?;
        // The incoming material is not part of the outgoing database's protection snapshot.
        roots.retain(|p| !p.starts_with(staging.path()) && p != &root);
        if root.exists() {
            for entry in fs::read_dir(&root)? {
                let path = entry?.path();
                if path != staging.path() {
                    roots.push(path);
                }
            }
        }
        write_archive(&conn, &key, roots, &protection, password)?;
        // 与 restore_backup 同一套理由：execute_batch 会把 wal_checkpoint 的
        // busy 标志静默丢掉（rusqlite 对返回行的语句只 step 一次），busy=1 时
        // 旧库的帧一帧都没搬，却照样返回 Ok；换库又只 rename 主文件，
        // -wal/-shm 留在原处，会让新库重放旧库的帧。
        let checkpoint: (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(|e| anyhow::anyhow!("恢复前写入检查点失败: {e}"))?;
        if checkpoint.0 != 0 {
            anyhow::bail!("数据库正被其他程序占用（检查点未完成），已中止恢复；请关闭其他数据库工具后重试");
        }
        drop(conn);
        let live = db::get_db_path();
        let next = live.with_extension("restore-next");
        fs::copy(&restored, &next)?;
        File::options().write(true).open(&next)?.sync_all()?;
        let previous = live.with_extension("restore-previous");
        if previous.exists() {
            fs::remove_file(&previous)?;
        }
        fs::rename(&live, &previous)?;
        if let Err(error) = fs::rename(&next, &live) {
            fs::rename(&previous, &live)?;
            // 失败路径不要 keep：TempDir 一 drop 就会自清，否则整份解包出来的
            // 资料会以 restore-XXXXXX 的名字永久留在 <data>/restored/ 下，
            // 而且会被之后每一次恢复的保护档案重新打包一遍（见下面的清理）。
            return Err(error.into());
        }
        // 换库成功，资料从此被新库引用，这时候才值得留住 staging。
        // 每个文件在解包时已经 sync_all 过，"先落盘再换库"的语义没变。
        let kept_staging = staging.keep();
        // 旧库的伴生文件属于被换掉的库：已提交内容在刚才的 protection 档案里，
        // 删掉不丢数据，留着会让新库重放旧帧。回滚路径不能删。
        super::backup::remove_db_sidecars(&live);

        // 与 restore_backup 对称：换完之后再确认一次能解开。原来这里直接
        // Ok(true)，前端跟着 window.location.reload()，而 Rust 进程还活着——
        // 万一换进来的文件读不了，用户得到的是一个打不开的应用，得自己去
        // ~/Library/Application Support/Casy/ 里挖 casy.restore-previous。
        if let Err(error) = super::backup::verify_db_file_integrity(&live, &key) {
            log::error!("完整备份恢复后自检未通过: {error:#}");
            // 回滚本身也可能失败，而失败的回滚绝不能报成"已自动回滚"。
            // 现场的处置（删不删本次解包目录、报什么错）收在
            // abort_after_failed_self_check 里，那里是可测的。
            return Err(abort_after_failed_self_check(
                &live,
                &previous,
                &kept_staging,
                &protection,
                &key,
                &error,
            ));
        }

        // 只保留这一次的 restore-* 目录。原来从不清理：第 2 次恢复会把第 1 次的
        // 副本也当成档案根打进去，第 N 次恢复前要读、要加密 N-1 份完整卷宗——
        // 磁盘无上限增长，恢复一次比一次慢，而这些目录在界面上完全看不见
        // （list_backups 只列 .db）。旧内容都在 pre-restore-*.casy 里，删得。
        prune_superseded_restores(&root, &kept_staging);
        Ok(true)
    })
    .await
}

/// 把恢复前的数据库（`previous`）复制回活动库位置，并确认回滚后的库真的能读。
///
/// 只有返回 `Ok(())` 才表示"活动库已确实回到恢复前状态"。返回 `Err` 时
/// **调用方绝不能声称"已自动回滚"**：那时活动库可能是一份半截文件，用户
/// 看到的界面和磁盘上的状态是两回事。
///
/// 三步都逐一判错，因为三步各自会以不同方式失败：
/// 1. 复制失败（目标被占用、磁盘满、`previous` 根本不是文件）；
/// 2. 落盘失败（sync_all 报错意味着"复制成功"可能只是到了页缓存）；
/// 3. 回滚后自检失败（`previous` 自己就是坏的——它来自上一次被中断的恢复）。
pub fn rollback_to_previous(previous: &Path, live: &Path, key: &str) -> Result<()> {
    if !previous.exists() {
        bail!("恢复前的数据库副本 {:?} 不存在，无法回滚", previous);
    }
    fs::copy(previous, live)
        .map_err(|error| anyhow!("把恢复前的数据库复制回活动位置失败: {error}"))?;
    File::options()
        .write(true)
        .open(live)?
        .sync_all()
        .map_err(|error| anyhow!("回滚后的数据库落盘失败: {error}"))?;
    // 复制回来的旧库不带自己的伴生文件，而磁盘上留着的是**新库**的
    // -wal/-shm（换库只 rename 主文件）。不删就会让旧库去重放新库的帧。
    super::backup::remove_db_sidecars(live);
    super::backup::verify_db_file_integrity(live, key)
        .map_err(|error| anyhow!("回滚后的数据库自检未通过: {error}"))?;
    Ok(())
}

/// 恢复后自检未通过时的收尾。返回的 Err 描述**真实**状态。
///
/// 回滚干净了就明说"已自动回滚"；回滚没成就把现场一条条列出来，
/// 并且**不删任何东西**——本次解包出来的资料是用户手里仅存的恢复成果，
/// 删掉它等于把一次失败的恢复升级成一次数据丢失。
pub fn abort_after_failed_self_check(
    live: &Path,
    previous: &Path,
    staging: &Path,
    protection: &Path,
    key: &str,
    cause: &anyhow::Error,
) -> anyhow::Error {
    match rollback_to_previous(previous, live, key) {
        Ok(()) => {
            // 回滚成功且已二次自检：活动库确实回到恢复前状态。本次解包的资料
            // 此时没有任何库引用（换库没成功），用户手里的 .casy 源文件也还在，
            // 所以删得——与"换库成功"路径的理由相同。
            if let Err(error) = fs::remove_dir_all(staging) {
                log::warn!(
                    "回滚后清理本次解包目录 {} 失败: {error}",
                    staging.display()
                );
            }
            anyhow!("恢复后数据库自检失败，已自动回滚至恢复前状态: {cause:#}")
        }
        Err(rollback) => {
            // 回滚本身没成。保留 staging、恢复前的库副本和保护档案，并把真实
            // 状态说清楚。原来这里 `let _ = fs::copy(...)` 之后无条件
            // `remove_dir_all(staging)` 再报"已自动回滚"——复制失败时用户在
            // 一个坏库上继续用，而唯一的恢复资料已经被删掉了。
            log::error!("回滚未成功，保留全部现场: {rollback:#}");
            anyhow!(
                "恢复后数据库自检失败（{cause:#}），自动回滚也未成功（{rollback:#}）。\
                 已保留现场、未删除任何数据：恢复前的数据库 {previous:?}、\
                 本次解包的资料 {staging:?}、恢复前的保护档案 {protection:?}。\
                 请先按上述路径手动恢复数据库，再重启应用。"
            )
        }
    }
}

/// 删掉 `<data>/restored/` 下除 `keep` 之外的 `restore-*` 目录。
///
/// 这些是被同一次恢复取代掉的旧解包副本：换库之后新库只引用 `keep` 这一个，
/// 其余的既没有库引用、也不会再被需要（内容已打进 `pre-restore-*.casy`）。
/// best-effort：单个目录删失败只记日志，不影响刚刚成功的恢复。
fn prune_superseded_restores(root: &Path, keep: &Path) {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            log::warn!("读取 {} 失败，跳过多余恢复副本的清理: {error}", root.display());
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep {
            continue;
        }
        if !path.is_dir() || !entry.file_name().to_string_lossy().starts_with("restore-") {
            continue;
        }
        if let Err(error) = fs::remove_dir_all(&path) {
            log::warn!("清理多余的恢复副本 {} 失败: {error}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const NEW_KEY: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

    #[test]
    fn portable_backup_restores_files_relations_and_paths_under_a_new_key() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("original");
        fs::create_dir_all(original.join("empty-folder")).unwrap();
        let file = original.join("evidence.md");
        fs::write(&file, "第三人、Schadensersatz、français、日本語").unwrap();
        let conn = open_keyed(&temp.path().join("live.db"), KEY).unwrap();
        db::schema::run_migrations(&conn, 0).unwrap();
        conn.execute("INSERT INTO cases(id,case_name,client_name,folder_path) VALUES('c','Restore test','Client',?1)", [original.to_str().unwrap()]).unwrap();
        conn.execute("INSERT INTO case_files(id,case_id,file_name,file_path,category) VALUES('f','c','evidence.md',?1,'evidence')", [file.to_str().unwrap()]).unwrap();
        conn.execute(
            "INSERT INTO settings(key,value) VALUES('restore-test',?1)",
            [serde_json::json!({"nested": [{"path": file}]}).to_string()],
        )
        .unwrap();
        let dest = temp.path().join("backup.casy");
        write_archive(
            &conn,
            KEY,
            vec![original.clone()],
            &dest,
            SecretString::from("test-passphrase-123".to_owned()),
        )
        .unwrap();
        assert!(fs::read(&dest)
            .unwrap()
            .starts_with(b"age-encryption.org/v1"));
        fs::remove_dir_all(&original).unwrap();
        let restored = temp.path().join("fresh-machine");
        let database = prepare_restore(
            &dest,
            SecretString::from("test-passphrase-123".to_owned()),
            &restored,
            NEW_KEY,
        )
        .unwrap();
        assert!(verify_db_file_integrity(&database, KEY).is_err());
        let recovered = open_keyed(&database, NEW_KEY).unwrap();
        let path: String = recovered
            .query_row("SELECT file_path FROM case_files WHERE id='f'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(Path::new(&path).starts_with(&restored));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "第三人、Schadensersatz、français、日本語"
        );
        let case_folder: String = recovered
            .query_row("SELECT folder_path FROM cases WHERE id='c'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(Path::new(&case_folder).join("empty-folder").is_dir());
        let json: String = recovered
            .query_row(
                "SELECT value FROM settings WHERE key='restore-test'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["nested"][0]["path"],
            path
        );
        assert!(recovered
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query([])
            .unwrap()
            .next()
            .unwrap()
            .is_none());
        assert!(prepare_restore(
            &dest,
            SecretString::from("wrong-password".to_owned()),
            &temp.path().join("wrong"),
            NEW_KEY
        )
        .is_err());
        let mut bytes = fs::read(&dest).unwrap();
        bytes.truncate(bytes.len() - 20);
        let truncated = temp.path().join("truncated.casy");
        fs::write(&truncated, bytes).unwrap();
        assert!(prepare_restore(
            &truncated,
            SecretString::from("test-passphrase-123".to_owned()),
            &temp.path().join("truncated"),
            NEW_KEY
        )
        .is_err());
    }

    #[test]
    fn foreign_archive_restores_database_and_attachment_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("source.db");
        let conn = open_keyed(&database, KEY).unwrap();
        db::schema::run_migrations(&conn, 0).unwrap();
        conn.execute_batch(r"INSERT INTO cases(id,case_name,client_name,folder_path)
            VALUES('c','Case','Client','C:\source');
            INSERT INTO case_files(id,case_id,file_name,file_path,category)
            VALUES('f','c','file.txt','C:\source\file.txt','evidence');
            INSERT INTO knowledge_items(id,title,content,category)
            VALUES('k','Note','[file](file:///C:/source/file.txt)','reference');").unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;").unwrap();
        drop(conn);
        let files = temp.path().join("files");
        fs::create_dir_all(&files).unwrap();
        fs::write(files.join("file.txt"), b"original evidence").unwrap();
        let payload = temp.path().join("payload.zip");
        let mut zip = ZipWriter::new(File::create(&payload).unwrap());
        let mut manifest = Manifest {
            version: 1, database_key: KEY.into(),
            roots: vec![Root {
                original: PathBuf::from(r"C:\source"),
                archived: "files/0".into(),
                // 外来档案（另一个 OS 导出的）不标 documents 角色：那个路径在本机
                // 没有对应物，按 staging 处理即可。
                documents_root: false,
            }],
            entries: vec![],
        };
        add_file(&mut zip, &database, "database.db", &mut manifest.entries).unwrap();
        add_file(&mut zip, &files, "files/0", &mut manifest.entries).unwrap();
        zip.start_file("manifest.json", FileOptions::default()).unwrap();
        serde_json::to_writer(&mut zip, &manifest).unwrap();
        zip.finish().unwrap();
        let archive = temp.path().join("foreign.casy");
        let password = SecretString::from("foreign-archive-test".to_owned());
        let mut writer = age::Encryptor::with_user_passphrase(password.clone())
            .wrap_output(File::create(&archive).unwrap()).unwrap();
        std::io::copy(&mut File::open(payload).unwrap(), &mut writer).unwrap();
        writer.finish().unwrap();
        let target = temp.path().join("restored (new)");
        let restored = prepare_restore(&archive, password, &target, NEW_KEY).unwrap();
        let conn = open_keyed(&restored, NEW_KEY).unwrap();
        let path: String = conn.query_row("SELECT file_path FROM case_files WHERE id='f'", [], |r| r.get(0)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"original evidence");
        assert!(Path::new(&path).starts_with(&target));
        let note: String = conn.query_row("SELECT content FROM knowledge_items WHERE id='k'", [], |r| r.get(0)).unwrap();
        let references = markdown_references(&note);
        assert_eq!(local_reference(&references[0].1).unwrap(), PathBuf::from(path));
    }

    #[test]
    fn foreign_source_paths_relocate_to_native_destinations() {
        let temp = tempfile::tempdir().unwrap();
        for original in [r"C:\Users\lawyer\case", r"\\?\C:\Users\lawyer\case", "/Users/lawyer/case", r"\\server\share\case"] {
            assert!(portable_absolute_path(original));
            let mappings = vec![(PathBuf::from(original), temp.path().to_owned())];
            let source = format!("{original}/evidence/file.pdf");
            assert_eq!(relocate_string(&source, &mappings), temp.path().join("evidence").join("file.pdf").to_string_lossy());
            let escape = format!("{original}/../outside.pdf");
            assert_eq!(relocate_string(&escape, &mappings), escape);
            let sibling = format!("{original}-other/file.pdf");
            assert_eq!(relocate_string(&sibling, &mappings), sibling);
        }
        assert!(!portable_absolute_path("C:relative"));
        assert!(!portable_absolute_path("relative/path"));
    }

    #[test]
    fn foreign_markdown_urls_keep_attachments_and_text() {
        let temp = tempfile::tempdir().unwrap();
        let mappings = vec![(PathBuf::from(r"C:\case"), temp.path().join("new (case)"))];
        let original = "[file](file:///C:/case/a%20b.pdf)\n`C:\\case\\a b.pdf`\n";
        let moved = relocate_markdown(original, &mappings);
        let references = markdown_references(&moved);
        assert_eq!(references.len(), 1);
        assert_eq!(local_reference(&references[0].1).unwrap(), temp.path().join("new (case)").join("a b.pdf"));
        assert!(moved.contains("`C:\\case\\a b.pdf`"));
    }

    #[test]
    fn windows_angle_bracket_note_with_escaped_dot_relocates() {
        // Windows 恢复回归：知识条目里的 `<C:\...\.tmpXXXX\...\evidence.md>` 目标。
        // Markdown 解析会把 `\.` 当转义吃掉反斜杠，用解析值回查原始文本必然落空，
        // 链接曾静默保留归档路径（macOS 无反斜杠所以不暴露）。
        let temp = tempfile::tempdir().unwrap();
        let original = r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmp9h6p00\documents";
        let mappings = vec![(PathBuf::from(original), temp.path().to_path_buf())];
        let note = format!(r#"[证据原件](<{original}\591bac49\evidence.md>)"#);
        let moved = relocate_markdown(&note, &mappings);
        let expected = temp.path().join("591bac49").join("evidence.md");
        // 改写后仍是合法 Markdown 链接，且解析到恢复后的路径。
        // 注意：Windows 上改写结果为 file:/// URL 形式（路径含反斜杠时
        // markdown_destination 自动转 URL），所以断言必须走解析而非原始字符串包含。
        let references = markdown_references(&moved);
        assert_eq!(references.len(), 1, "改写后应仍是合法链接: {moved}");
        assert_eq!(
            local_reference(&references[0].1).unwrap(),
            expected,
            "改写后的链接应解析到恢复后的路径: {moved}"
        );
        assert!(!moved.contains(".tmp9h6p00"), "归档路径不应残留: {moved}");
    }

    #[test]
    fn relocation_respects_path_boundaries() {
        let mappings = vec![(PathBuf::from("/old/case"), PathBuf::from("/new/case"))];
        assert_eq!(
            relocate_string("/old/case/file.pdf", &mappings),
            Path::new("/new/case").join("file.pdf").to_string_lossy()
        );
        assert_eq!(
            relocate_string("/old/case-other/file.pdf", &mappings),
            "/old/case-other/file.pdf"
        );
        assert_eq!(
            relocate_string("ordinary case notes", &mappings),
            "ordinary case notes"
        );
    }

    #[test]
    fn markdown_attachments_move_without_rewriting_other_text() {
        let mappings = vec![(PathBuf::from("/old/case"), PathBuf::from("/new/case"))];
        let original="[original](/old/case/evidence.pdf)\n![image](file:///old/case/scan%20one.png)\n[reference][ref]\n\n[ref]: /old/case/citation.pdf\n\n`/old/case/plain text`\n";
        let moved = relocate_markdown(original, &mappings);
        let destinations: Vec<_> = markdown_references(&moved).into_iter()
            .map(|(_, destination)| reference_source(&destination).unwrap()).collect();
        println!("DESTS: {:?}", destinations);
        assert!(destinations.iter().any(|path| portable_path(path) == "/new/case/evidence.pdf"));
        assert!(moved.contains("file:///new/case/scan%20one.png"));
        assert!(destinations.iter().any(|path| portable_path(path) == "/new/case/citation.pdf"));
        assert!(moved.contains("`/old/case/plain text`\n"));
        assert_eq!(
            relocate_markdown("unchanged\n\n", &mappings),
            "unchanged\n\n"
        );
        assert_eq!(
            relocate_markdown("unchanged\r\n\r\n", &mappings),
            "unchanged\r\n\r\n"
        );
    }

    /// 分批搬行的回归：超过一个 batch（500 行）的列必须整列搬完。
    /// 游标逻辑写错一个边界，症状是"安静地漏掉几百行"——恢复出来的笔记里
    /// 一部分链接指向已经不存在的旧路径，没有任何报错。
    #[test]
    fn relocation_visits_every_row_across_batches() {
        let temp = tempfile::tempdir().unwrap();
        let conn = open_keyed(&temp.path().join("live.db"), KEY).unwrap();
        db::schema::run_migrations(&conn, 0).unwrap();
        conn.execute("CREATE TABLE bulk_notes(id INTEGER PRIMARY KEY, body TEXT)", []).unwrap();
        let total = 1200; // > 2 × BATCH
        for i in 0..total {
            conn.execute(
                "INSERT INTO bulk_notes(body) VALUES(?1)",
                [format!("/old/case/evidence-{i}.pdf")],
            )
            .unwrap();
        }
        // 一批非 text 行混在里面：typeof(...)='text' 的过滤要照旧生效。
        conn.execute("INSERT INTO bulk_notes(body) VALUES(NULL)", []).unwrap();

        let mut target = open_keyed(&temp.path().join("moved.db"), KEY).unwrap();
        db::schema::run_migrations(&target, 0).unwrap();
        target.execute("CREATE TABLE bulk_notes(id INTEGER PRIMARY KEY, body TEXT)", []).unwrap();
        for i in 0..total {
            target.execute(
                "INSERT INTO bulk_notes(body) VALUES(?1)",
                [format!("/old/case/evidence-{i}.pdf")],
            )
            .unwrap();
        }
        target.execute("INSERT INTO bulk_notes(body) VALUES(NULL)", []).unwrap();
        relocate_database(&mut target, &[(PathBuf::from("/old/case"), PathBuf::from("/new/case"))]).unwrap();
        let stale: i64 = target

            .query_row(
                "SELECT count(*) FROM bulk_notes WHERE typeof(body)='text' AND body LIKE '%/old/case/%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stale, 0, "还有 {stale} 行停在旧路径上");
        let moved: i64 = target
            .query_row(
                "SELECT count(*) FROM bulk_notes WHERE body LIKE '%/new/case/evidence-%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(moved, total, "搬过来的行数不对");
        let nulls: i64 = target
            .query_row("SELECT count(*) FROM bulk_notes WHERE body IS NULL", [], |r| r.get(0))
            .unwrap();
        assert_eq!(nulls, 1, "非 text 行不该被改动");
    }

    /// 恢复副本积累的回归：只留这一次的 restore-* 目录。
    ///
    /// 原来从不清理，而 collect_roots 会把 <data>/restored 下每一个 restore-*
    /// 都当成档案根——第 2 次恢复要打包第 1 次的整份副本，第 N 次要打包 N-1 份。
    /// 磁盘无上限增长、恢复一次比一次慢，而这些目录在界面上完全看不见。
    #[test]
    fn only_the_current_restore_directory_survives() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("restored");
        fs::create_dir_all(&root).unwrap();
        for name in ["restore-aaa", "restore-bbb", "restore-ccc"] {
            fs::create_dir_all(root.join(name)).unwrap();
            fs::write(root.join(name).join("evidence.md"), b"x").unwrap();
        }
        // 不是 restore- 前缀的目录、以及普通文件，都不能被顺手删掉
        fs::create_dir_all(root.join("staging-keep")).unwrap();
        fs::write(root.join("notes.txt"), b"x").unwrap();

        let keep = root.join("restore-bbb");
        prune_superseded_restores(&root, &keep);

        assert!(keep.join("evidence.md").exists(), "当前这份必须留下");
        assert!(!root.join("restore-aaa").exists(), "被取代的副本要删掉");
        assert!(!root.join("restore-ccc").exists(), "被取代的副本要删掉");
        assert!(root.join("staging-keep").exists(), "无关目录不能动");
        assert!(root.join("notes.txt").exists(), "无关文件不能动");
    }

    /// 目录读不出来时不能炸：清理只是收尾，刚刚成功的恢复不该被它拖失败。
    #[test]
    fn pruning_a_missing_directory_is_not_an_error() {
        let temp = tempfile::tempdir().unwrap();
        prune_superseded_restores(&temp.path().join("nope"), &temp.path().join("nope/keep"));
    }

    // ── 回滚失败路径（P1：回滚误报）──────────────────────────────────────
    //
    // 这一族测试钉住的是同一件事：**回滚没做成就不许说"已自动回滚"**。
    // 修前的写法是 `let _ = fs::copy(&previous, &live);` 之后无条件
    // `remove_dir_all(staging)` 再 bail "已自动回滚至恢复前状态"——复制失败时
    // 用户在坏库上继续用，而唯一的恢复资料已经被删掉了。

    /// 一份能解开、能过自检的旧库，用来当"恢复前状态"。
    fn healthy_previous(path: &Path) {
        let conn = open_keyed(path, KEY).unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn.execute(
            "INSERT INTO cases(id,case_name,client_name) VALUES('c','恢复前的案件','客户')",
            [],
        )
        .unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")
            .unwrap();
    }

    /// 故障注入 1：`previous` 不是文件（目标被占用/权限被改时的同构故障），
    /// 复制必然失败。此时**不能**碰活动库——它已经是一份坏文件了，再覆盖
    /// 一次只会把现场也毁掉。
    #[test]
    fn a_rollback_copy_failure_leaves_the_live_file_alone_and_says_so() {
        let temp = tempfile::tempdir().unwrap();
        let previous = temp.path().join("casy.restore-previous");
        fs::create_dir_all(&previous).unwrap();
        let live = temp.path().join("casy.db");
        fs::write(&live, b"swapped-in db that cannot be opened").unwrap();

        let error = rollback_to_previous(&previous, &live, KEY).unwrap_err();

        assert!(
            error.to_string().contains("复制回活动位置失败"),
            "错误必须说清是复制失败：{error}"
        );
        assert_eq!(fs::read(&live).unwrap(), b"swapped-in db that cannot be opened", "活动库不能被再动");
    }

    /// 故障注入 2：复制成功了，但 `previous` 自己就是坏的（它可能来自上一次
    /// 被中断的恢复）。回滚后必须再自检一次，不能复制完就宣布成功。
    #[test]
    fn a_corrupt_previous_file_fails_the_post_rollback_self_check() {
        let temp = tempfile::tempdir().unwrap();
        let previous = temp.path().join("casy.restore-previous");
        fs::write(&previous, b"not a sqlcipher database at all").unwrap();
        let live = temp.path().join("casy.db");
        fs::write(&live, b"swapped-in db that cannot be opened").unwrap();

        let error = rollback_to_previous(&previous, &live, KEY).unwrap_err();

        assert!(
            error.to_string().contains("回滚后的数据库自检未通过"),
            "复制成功但库读不了，必须报自检失败：{error}"
        );
    }

    /// `previous` 根本不存在时是显式错误，不是静默 Ok。
    #[test]
    fn a_missing_previous_file_cannot_be_rolled_back() {
        let temp = tempfile::tempdir().unwrap();
        let live = temp.path().join("casy.db");
        fs::write(&live, b"swapped-in db that cannot be opened").unwrap();
        let error = rollback_to_previous(&temp.path().join("absent"), &live, KEY).unwrap_err();
        assert!(error.to_string().contains("不存在，无法回滚"), "{error}");
    }

    /// 正向：旧库健康时回滚真的把活动库换回去了，且过得了自检。
    #[test]
    fn a_healthy_previous_file_rolls_back_and_passes_the_self_check() {
        let temp = tempfile::tempdir().unwrap();
        let previous = temp.path().join("casy.restore-previous");
        healthy_previous(&previous);
        let live = temp.path().join("casy.db");
        fs::write(&live, b"swapped-in db that cannot be opened").unwrap();
        // 新库留下的伴生文件必须被清掉，否则旧库会重放新库的帧
        fs::write(temp.path().join("casy.db-wal"), b"stale frames").unwrap();

        rollback_to_previous(&previous, &live, KEY).unwrap();

        assert!(verify_db_file_integrity(&live, KEY).is_ok());
        assert!(!temp.path().join("casy.db-wal").exists(), "伴生文件要删");
        let conn = open_keyed(&live, KEY).unwrap();
        let name: String = conn
            .query_row("SELECT case_name FROM cases WHERE id='c'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "恢复前的案件");
    }

    /// 核心断言：回滚失败时，**本次解包的资料、恢复前的库副本、保护档案
    /// 一个都不能删**，并且报错里绝不能出现"已自动回滚"。
    #[test]
    fn a_failed_rollback_keeps_every_scene_and_never_claims_it_rolled_back() {
        let temp = tempfile::tempdir().unwrap();
        let staging = temp.path().join("restore-abc");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("database.db"), b"unpacked database").unwrap();
        fs::write(staging.join("evidence.md"), b"unpacked evidence").unwrap();
        let previous = temp.path().join("casy.restore-previous");
        fs::create_dir_all(&previous).unwrap(); // 复制必然失败
        let protection = temp.path().join("pre-restore-x.casy");
        fs::write(&protection, b"protection archive").unwrap();
        let live = temp.path().join("casy.db");
        fs::write(&live, b"swapped-in db that cannot be opened").unwrap();
        let cause = anyhow!("换进来的文件读不了: file is not a database");

        let error = abort_after_failed_self_check(&live, &previous, &staging, &protection, KEY, &cause);
        let text = error.to_string();

        assert!(text.contains("回滚也未成功"), "必须说回滚没成：{text}");
        assert!(!text.contains("已自动回滚"), "绝不能提示已自动回滚：{text}");
        assert!(text.contains("复制回活动位置失败"), "要带上回滚失败的缘由：{text}");
        // 现场一件不少
        assert!(staging.join("database.db").exists(), "本次解包的资料必须保留");
        assert!(staging.join("evidence.md").exists(), "本次解包的资料必须保留");
        assert!(previous.is_dir(), "恢复前的库副本必须保留");
        assert!(protection.exists(), "保护档案必须保留");
        // 三样东西的路径都要写进错误里，用户才知道去哪儿手工恢复
        assert!(text.contains("restore-abc"), "{text}");
        assert!(text.contains("pre-restore-x.casy"), "{text}");
        assert!(text.contains("casy.restore-previous"), "{text}");
    }

    /// 同一处的另一条故障：复制成功但回滚后自检不过，同样不许删现场。
    #[test]
    fn a_failed_post_rollback_self_check_also_keeps_every_scene() {
        let temp = tempfile::tempdir().unwrap();
        let staging = temp.path().join("restore-def");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("database.db"), b"unpacked database").unwrap();
        let previous = temp.path().join("casy.restore-previous");
        fs::write(&previous, b"corrupt db left by an interrupted restore").unwrap();
        let protection = temp.path().join("pre-restore-y.casy");
        fs::write(&protection, b"protection archive").unwrap();
        let live = temp.path().join("casy.db");
        fs::write(&live, b"swapped-in db that cannot be opened").unwrap();
        let cause = anyhow!("换进来的文件读不了");

        let error = abort_after_failed_self_check(&live, &previous, &staging, &protection, KEY, &cause);
        let text = error.to_string();

        assert!(text.contains("回滚也未成功"), "{text}");
        assert!(text.contains("回滚后的数据库自检未通过"), "{text}");
        assert!(!text.contains("已自动回滚"), "{text}");
        assert!(staging.join("database.db").exists(), "解包资料必须保留");
        assert!(previous.exists(), "恢复前的库副本必须保留");
        assert!(protection.exists(), "保护档案必须保留");
    }

    /// 回滚干净时才删本次解包目录，并且这时才允许说"已自动回滚"。
    #[test]
    fn a_clean_rollback_drops_the_unpacked_data_and_says_it_rolled_back() {
        let temp = tempfile::tempdir().unwrap();
        let staging = temp.path().join("restore-ghi");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("database.db"), b"unpacked database").unwrap();
        let previous = temp.path().join("casy.restore-previous");
        healthy_previous(&previous);
        let protection = temp.path().join("pre-restore-z.casy");
        fs::write(&protection, b"protection archive").unwrap();
        let live = temp.path().join("casy.db");
        fs::write(&live, b"swapped-in db that cannot be opened").unwrap();
        let cause = anyhow!("换进来的文件读不了");

        let error = abort_after_failed_self_check(&live, &previous, &staging, &protection, KEY, &cause);
        let text = error.to_string();

        assert!(text.contains("已自动回滚至恢复前状态"), "{text}");
        assert!(verify_db_file_integrity(&live, KEY).is_ok(), "活动库必须真的回到旧库");
        assert!(!staging.exists(), "回滚干净后本次解包目录可以删");
        assert!(protection.exists(), "保护档案仍然保留（由备份目录自己的策略清理）");
    }
}
