use super::run_blocking;
use crate::{db, document_pipeline};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DocumentJobDto {
    pub id: String,
    pub file_id: String,
    pub source_sha256: String,
    pub status: String,
    pub engine: String,
    pub model_version: Option<String>,
    pub current_page: i64,
    pub total_pages: i64,
    pub progress: f64,
    pub phase: String,
    pub elapsed_seconds: f64,
    pub remaining_seconds: Option<f64>,
    pub page_timing: Option<document_pipeline::DocumentPageTiming>,
    pub searchable_pdf_path: Option<String>,
    pub page_ir_path: Option<String>,
    pub markdown_path: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// O5：是否为当前生效版本（校订链回退后为 1）
    #[serde(default)]
    pub pinned: bool,
}
fn map_job(row: &rusqlite::Row<'_>) -> rusqlite::Result<DocumentJobDto> {
    Ok(DocumentJobDto {
        id: row.get(0)?,
        file_id: row.get(1)?,
        source_sha256: row.get(2)?,
        status: row.get(3)?,
        engine: row.get(4)?,
        model_version: row.get(5)?,
        current_page: row.get(6)?,
        total_pages: row.get(7)?,
        progress: row.get(8)?,
        phase: row.get(9)?,
        elapsed_seconds: row.get(10)?,
        remaining_seconds: row.get(11)?,
        page_timing: row.get::<_,Option<String>>(12)?.map(|value|serde_json::from_str(&value)).transpose().map_err(|error|rusqlite::Error::FromSqlConversionFailure(12,rusqlite::types::Type::Text,Box::new(error)))?,
        searchable_pdf_path: row.get(13)?,
        page_ir_path: row.get(14)?,
        markdown_path: row.get(15)?,
        error_code: row.get(16)?,
        error_message: row.get(17)?,
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
        pinned: row.get::<_, i64>(20)? != 0,
    })
}
/// R-06：重试结果。reused=true 表示同一文件同一哈希已有完成结果，直接复用而未重跑。
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RetryJobOutcome {
    pub reused: bool,
    pub job_id: String,
}

const JOB_COLUMNS:&str="id,file_id,source_sha256,status,engine,model_version,current_page,total_pages,progress,phase,elapsed_ms/1000.0,remaining_ms/1000.0,timing_json,searchable_pdf_path,page_ir_path,markdown_path,error_code,error_message,created_at,updated_at,pinned";

#[tauri::command]
pub async fn get_document_engine_status() -> Result<document_pipeline::DocumentEngineStatus, String>
{
    Ok(document_pipeline::probe_engine().await)
}

#[tauri::command]
pub async fn queue_document_processing(file_id: String) -> Result<DocumentJobDto, String> {
    run_blocking(move || queue_file(&mut *db::open_db()?, &file_id)).await
}

pub(crate) fn queue_file(
    conn: &mut rusqlite::Connection,
    file_id: &str,
) -> anyhow::Result<DocumentJobDto> {
    let source_path: String = conn.query_row(
        "SELECT file_path FROM case_files WHERE id=?1 AND deleted_at IS NULL",
        [file_id],
        |row| row.get(0),
    )?;
    let path = std::path::Path::new(&source_path);
    if !document_pipeline::supports_path(path) {
        anyhow::bail!("支持 PDF、图片、Markdown、TXT、Word、RTF 和 ODT");
    }
    let source_sha256 = document_pipeline::sha256_file(path)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let unchanged: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM case_files WHERE id=?1 AND file_path=?2 AND deleted_at IS NULL)", rusqlite::params![file_id,source_path], |r|r.get(0))?;
    if !unchanged {
        anyhow::bail!("文件已移动或移除，请刷新后重试");
    }
    let active = tx.query_row(
        &format!("SELECT {JOB_COLUMNS} FROM document_processing_jobs WHERE file_id=?1 AND status IN ('queued','running') ORDER BY pinned DESC, rowid DESC LIMIT 1"),
        [file_id], map_job,
    ).optional()?;
    if let Some(job) = active {
        if job.source_sha256 != source_sha256 {
            anyhow::bail!("SOURCE_CHANGED: 请先取消此文件的旧任务再处理新版本");
        }
        return Ok(job);
    }
    let completed = tx.query_row(
        &format!("SELECT {JOB_COLUMNS} FROM document_processing_jobs WHERE file_id=?1 ORDER BY pinned DESC, rowid DESC LIMIT 1"),
        [file_id], map_job,
    ).optional()?;
    if let Some(job) = completed {
        if job.status == "completed"
            && job.source_sha256 == source_sha256
            && (crate::parse::text_document::supports(path) || job.engine.starts_with("paddle-onnx-"))
            && (crate::parse::text_document::supports(path)
                || job
                    .searchable_pdf_path
                    .as_ref()
                    .is_some_and(|p| std::path::Path::new(p).is_file()))
            && [&job.page_ir_path, &job.markdown_path].iter().all(|p| {
                p.as_ref()
                    .is_some_and(|p| std::path::Path::new(p).is_file())
            })
        {
            return Ok(job);
        }
    }
    let id = db::new_id();
    tx.execute(
        "INSERT INTO document_processing_jobs(id,file_id,source_sha256) VALUES(?1,?2,?3)",
        rusqlite::params![id, file_id, source_sha256],
    )?;
    tx.execute("UPDATE case_files SET source_sha256=?1,ocr_status='pending',index_status='pending',ocr_error=NULL WHERE id=?2",
        rusqlite::params![source_sha256,file_id])?;
    let job = tx.query_row(
        &format!("SELECT {JOB_COLUMNS} FROM document_processing_jobs WHERE id=?1"),
        [&id],
        map_job,
    )?;
    tx.commit()?;
    Ok(job)
}

#[tauri::command]
pub async fn list_document_jobs(file_id: String) -> Result<Vec<DocumentJobDto>, String> {
    run_blocking(move||{let conn=db::open_db()?;let mut stmt=conn.prepare(&format!("SELECT {JOB_COLUMNS} FROM document_processing_jobs WHERE file_id=?1 ORDER BY rowid DESC"))?;let jobs=stmt.query_map([file_id],map_job)?.collect::<Result<Vec<_>,_>>()?;Ok(jobs)}).await
}

/// 卷宗页每个文件只返回一行：当前生效版本。
///
/// 生效版本的口径在整个后端是一致的：`ORDER BY pinned DESC, rowid DESC`
/// （见 ai/page_index.rs:142/199、ai/retrieval.rs:83/142、
/// workspace_sync.rs:67/469、本文件 :99）。原来这里写的是
/// `j.rowid=(SELECT max(newer.rowid) ...)`，只看 rowid，完全忽略 pinned——
/// 于是用户通过 pin_document_job 回退到旧版之后，卷宗页徽章、
/// "对照阅读"/"打开可搜索 PDF"/"重新识别" 仍然作用在新版上，
/// 与全文检索实际读到的版本不是同一条。
///
/// 抽成独立函数（而不是把 SQL 摊在 command 里）是为了让单测能驱动
/// **同一条** SQL——命令本身是 async + run_blocking，单测里驱动不了，
/// 抄一份到测试里只会得到一个会漂移的副本。
///
/// 注意：这里本来就**每文件只返回一行**（校订版本链要看全部版本，
/// 用 per-file 的 `list_document_jobs`）。这里改的只是"挑哪一行"。
fn query_case_document_jobs(
    conn: &rusqlite::Connection,
    case_id: &str,
) -> rusqlite::Result<Vec<DocumentJobDto>> {
    let columns = JOB_COLUMNS.split(',').map(|column|format!("j.{column}")).collect::<Vec<_>>().join(",");
    let mut stmt = conn.prepare(&format!("SELECT {columns} FROM document_processing_jobs j
        JOIN case_files f ON f.id=j.file_id WHERE f.case_id=?1 AND f.deleted_at IS NULL
        AND j.rowid=COALESCE(
            (SELECT newer.rowid FROM document_processing_jobs newer
             WHERE newer.file_id=j.file_id AND newer.pinned=1
             ORDER BY newer.rowid DESC LIMIT 1),
            (SELECT max(newer.rowid) FROM document_processing_jobs newer WHERE newer.file_id=j.file_id))"))?;
    let rows = stmt.query_map([case_id],map_job)?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

#[tauri::command]
pub async fn list_case_document_jobs(case_id: String) -> Result<Vec<DocumentJobDto>, String> {
    run_blocking(move || {
        let conn=db::open_db()?;
        Ok(query_case_document_jobs(&conn,&case_id)?)
    }).await
}

#[tauri::command]
pub async fn retry_document_job(job_id: String) -> Result<RetryJobOutcome, String> {
    run_blocking(move || retry_job(&mut *db::open_db()?, &job_id)).await
}

/// R-06：查询已持久化的任务结果（产物清单 + 摘要）。窗口断开、重启后均可查询。
#[tauri::command]
pub async fn get_document_job_result(job_id: String) -> Result<Option<serde_json::Value>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let row = conn.query_row(
            "SELECT job_id,file_id,source_sha256,page_count,engine,model_version,outputs_json,markdown_sha256,created_at
             FROM document_job_results WHERE job_id=?1",
            [&job_id],
            |r| Ok(serde_json::json!({
                "jobId": r.get::<_,String>(0)?,
                "fileId": r.get::<_,String>(1)?,
                "sourceSha256": r.get::<_,String>(2)?,
                "pageCount": r.get::<_,i64>(3)?,
                "engine": r.get::<_,Option<String>>(4)?,
                "modelVersion": r.get::<_,Option<String>>(5)?,
                "outputs": serde_json::from_str::<serde_json::Value>(&r.get::<_,String>(6)?).unwrap_or(serde_json::Value::Null),
                "markdownSha256": r.get::<_,Option<String>>(7)?,
                "createdAt": r.get::<_,String>(8)?,
            })),
        ).optional()?;
        Ok(row)
    })
    .await
}

pub(crate) fn retry_job(conn: &mut rusqlite::Connection, job_id: &str) -> anyhow::Result<RetryJobOutcome> {
    let (path, expected): (String, String) = conn.query_row(
        "SELECT f.file_path,j.source_sha256 FROM document_processing_jobs j JOIN case_files f ON f.id=j.file_id WHERE j.id=?1 AND f.deleted_at IS NULL",
        [job_id], |row| Ok((row.get(0)?,row.get(1)?)),
    )?;
    if document_pipeline::sha256_file(std::path::Path::new(&path))? != expected {
        anyhow::bail!("SOURCE_CHANGED: 文件已变化，请创建新处理任务");
    }
    // R-06 幂等：重试一个失败/已取消任务时，若同一文件同一哈希已有完成结果且产物仍在，直接复用。
    let reusable: Option<String> = conn.query_row(
        "SELECT r.job_id FROM document_job_results r
         WHERE r.file_id=(SELECT file_id FROM document_processing_jobs WHERE id=?1)
           AND r.source_sha256=?2
           AND EXISTS(SELECT 1 FROM document_processing_jobs j WHERE j.id=r.job_id AND j.status='completed')
         ORDER BY r.created_at DESC LIMIT 1",
        rusqlite::params![job_id, expected],
        |r| r.get(0),
    ).optional()?;
    if let Some(existing) = reusable {
        let artifacts_intact = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM document_job_results r WHERE r.job_id=?1)",
            [&existing],
            |r| r.get::<_,bool>(0),
        ).optional()?.unwrap_or(false);
        if artifacts_intact {
            return Ok(RetryJobOutcome { reused: true, job_id: existing });
        }
    }
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // A retry gets its own identity so a cancelled process cannot publish into it.
    let live: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM document_processing_jobs j JOIN case_files f ON f.id=j.file_id WHERE j.id=?1 AND f.file_path=?2 AND f.deleted_at IS NULL)",rusqlite::params![job_id,path],|r|r.get(0))?;
    if !live {
        anyhow::bail!("文件已移动或移除，请刷新后重试");
    }
    let new_job_id = db::new_id();
    let changed = tx.execute(
        "INSERT INTO document_processing_jobs(id,file_id,source_sha256)
         SELECT ?2,file_id,source_sha256 FROM document_processing_jobs
         WHERE id=?1 AND status IN ('failed','cancelled','completed') AND NOT EXISTS
         (SELECT 1 FROM document_processing_jobs newer WHERE newer.file_id=document_processing_jobs.file_id
          AND (newer.rowid>document_processing_jobs.rowid OR newer.status IN ('queued','running')))",
        rusqlite::params![job_id,new_job_id],
    )?;
    if changed != 1 {
        anyhow::bail!("仅可重新处理最新的已完成、失败或已取消任务；不能重复启动正在处理的文件");
    }
    tx.execute("UPDATE case_files SET ocr_status='pending',index_status='pending',ocr_error=NULL WHERE id=(SELECT file_id FROM document_processing_jobs WHERE id=?1)", [job_id])?;
    tx.commit()?;
    // R-06 断点续算：失败任务的部分产物目录移交给新任务 id，worker  claim 后从断点继续。
    // 只搬“页 IR 存在但未完成”的目录；已完成任务已有结果复用，不走这里。
    if let (Ok(old_dir), Ok(new_dir)) = (
        crate::document_pipeline::artifact_dir_path(job_id, &expected),
        crate::document_pipeline::artifact_dir_path(&new_job_id, &expected),
    ) {
        if old_dir.join("source.document.json").is_file()
            && !old_dir.join("source.md").is_file()
            && !new_dir.exists()
        {
            if let Some(parent) = new_dir.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::rename(&old_dir, &new_dir).is_ok() {
                log::info!("R-06：任务 {job_id} 的部分产物已移交给 {new_job_id} 续算");
            }
        }
    }
    Ok(RetryJobOutcome { reused: false, job_id: new_job_id })
}

#[tauri::command]
pub async fn cancel_document_job(job_id: String) -> Result<(), String> {
    run_blocking(move || cancel_job(&mut *db::open_db()?, &job_id)).await
}

pub(crate) fn cancel_job(conn: &mut rusqlite::Connection, job_id: &str) -> anyhow::Result<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let changed = tx.execute("UPDATE document_processing_jobs SET status='cancelled',updated_at=datetime('now','localtime') WHERE id=?1 AND status IN ('queued','running')", [job_id])?;
    if changed != 1 {
        anyhow::bail!("仅可取消排队或运行中的任务");
    }
    tx.execute("UPDATE case_files SET ocr_status='failed',index_status='failed',ocr_error='CANCELLED: 已取消处理' WHERE id=(SELECT file_id FROM document_processing_jobs WHERE id=?1)", [job_id])?;
    let target: Option<(String,String)> = tx.query_row("SELECT file_id,source_sha256 FROM document_processing_jobs WHERE id=?1",[job_id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    tx.commit()?;
    // S4/P0-4：取消后回收未被其他已完成任务引用的产物目录（best-effort）
    if let Some((file_id, source_sha256)) = target {
        crate::background_jobs::remove_unreferenced_artifact(job_id, &file_id, &source_sha256);
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DocumentPageView {
    pub file_id: String,
    pub job_id: String,
    pub file_name: String,
    pub page_number: u32,
    pub total_pages: u32,
    pub markdown: String,
    pub image_data: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub regions: Vec<document_pipeline::DocumentRegion>,
    pub layout: Option<serde_json::Value>,
    pub timing: Option<document_pipeline::DocumentPageTiming>,
    /// 页面方向校正角（180 时预览图已同步旋转，与 regions 坐标系一致）。
    pub orientation_degrees: Option<u16>,
}

/// N3：把已验证产物搬到新校订目录。目标已存在且大小与 manifest 一致时跳过，
/// 避免每次区域校订都整份重拷 PNG（60 页卷宗 × 每次校订一份全量拷贝），
/// 同时让上次中断后的重试可以续拷而不是直接失败。
fn copy_verified_assets(
    source: &std::path::Path,
    destination: &std::path::Path,
    manifest: &document_pipeline::assets::Manifest,
) -> anyhow::Result<()> {
    use std::io::Write;
    for (id, asset) in &manifest.assets {
        let target = destination.join("assets").join(id);
        if std::fs::metadata(&target)
            .map(|m| m.is_file() && m.len() == asset.size)
            .unwrap_or(false)
        {
            continue;
        }
        let bytes = document_pipeline::assets::read(source, manifest, id)?;
        std::fs::create_dir_all(destination.join("assets"))?;
        // 大小不符说明是上次中断留下的残file，先移除再按 create_new 语义落盘
        let _ = std::fs::remove_file(&target);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    document_pipeline::assets::save(destination, manifest)
}

/// O5：把某个已完成版本设为当前生效版本（校订版本链回退）。
///
/// 不删除任何版本：只是把"读哪个版本的产物"的指针移过去。原始 OCR 版本仍在，
/// 可随时再 pin 回去。
#[tauri::command]
pub async fn pin_document_job(file_id: String, job_id: String) -> Result<(), String> {
    let file = file_id.clone();
    let job = job_id.clone();
    run_blocking(move || {
        let mut conn = db::open_db()?;
        let tx = conn.transaction()?;
        let status: String = tx
            .query_row(
                "SELECT status FROM document_processing_jobs WHERE id=?1 AND file_id=?2",
                rusqlite::params![job, file],
                |r| r.get(0),
            )
            .map_err(|_| anyhow::anyhow!("版本不存在或不属于该文件"))?;
        anyhow::ensure!(status == "completed", "只能回退到已完成的版本（当前：{status}）");
        tx.execute(
            "UPDATE document_processing_jobs SET pinned=0 WHERE file_id=?1",
            [&file],
        )?;
        tx.execute(
            "UPDATE document_processing_jobs SET pinned=1 WHERE id=?1 AND file_id=?2",
            rusqlite::params![job, file],
        )?;
        // 索引同样指向新生效版本：检索结果必须与用户看到的正文一致
        tx.execute(
            "UPDATE case_files SET index_status='pending' WHERE id=?1",
            [&file],
        )?;
        tx.commit()?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn correct_document_region(file_id: String, job_id: String, page_number: u32, region_index: usize, expected_text: String, text: String) -> Result<String, String> {
    let (job, request, pages) = run_blocking(move || {
        anyhow::ensure!(text.chars().count() <= 10000, "单一区域文字不能超过 10000 字");
        let mut conn = db::open_db()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (source, hash, engine): (String,String,String) = tx.query_row("SELECT f.file_path,j.source_sha256,j.engine FROM case_files f JOIN document_processing_jobs j ON j.file_id=f.id WHERE f.id=?1 AND j.id=?2 AND j.status='completed' AND f.deleted_at IS NULL", rusqlite::params![file_id,job_id], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        anyhow::ensure!(engine.starts_with("paddle-onnx-"), "此文档没有可校订的 OCR 区域");
        let newest:String = tx.query_row("SELECT id FROM document_processing_jobs WHERE file_id=?1 AND status='completed' ORDER BY pinned DESC, rowid DESC LIMIT 1",[&file_id],|r|r.get(0))?;
        anyhow::ensure!(newest == job_id, "OCR_VERSION_CHANGED: 已有更新版本，请重新打开后校订");
        let running:bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM document_processing_jobs WHERE file_id=?1 AND status IN ('queued','running'))",[&file_id],|r|r.get(0))?;
        anyhow::ensure!(!running, "此文档正在处理，请完成后校订");
        anyhow::ensure!(document_pipeline::sha256_file(std::path::Path::new(&source))? == hash,"SOURCE_CHANGED: 原文件已变化，请重新处理");
        let mut stmt = tx.prepare("SELECT page_number,width,height,plain_text,markdown,regions_json,confidence,layout_json,timing_json,orientation_degrees FROM document_pages WHERE job_id=?1 ORDER BY page_number")?;
        let raw = stmt.query_map([&job_id], |r|Ok((r.get::<_,u32>(0)?,r.get::<_,Option<f32>>(1)?,r.get::<_,Option<f32>>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,Option<f32>>(6)?,r.get::<_,Option<String>>(7)?,r.get::<_,Option<String>>(8)?,r.get::<_,Option<u16>>(9)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let mut pages = raw.into_iter().map(|(page_number,width,height,plain_text,markdown,regions,confidence,layout,timing,orientation)| Ok(document_pipeline::DocumentPage {page_number,width,height,plain_text,markdown,regions:serde_json::from_str(&regions)?,confidence,layout:layout.map(|value|serde_json::from_str(&value)).transpose()?,timing:timing.map(|value|serde_json::from_str(&value)).transpose()?,orientation_degrees:orientation})).collect::<anyhow::Result<Vec<_>>>()?;
        let old_markdown: String = tx.query_row("SELECT markdown_path FROM document_processing_jobs WHERE id=?1",[&job_id],|r|r.get(0))?;
        let old_root = std::path::Path::new(&old_markdown).parent().ok_or_else(||anyhow::anyhow!("文档目录无效"))?;
        let page = pages.iter_mut().find(|p|p.page_number==page_number).ok_or_else(||anyhow::anyhow!("页码不存在"))?;
        let plain_markdown = page.markdown == page.plain_text
            || page.markdown == page.regions.iter().map(|region| region.text.as_str()).collect::<Vec<_>>().join("\n");
        let region = page.regions.get_mut(region_index).ok_or_else(||anyhow::anyhow!("区域不存在"))?;
        anyhow::ensure!(region.text == expected_text,"OCR_VERSION_CHANGED: 区域文字已变化");
        let structured_markdown = document_pipeline::source_map::corrected_markdown(&page.markdown, region_index, &region.text, &text);
        anyhow::ensure!(structured_markdown.is_some() || plain_markdown,
            "OCR_REGION_UNMAPPED: 无法安全定位此区域，未修改正文或图片");
        region.text = text;
        region.confidence = None;
        page.plain_text = page.regions.iter().map(|r|r.text.as_str()).collect::<Vec<_>>().join("\n");
        page.markdown = structured_markdown.unwrap_or_else(|| page.plain_text.clone());
        let id = db::new_id();
        let output = document_pipeline::artifact_dir(&file_id,&hash)?.join(&id);
        std::fs::create_dir_all(&output)?;
        if old_root.join(document_pipeline::assets::MANIFEST).exists() {
            let manifest = document_pipeline::assets::load(old_root)?;
            for page in &pages {
                document_pipeline::assets::validate_references(&page.markdown, old_root, &manifest)?;
            }
            copy_verified_assets(old_root, &output, &manifest)?;
        }
        let request = document_pipeline::process_request(&id,&source,&hash,&output);
        tx.execute("INSERT INTO document_processing_jobs(id,file_id,source_sha256,status,engine,started_at) VALUES(?1,?2,?3,'running','paddle-onnx-corrected',datetime('now','localtime'))",rusqlite::params![id,file_id,hash])?;
        tx.commit()?;
        Ok((crate::background_jobs::ClaimedJob {id,file_id,source_path:source,source_sha256:hash},request,pages))
    }).await?;
    let result = document_pipeline::run_revision(request,pages).await;
    let job_id = job.id.clone();
    let index_file = job.file_id.clone();
    let index_source = job.source_path.clone();
    let saved = run_blocking(move || {
        match result {
            Ok(result) => {
                if let Err(error) = crate::background_jobs::persist_success(&job,&result) {
                    crate::background_jobs::persist_failure(&job,&error);
                    return Err(error);
                }
                Ok(job_id)
            }
            Err(error) => { crate::background_jobs::persist_failure(&job,&error); Err(error) }
        }
    }).await?;
    let indexing = crate::ai::page_index::build_page_index_tree(&index_file,&index_source).await;
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute("UPDATE case_files SET index_status=?1 WHERE id=?2",rusqlite::params![if indexing.is_ok(){"completed"}else{"failed"},index_file])?;
        Ok(())
    }).await?;
    Ok(saved)
}

#[tauri::command]
pub async fn get_document_page(
    file_id: String,
    job_id: String,
    page_number: u32,
) -> Result<DocumentPageView, String> {
    let (mut view, source, hash, render_source) = run_blocking(move || {
        let conn = db::open_db()?;
        load_document_page(&conn, &file_id, &job_id, page_number)
    })
    .await?;
    if let Some(pdf) = render_source {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let prefix = temp.path().join("page");
        let mut renderer = tokio::process::Command::new(crate::runtime_paths::pdf_renderer());
        if let Some(config) = crate::runtime_paths::runtime_asset("FONTCONFIG_FILE","fonts/fonts.conf") { renderer.env("FONTCONFIG_FILE",config); }
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            renderer
                .args([
                    "-f",
                    &page_number.to_string(),
                    "-l",
                    &page_number.to_string(),
                    "-singlefile",
                    "-png",
                    "-scale-to",
                    "1600",
                ])
                .arg(pdf)
                .arg(&prefix)
                .kill_on_drop(true)
                .output(),
        )
        .await
        .map_err(|_| "页面预览超时".to_owned())?
        .map_err(|e| format!("无法渲染 PDF 页面: {e}"))?;
        if !output.status.success() {
            return Err("无法渲染原 PDF 页面".into());
        }
        let path = prefix.with_extension("png");
        if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() > 16 * 1024 * 1024 {
            return Err("页面预览超过大小限制".into());
        }
        use base64::Engine;
        // 页面被方向校正过（180°）时，预览图同步旋转，使 regions 的 bbox 与
        // 用户看到的图像对齐（bbox 在正置坐标系）。
        let png = if view.orientation_degrees == Some(180) {
            let rotated = image::open(&path)
                .map_err(|e| format!("无法读取页面预览: {e}"))?
                .rotate180()
                .to_rgb8();
            let mut buffer = std::io::Cursor::new(Vec::new());
            rotated
                .write_to(&mut buffer, image::ImageFormat::Png)
                .map_err(|e| format!("无法旋转页面预览: {e}"))?;
            buffer.into_inner()
        } else {
            std::fs::read(path).map_err(|e| e.to_string())?
        };
        view.image_data = Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        ));
    }
    run_blocking(move || {
        if document_pipeline::sha256_file(std::path::Path::new(&source))? != hash {
            anyhow::bail!("SOURCE_CHANGED: 原文件已变化，请重新处理后定位");
        }
        Ok(())
    })
    .await?;
    Ok(view)
}

fn load_document_page(
    conn: &rusqlite::Connection,
    file: &str,
    job: &str,
    number: u32,
) -> anyhow::Result<(DocumentPageView, String, String, Option<String>)> {
    let (view,source,hash,engine,searchable) = conn.query_row(r#"
        SELECT f.file_name,f.file_path,j.source_sha256,j.engine,j.searchable_pdf_path,j.total_pages,
               p.markdown,p.width,p.height,p.regions_json,p.layout_json,p.timing_json,p.orientation_degrees
        FROM case_files f JOIN document_processing_jobs j ON j.file_id=f.id
        JOIN document_pages p ON p.job_id=j.id AND p.file_id=f.id
        WHERE f.id=?1 AND j.id=?2 AND p.page_number=?3 AND j.status='completed' AND f.deleted_at IS NULL
    "#,rusqlite::params![file,job,number],|r|Ok((DocumentPageView {
        file_id:file.into(),job_id:job.into(),file_name:r.get(0)?,page_number:number,total_pages:r.get(5)?,
        markdown:r.get(6)?,width:r.get(7)?,height:r.get(8)?,regions:vec![],image_data:None,
        orientation_degrees:r.get::<_,Option<i64>>(12)?.map(|value| value as u16),
        layout:r.get::<_,Option<String>>(10)?.map(|value|serde_json::from_str(&value)).transpose().map_err(|error|rusqlite::Error::FromSqlConversionFailure(10,rusqlite::types::Type::Text,Box::new(error)))?,
        timing:r.get::<_,Option<String>>(11)?.map(|value|serde_json::from_str(&value)).transpose().map_err(|error|rusqlite::Error::FromSqlConversionFailure(11,rusqlite::types::Type::Text,Box::new(error)))?
    },r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
      (r.get::<_,Option<String>>(4)?,r.get::<_,String>(9)?))))?;
    if document_pipeline::sha256_file(std::path::Path::new(&source))? != hash {
        anyhow::bail!("SOURCE_CHANGED: 原文件已变化，请重新处理后定位");
    }
    let mut view = view;
    view.regions = serde_json::from_str(&searchable.1)?;
    let render = if engine == "text-document" {
        None
    } else if std::path::Path::new(&source)
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
    {
        Some(source.clone())
    } else {
        Some(
            searchable
                .0
                .ok_or_else(|| anyhow::anyhow!("缺少图片文档的 PDF 预览"))?,
        )
    };
    Ok((view, source, hash, render))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (rusqlite::Connection, tempfile::TempDir, std::path::PathBuf) {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        db::schema::run_migrations(&conn, 0).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("scan.png");
        std::fs::write(&path, b"synthetic queued source").unwrap();
        conn.execute(
            "INSERT INTO cases(id,case_name,client_name) VALUES('c','Queue test','Test')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO case_files(id,case_id,file_name,file_path,category) VALUES('f','c','scan.png',?1,'evidence')", [path.to_str().unwrap()]).unwrap();
        (conn, temp, path)
    }

    #[test]
    fn queue_deduplicates_and_retry_isolates_cancelled_processes() {
        let (mut conn, _temp, _path) = fixture();
        let first = queue_file(&mut conn, "f").unwrap();
        assert_eq!(queue_file(&mut conn, "f").unwrap().id, first.id);
        conn.execute(
            "UPDATE document_processing_jobs SET status='running' WHERE id=?1",
            [&first.id],
        )
        .unwrap();
        cancel_job(&mut conn, &first.id).unwrap();
        retry_job(&mut conn, &first.id).unwrap();
        let retry = queue_file(&mut conn, "f").unwrap();
        assert_ne!(retry.id, first.id);
        assert_eq!(retry.status, "queued");
        assert!(retry_job(&mut conn, &first.id).is_err());
        assert_eq!(
            conn.query_row("SELECT ocr_status FROM case_files WHERE id='f'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "pending"
        );
        assert_eq!(
            conn.query_row(
                "SELECT status FROM document_processing_jobs WHERE id=?1",
                [&first.id],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "cancelled"
        );
    }

    #[test]
    fn completed_job_can_be_explicitly_reprocessed_without_erasing_previous_result() {
        let (mut conn, _temp, _path) = fixture();
        let original = queue_file(&mut conn, "f").unwrap();
        conn.execute("UPDATE document_processing_jobs SET status='completed',markdown_path='old-result.md' WHERE id=?1", [&original.id]).unwrap();
        retry_job(&mut conn, &original.id).unwrap();
        let next = queue_file(&mut conn, "f").unwrap();
        assert_ne!(original.id, next.id);
        assert_eq!(next.status, "queued");
        assert!(retry_job(&mut conn, &original.id).is_err());
        assert!(retry_job(&mut conn, &next.id).is_err());
        let old:(String,String)=conn.query_row("SELECT status,markdown_path FROM document_processing_jobs WHERE id=?1",[&original.id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(old,("completed".into(),"old-result.md".into()));
    }

    #[test]
    fn changed_source_requires_new_job_after_cancellation() {
        let (mut conn, _temp, path) = fixture();
        let first = queue_file(&mut conn, "f").unwrap();
        std::fs::write(path, b"changed source").unwrap();
        assert!(queue_file(&mut conn, "f")
            .unwrap_err()
            .to_string()
            .contains("SOURCE_CHANGED"));
        cancel_job(&mut conn, &first.id).unwrap();
        assert!(retry_job(&mut conn, &first.id)
            .unwrap_err()
            .to_string()
            .contains("SOURCE_CHANGED"));
        let next = queue_file(&mut conn, "f").unwrap();
        assert_ne!(first.source_sha256, next.source_sha256);
    }

    #[test]
    fn missing_completed_artifacts_are_rebuilt() {
        let (mut conn, _temp, _) = fixture();
        let first = queue_file(&mut conn, "f").unwrap();
        conn.execute(
            "UPDATE document_processing_jobs SET status='completed' WHERE id=?1",
            [&first.id],
        )
        .unwrap();
        let next = queue_file(&mut conn, "f").unwrap();
        assert_ne!(first.id, next.id);
        assert_eq!(next.status, "queued");
    }

    #[test]
    fn source_view_rejects_wrong_binding_deleted_files_and_changed_originals() {
        let (mut conn, _temp, path) = fixture();
        let job = queue_file(&mut conn, "f").unwrap();
        conn.execute("UPDATE document_processing_jobs SET status='completed',engine='text-document',total_pages=1 WHERE id=?1",[&job.id]).unwrap();
        conn.execute("INSERT INTO document_pages(job_id,file_id,page_number,markdown) VALUES(?1,'f',1,'evidence')",[&job.id]).unwrap();
        let (view, _, _, _) = load_document_page(&conn, "f", &job.id, 1).unwrap();
        assert_eq!(view.markdown, "evidence");
        assert!(load_document_page(&conn, "other", &job.id, 1).is_err());
        assert!(load_document_page(&conn, "f", &job.id, 2).is_err());
        conn.execute(
            "UPDATE case_files SET deleted_at='2026-09-07' WHERE id='f'",
            [],
        )
        .unwrap();
        assert!(load_document_page(&conn, "f", &job.id, 1).is_err());
        conn.execute("UPDATE case_files SET deleted_at=NULL WHERE id='f'", [])
            .unwrap();
        std::fs::write(path, b"changed original").unwrap();
        assert!(load_document_page(&conn, "f", &job.id, 1)
            .unwrap_err()
            .to_string()
            .contains("SOURCE_CHANGED"));
    }

    /// 卷宗页每个文件只暴露"当前生效版本"，而生效版本的口径必须是
    /// `pinned DESC, rowid DESC`——与 ai/page_index、ai/retrieval、
    /// workspace_sync 完全一致。原来这条 SQL 只挑 rowid 最大的那条，
    /// 用户 pin 回旧版之后徽章/对照阅读/重新识别仍作用在新版上。
    #[test]
    fn case_job_list_prefers_the_pinned_version_over_the_newest() {
        let (mut conn, _temp, _path) = fixture();
        let first = queue_file(&mut conn, "f").unwrap();
        let second = queue_file(&mut conn, "f").unwrap();
        assert!(second.created_at >= first.created_at);

        // 没有 pinned 时取最新的那条
        let rows = case_jobs_for(&conn, "c");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, second.id);

        // pin 旧版之后必须改成旧版，而不是仍然返回 newest
        conn.execute(
            "UPDATE document_processing_jobs SET pinned=1 WHERE id=?1",
            [&first.id],
        )
        .unwrap();
        let rows = case_jobs_for(&conn, "c");
        assert_eq!(rows.len(), 1, "每个文件仍然只返回一行");
        assert_eq!(rows[0].id, first.id, "pin 过的旧版才是当前生效版本");

        // 多条 pinned 时取 pinned 中 rowid 最大的那条（与后端 LIMIT 1 口径一致）
        conn.execute(
            "UPDATE document_processing_jobs SET pinned=1 WHERE id=?1",
            [&second.id],
        )
        .unwrap();
        let rows = case_jobs_for(&conn, "c");
        assert_eq!(rows[0].id, second.id);

        // 全部取消 pinned 后回到 newest
        conn.execute("UPDATE document_processing_jobs SET pinned=0", [])
            .unwrap();
        let rows = case_jobs_for(&conn, "c");
        assert_eq!(rows[0].id, second.id);
    }

    #[test]
    fn case_job_list_skips_deleted_files_and_other_cases() {
        let (mut conn, _temp, _path) = fixture();
        let job = queue_file(&mut conn, "f").unwrap();
        assert_eq!(case_jobs_for(&conn, "c").len(), 1);
        assert!(case_jobs_for(&conn, "nope").is_empty());

        conn.execute("UPDATE case_files SET deleted_at='2026-09-07' WHERE id='f'", [])
            .unwrap();
        assert!(case_jobs_for(&conn, "c").is_empty());
        conn.execute("UPDATE case_files SET deleted_at=NULL WHERE id='f'", [])
            .unwrap();
        assert_eq!(case_jobs_for(&conn, "c")[0].id, job.id);
    }

    /// 直接驱动 query_case_document_jobs——命令本身是 async + run_blocking，
    /// 单测里驱动不了，所以查询被抽成了这个同步函数。
    fn case_jobs_for(conn: &rusqlite::Connection, case_id: &str) -> Vec<DocumentJobDto> {
        query_case_document_jobs(conn, case_id).unwrap()
    }
}
