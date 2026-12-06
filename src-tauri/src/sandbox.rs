use crate::config::AppConfig;
use crate::db::{self, now_iso, today_date};
use crate::dossier;
use crate::models::{CreateEventInput, CreateNodeInput};
use crate::organizer::{self, UpsertSyncTargetInput};
use crate::procedures::{self, MatterProfile};
use crate::workbench_db::{
    self, create_quick_todo, record_focus_session, save_journal_note, toggle_daily_pin,
    RecordFocusInput,
};
use anyhow::Result;
use chrono::Duration;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxStatus {
    pub sandbox_mode: bool,
    pub casy_data_dir: String,
    pub db_path: String,
    pub workbench_db_path: String,
    pub reports_dir: String,
    pub mock_dossiers_dir: String,
    pub matters_count: i64,
    pub nodes_count: i64,
    pub dossier_count: i64,
    pub feishu_isolated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxSeedResult {
    pub ok: bool,
    pub matters_count: usize,
    pub nodes_count: usize,
    pub events_count: usize,
    pub dossier_count: usize,
    pub sample_files: Vec<String>,
    pub inbox_sample_path: String,
}

fn ensure_sandbox_active(config: &AppConfig) -> Result<()> {
    if !config.sandbox_mode {
        anyhow::bail!(
            "安全拦截：当前处于正式环境，禁止写入或清空模拟演示数据。请先在「设置 -> 数据与沙盒」开启沙盒演练模式。"
        );
    }
    Ok(())
}

pub fn get_sandbox_status(config: &AppConfig) -> Result<SandboxStatus> {
    let mock_dir = config.casy_data_dir.join("mock_dossiers");
    let (matters_count, nodes_count) = if config.db_path.exists() {
        if let Ok(conn) = db::open_conn(&config.db_path) {
            let m: i64 = conn
                .query_row("SELECT COUNT(*) FROM matters WHERE archived = 0", [], |r| r.get(0))
                .unwrap_or(0);
            let n: i64 = conn
                .query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))
                .unwrap_or(0);
            (m, n)
        } else {
            (0, 0)
        }
    } else {
        (0, 0)
    };

    let dossier_count = if config.workbench_db_path.exists() {
        if let Ok(wb) = workbench_db::open_workbench_conn(&config.workbench_db_path) {
            wb.query_row("SELECT COUNT(*) FROM dossier_entries", [], |r| r.get(0))
                .unwrap_or(0)
        } else {
            0
        }
    } else {
        0
    };

    Ok(SandboxStatus {
        sandbox_mode: config.sandbox_mode,
        casy_data_dir: config.casy_data_dir.to_string_lossy().to_string(),
        db_path: config.db_path.to_string_lossy().to_string(),
        workbench_db_path: config.workbench_db_path.to_string_lossy().to_string(),
        reports_dir: config.reports_dir.to_string_lossy().to_string(),
        mock_dossiers_dir: mock_dir.to_string_lossy().to_string(),
        matters_count,
        nodes_count,
        dossier_count,
        feishu_isolated: config.sandbox_mode,
    })
}

fn remove_sqlite_triplet(db_path: &Path) {
    let _ = fs::remove_file(db_path);
    let wal = Path::new(&format!("{}-wal", db_path.display())).to_path_buf();
    let shm = Path::new(&format!("{}-shm", db_path.display())).to_path_buf();
    let _ = fs::remove_file(wal);
    let _ = fs::remove_file(shm);
}

pub fn clear_sandbox_data(config: &AppConfig) -> Result<SandboxStatus> {
    ensure_sandbox_active(config)?;
    remove_sqlite_triplet(&config.db_path);
    remove_sqlite_triplet(&config.workbench_db_path);
    let mock_dir = config.casy_data_dir.join("mock_dossiers");
    if mock_dir.exists() {
        let _ = fs::remove_dir_all(&mock_dir);
    }
    let cases_dir = config.casy_data_dir.join("cases");
    if cases_dir.exists() {
        let _ = fs::remove_dir_all(&cases_dir);
    }
    let _ = fs::create_dir_all(&config.casy_data_dir);
    let _ = db::open_conn(&config.db_path)?;
    let _ = workbench_db::open_workbench_conn(&config.workbench_db_path)?;
    get_sandbox_status(config)
}

/// Builds a valid minimal PDF-1.4 document with readable ASCII legal header text.
fn build_minimal_pdf_bytes(lines: &[&str]) -> Vec<u8> {
    let mut stream = String::from("BT\n/F1 14 Tf\n56 750 Td\n18 TL\n");
    for (idx, line) in lines.iter().enumerate() {
        let escaped = line
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        if idx == 0 {
            stream.push_str(&format!("({escaped}) Tj\n"));
        } else {
            stream.push_str(&format!("T* ({escaped}) Tj\n"));
        }
    }
    stream.push_str("ET\n");
    let stream_bytes = stream.as_bytes();

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets = Vec::new();
    let push_obj = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, num: usize, body: &[u8]| {
        offs.push(buf.len());
        buf.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
    };

    push_obj(&mut pdf, &mut offsets, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
    push_obj(&mut pdf, &mut offsets, 2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    push_obj(
        &mut pdf,
        &mut offsets,
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        4,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    );

    let mut obj5 = Vec::new();
    obj5.extend_from_slice(format!("<< /Length {} >>\nstream\n", stream_bytes.len()).as_bytes());
    obj5.extend_from_slice(stream_bytes);
    obj5.extend_from_slice(b"endstream");
    push_obj(&mut pdf, &mut offsets, 5, &obj5);

    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", offsets.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n"
        )
        .as_bytes(),
    );
    pdf
}

/// Builds a valid RGBA PNG image (clean rice-paper card with cinnabar seal border) with zero external crates.
fn build_minimal_png_bytes(width: u32, height: u32) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }
    fn adler32(data: &[u8]) -> u32 {
        let mut a: u32 = 1;
        let mut b: u32 = 0;
        for &byte in data {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }
    fn write_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let mut crc_buf = Vec::with_capacity(4 + payload.len());
        crc_buf.extend_from_slice(tag);
        crc_buf.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
    }

    let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    let cx = width as i32 / 2;
    let cy = height as i32 / 2;
    for y in 0..height {
        raw.push(0); // filter type 0
        for x in 0..width {
            let border = x < 4 || x >= width - 4 || y < 4 || y >= height - 4;
            let dx = x as i32 - cx;
            let dy = y as i32 - cy;
            let dist2 = dx * dx + dy * dy;
            let in_seal = dist2 <= 22 * 22;
            let (r, g, b, a) = if border {
                (147u8, 60u8, 46u8, 255u8)
            } else if in_seal && dist2 >= 17 * 17 {
                (147u8, 60u8, 46u8, 255u8)
            } else if in_seal {
                (244u8, 226u8, 216u8, 255u8)
            } else {
                (252u8, 246u8, 232u8, 255u8)
            };
            raw.extend_from_slice(&[r, g, b, a]);
        }
    }

    // Wrap raw scanlines in uncompressed zlib stream (RFC 1950 + stored DEFLATE blocks)
    let mut zlib = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (idx, ch) in chunks.iter().enumerate() {
        let is_last = if idx + 1 == chunks.len() { 1u8 } else { 0u8 };
        let len = ch.len() as u16;
        let nlen = !len;
        zlib.push(is_last);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&nlen.to_le_bytes());
        zlib.extend_from_slice(ch);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // RGBA
    ihdr.push(0);
    ihdr.push(0);
    ihdr.push(0);
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &zlib);
    write_chunk(&mut png, b"IEND", &[]);
    png
}

fn seed_organizer_and_bilingual_sandbox(
    wb: &Connection,
    pepin: &Connection,
    config: &AppConfig,
    pdf_stub: &[u8],
    png_stub: &[u8],
) -> Result<()> {
    let mock_dir = config.casy_data_dir.join("mock_dossiers");
    let messy_dir = mock_dir.join("待整卷散乱收件夹");
    let xl103_master = mock_dir.join("星澜光电_XL103_双语主卷宗");
    let firm_share_dir = mock_dir.join("律所共享盘_FirmShare_XL103");
    let client_en_dir = mock_dir.join("客户英文交付_ClientEN_XL103");
    fs::create_dir_all(&messy_dir)?;
    fs::create_dir_all(&xl103_master)?;
    fs::create_dir_all(firm_share_dir.join("01 官方文书"))?;
    fs::create_dir_all(&client_en_dir)?;

    // 1. Messy loose inbox folder (~8 typical legal desktop/WeChat files for Arrayo Tidy Demo)
    let _ = fs::write(messy_dir.join("微信图片_20261202_庭审举证通知(1).png"), png_stub);
    let _ = fs::write(
        messy_dir.join("Screenshot 2026-12-03 XL-101 侵权比对补充.png"),
        png_stub,
    );
    let _ = fs::write(
        messy_dir.join("XL-103_Invalidation_Memo_EN_final_FINAL(1).txt"),
        "Matter: XL-103\nDate: 2026-11-28\nEnglish memorandum on administrative litigation strategy.\n",
    );
    let _ = fs::write(
        messy_dir.join("复制副本_XL-103英文备忘录.txt"),
        "Matter: XL-103\nDate: 2026-11-28\nEnglish memorandum on administrative litigation strategy.\n",
    );
    let _ = fs::write(
        messy_dir.join("未命名_2026.11.29_国知局口审通知(XL-102).txt"),
        "国家知识产权局口头审理通知书\n案件：4W119802 (XL-102)\n发文日期：2026-11-29\n",
    );
    let _ = fs::write(
        messy_dir.join("Scan_0042_证据保全公证书草稿.pdf"),
        pdf_stub,
    );
    let _ = fs::write(
        messy_dir.join("YF-201_Client_Update_BiWeekly_EN_draft.txt"),
        "Matter: YF-201\nDate: 2026-12-01\nClient Bi-Weekly Litigation Status Report (English).\n",
    );
    let _ = fs::write(
        messy_dir.join("2026-12-02_XL-101_已签章代理委托书.pdf"),
        pdf_stub,
    );

    // 2. Bilingual XL-103 master entries (Synced + Outdated + Translation Needed + Internal Draft)
    let f_zh_complaint = xl103_master.join("XL-103_专利行政起诉状_定稿_2026-11-26.pdf");
    let f_en_complaint = xl103_master.join("XL-103_Admin_Complaint_Summary_EN_2026-11-27.txt");
    let f_zh_ev_new = xl103_master.join("XL-103_原告补充证据清单_定稿_2026-12-03.txt");
    let f_en_ev_old = xl103_master.join("XL-103_Supplemental_Exhibit_List_EN_2026-11-20.txt");
    let f_zh_need_en = xl103_master.join("XL-103_向客户汇报答辩要点说明_2026-12-01.txt");
    let f_internal_draft = xl103_master.join("XL-103_合议组攻防内部底稿_draft.txt");

    fs::write(&f_zh_complaint, pdf_stub)?;
    fs::write(
        &f_en_complaint,
        "XL-103 Complaint Executive Summary (EN)\nSynced with Chinese filing 2026-11-26.\n",
    )?;
    fs::write(
        &f_zh_ev_new,
        "XL-103 原告补充证据清单（2026-12-03 新增第4-6项微透镜测试数据）\n",
    )?;
    fs::write(
        &f_en_ev_old,
        "XL-103 Supplemental Exhibit List (EN v1 - missing new items 4-6)\n",
    )?;
    fs::write(
        &f_zh_need_en,
        "XL-103 客户中文摘要：拟呈报口审核心答辩策略，待翻译英文版发客户。\n",
    )?;
    fs::write(
        &f_internal_draft,
        "XL-103 内部策略备忘（仅内部分析，禁止同步至共享盘与客户目录）。\n",
    )?;

    // Mirror target seeds: older version + colleague doc in firm_share
    fs::write(
        firm_share_dir
            .join("01 官方文书")
            .join("XL-103_专利行政起诉状_定稿_2026-11-26.pdf"),
        b"%PDF-1.4\nOlder copy sitting on firm shared folder before latest seal\n",
    )?;
    fs::write(
        firm_share_dir
            .join("01 官方文书")
            .join("XL-103_同事补充检索对比文件清单_2026-12-02.txt"),
        "同事新增上传至共享盘的对比文件 D1-D4 摘要，待拉回 Casy 主卷宗。\n",
    )?;

    let reg_paths = vec![
        f_zh_complaint.to_string_lossy().to_string(),
        f_en_complaint.to_string_lossy().to_string(),
        f_zh_ev_new.to_string_lossy().to_string(),
        f_en_ev_old.to_string_lossy().to_string(),
        f_zh_need_en.to_string_lossy().to_string(),
        f_internal_draft.to_string_lossy().to_string(),
    ];
    let _ = dossier::register_external_files(
        wb,
        Some(pepin),
        &reg_paths,
        "XL-103",
        Some("01 官方文书"),
    )?;

    let xl103_list =
        dossier::list_dossier_entries(wb, Some("XL-103"), None, None, None, None, None)?;
    let find_id = |needle: &str| {
        xl103_list
            .iter()
            .find(|e| e.original_name.contains(needle))
            .map(|e| e.id)
    };
    if let (Some(zh_c), Some(en_c)) = (
        find_id("专利行政起诉状"),
        find_id("Admin_Complaint_Summary_EN"),
    ) {
        let _ = dossier::link_bilingual_pair(wb, zh_c, en_c);
        let _ = wb.execute(
            "UPDATE dossier_entries SET translation_status = 'synced', audience_scope = 'client' WHERE id IN (?1, ?2)",
            params![zh_c, en_c],
        );
    }
    if let (Some(zh_e), Some(en_e)) = (
        find_id("原告补充证据清单"),
        find_id("Supplemental_Exhibit_List_EN"),
    ) {
        let _ = dossier::link_bilingual_pair(wb, zh_e, en_e);
        // Set explicit mtime skew + outdated status so bilingual gap smart view flags it deterministically
        let _ = wb.execute(
            "UPDATE dossier_entries SET file_mtime = '2026-12-03T18:00:00Z', translation_status = 'outdated', audience_scope = 'client' WHERE id = ?1",
            params![zh_e],
        );
        let _ = wb.execute(
            "UPDATE dossier_entries SET file_mtime = '2026-11-20T09:00:00Z', translation_status = 'outdated', audience_scope = 'client' WHERE id = ?1",
            params![en_e],
        );
    }
    if let Some(zh_need) = find_id("向客户汇报答辩要点说明") {
        let _ = wb.execute(
            "UPDATE dossier_entries SET lang_variant = 'ZH', audience_scope = 'client', translation_status = 'needed' WHERE id = ?1",
            params![zh_need],
        );
    }
    if let Some(int_id) = find_id("合议组攻防内部底稿") {
        let _ = wb.execute(
            "UPDATE dossier_entries SET lang_variant = 'ZH', audience_scope = 'internal', stage_folder = '06 往来函件与底稿' WHERE id = ?1",
            params![int_id],
        );
    }

    // Seed 2 mirror sync targets if none exist for XL-103 yet
    let existing_targets = organizer::list_sync_targets(wb).unwrap_or_default();
    if !existing_targets
        .iter()
        .any(|t| t.matter_code == "XL-103" && t.target_role == "firm_share")
    {
        let _ = organizer::upsert_sync_target(
            wb,
            UpsertSyncTargetInput {
                id: None,
                name: "XL-103 律所共享盘案卷夹".into(),
                matter_code: "XL-103".into(),
                target_role: "firm_share".into(),
                source_root_path: xl103_master.to_string_lossy().to_string(),
                target_root_path: firm_share_dir.to_string_lossy().to_string(),
                filter_stage: String::new(),
                filter_pin: String::new(),
                preserve_stage_subdirs: true,
                enabled: true,
            },
        );
    }
    if !existing_targets
        .iter()
        .any(|t| t.matter_code == "XL-103" && t.target_role == "client_en_pack")
    {
        let _ = organizer::upsert_sync_target(
            wb,
            UpsertSyncTargetInput {
                id: None,
                name: "XL-103 海外客户英文交付目录".into(),
                matter_code: "XL-103".into(),
                target_role: "client_en_pack".into(),
                source_root_path: xl103_master.to_string_lossy().to_string(),
                target_root_path: client_en_dir.to_string_lossy().to_string(),
                filter_stage: String::new(),
                filter_pin: String::new(),
                preserve_stage_subdirs: false,
                enabled: true,
            },
        );
    }

    Ok(())
}

/// Seeds 1,200+ realistic mega-dossier entries (with multi-format families, nested dirs,
/// cross-case shared hashes, pin labels, frozen submission batches, saved views,
/// and a simulated offline NAS archive root) inside sandbox mode.
pub fn seed_sandbox_mega_dossier(config: &AppConfig, count: Option<usize>) -> Result<usize> {
    ensure_sandbox_active(config)?;

    // Ensure base sandbox matters exist first so matter matching/UI badges resolve cleanly.
    {
        let pepin = db::open_conn(&config.db_path)?;
        let matter_cnt: i64 = pepin
            .query_row("SELECT COUNT(*) FROM matters WHERE archived = 0", [], |r| r.get(0))
            .unwrap_or(0);
        if matter_cnt == 0 {
            let _ = seed_sandbox_demo_data(config)?;
        }
    }

    let wb = workbench_db::open_workbench_conn(&config.workbench_db_path)?;
    let now = now_iso();
    let total = count.unwrap_or(1200).max(60);
    let offline_count = (total * 15) / 100; // ~180 simulated offline NAS items
    let online_count = total.saturating_sub(offline_count);

    let mock_dir = config.casy_data_dir.join("mock_dossiers");
    let vault_dir = mock_dir.join("mega_local_vault");
    if vault_dir.exists() {
        let _ = fs::remove_dir_all(&vault_dir);
    }
    fs::create_dir_all(&vault_dir)?;
    let nas_virtual_root = "/Volumes/Firm-NAS-Archive/2026_IP_Dossiers";

    // Clean any previously seeded mega-dossier benchmark roots & items so repeated triggers stay clean
    wb.execute(
        "DELETE FROM dossier_collection_items
         WHERE entry_id IN (
             SELECT id FROM dossier_entries
             WHERE root_id IN (SELECT id FROM dossier_roots WHERE kind IN ('mega_bench', 'mega_nas_offline'))
         )",
        [],
    )?;
    wb.execute(
        "DELETE FROM dossier_entries
         WHERE root_id IN (SELECT id FROM dossier_roots WHERE kind IN ('mega_bench', 'mega_nas_offline'))",
        [],
    )?;
    wb.execute(
        "DELETE FROM dossier_roots WHERE kind IN ('mega_bench', 'mega_nas_offline')",
        [],
    )?;
    wb.execute(
        "DELETE FROM dossier_collection_items
         WHERE collection_id IN (SELECT id FROM dossier_collections WHERE name LIKE '[演练]%')",
        [],
    )?;
    wb.execute(
        "DELETE FROM dossier_collections WHERE name LIKE '[演练]%'",
        [],
    )?;
    wb.execute(
        "DELETE FROM dossier_saved_views WHERE name LIKE '[演练]%'",
        [],
    )?;

    let vault_path_str = vault_dir.to_string_lossy().to_string();
    wb.execute(
        "INSERT INTO dossier_roots (label, root_path, kind, default_matter_code, enabled, last_scanned_at)
         VALUES (?1, ?2, 'mega_bench', '', 1, ?3)",
        params!["本地沙盒大卷宗库 (1,000+)", vault_path_str, now],
    )?;
    let online_root_id = wb.last_insert_rowid();

    wb.execute(
        "INSERT INTO dossier_roots (label, root_path, kind, default_matter_code, enabled, last_scanned_at)
         VALUES (?1, ?2, 'mega_nas_offline', '', 1, ?3)",
        params!["事务所 NAS 归档卷宗（模拟离线）", nas_virtual_root, now],
    )?;
    let offline_root_id = wb.last_insert_rowid();

    // Prepare compact valid payloads so clicking online entries previews immediately without lag
    let pdf_stub = build_minimal_pdf_bytes(&[
        "Casy Mega-Dossier Benchmark Document",
        "Fictional Matter Exhibit / Court Notice (Sandbox Only)",
        "Status: Indexed & Preview-Ready",
    ]);
    let png_stub = build_minimal_png_bytes(120, 80);

    let matters = ["XL-101", "XL-102", "XL-103", "YF-201", "HY-301", "QY-401"];
    let dockets = [
        "（2026）沪73知民初1088号",
        "4W119802",
        "（2026）京73行初901号",
        "4W120315",
        "（2026）粤03民初412号",
        "QY-FTO-2026-09",
    ];
    let dir_specs = [
        ("01_官方文书/送达与传票", "01 官方文书", "官方"),
        ("02_代理文书/起诉答辩定稿", "02 代理文书", "原告"),
        ("02_代理文书/历史修订草稿", "02 代理文书", "原告"),
        ("03_证据材料/原告举证_权利要求1-10", "03 证据材料", "原告"),
        ("03_证据材料/被告反证与现有技术/对比文件", "03 证据材料", "被告"),
        ("04_检测与技术分析/公证与实验室检测", "04 检测与技术分析", "原告"),
        ("04_检测与技术分析/质证与比对报告", "04 检测与技术分析", "合议庭"),
        ("05_合同与委托手续/汇报纪要与决议", "05 合同与委托手续", "客户"),
        ("06_往来函件与底稿/专利检索与译文", "06 往来函件与底稿", ""),
    ];
    let nas_dirs = [
        ("历史对比文件库/CNIPA检索包", "06 往来函件与底稿", ""),
        ("涉外公证认证原件归档/2025-2026", "05 合同与委托手续", "原告"),
        ("客户原始设计图纸_CAD与BOM", "03 证据材料", "被请求人"),
    ];
    let topics = [
        "技术特征侵权比对表",
        "微透镜阵列光电模组公证检测记录",
        "无效宣告口头审理代理意见",
        "先用权生产台账及BOM核对",
        "商业秘密研发日志对比报告",
        "自由实施FTO排查备忘录",
        "现有技术对比文件D1译文",
        "质证意见与庭审提问清单",
        "补充证据清单及证明目的",
        "权利要求修改对照稿",
    ];
    let pin_cycle = ["庭审必带", "定稿提交", "核心争点", "待核质证", "原貌保护"];
    let ext_cycle = [
        ("pdf", "pdf"),
        ("docx", "docx"),
        ("txt", "txt"),
        ("csv", "csv"),
        ("png", "png"),
    ];
    let family_variants = [
        ("V1.2_清洁版.docx", "docx", ""),
        ("V1.2_提交定稿.pdf", "pdf", "定稿提交"),
        ("V1.2_签章扫描件.pdf", "pdf", "庭审必带"),
        ("V1.2_searchable.pdf", "pdf", ""),
    ];

    for (rel, _, _) in dir_specs {
        fs::create_dir_all(vault_dir.join(rel))?;
    }
    fs::create_dir_all(vault_dir.join("00_待归案收件箱"))?;

    let mut online_created_dirs = 0usize;
    let mut xl101_pick_ids: Vec<i64> = Vec::new();
    let mut xl102_pick_ids: Vec<i64> = Vec::new();
    let mut inserted_count = 0usize;

    {
        let tx = wb.unchecked_transaction()?;
        let mut ins = tx.prepare(
            "INSERT INTO dossier_entries (
                source_kind, pepin_file_id, root_id, full_path, parent_rel_dir, original_name, ext,
                size_bytes, file_mtime, sha256, matter_code, secondary_matters, stage_folder, party_role,
                evidence_no, evidence_sort_num, doc_reference_no, form_tags, doc_date, starred, notes,
                path_online, updated_at, pin_label, family_key, version_label, family_detached
             ) VALUES (
                'local_root', NULL, ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17, ?18, ?19,
                ?20, ?21, ?22, ?23, ?24, 0
             )",
        )?;

        let mut i = 0usize;
        while inserted_count < total {
            let is_offline = inserted_count >= online_count;
            let remaining = total - inserted_count;

            // Every 3rd online batch emits a 4-variant multi-format document family when >= 4 slots remain
            if !is_offline && (i % 5 == 0) && remaining >= 4 {
                let m_idx = (i / 5) % matters.len();
                let mc = matters[m_idx];
                let docket = dockets[m_idx];
                let topic = topics[(i / 5) % topics.len()];
                let dir_spec = dir_specs[(i / 5 + 1) % dir_specs.len()];
                let ev_num = ((i / 5) % 85) + 1;
                let ev_no = format!("证据{ev_num}");
                let secondary = if (i / 5) % 4 == 0 {
                    format!("{},{}", matters[(m_idx + 1) % matters.len()], matters[(m_idx + 2) % matters.len()])
                } else {
                    String::new()
                };
                let doc_date = format!("2026-11-{:02}", (ev_num % 28) + 1);

                for (v_idx, (suffix, ext, v_pin)) in family_variants.iter().enumerate() {
                    let fname = format!("{mc}_{topic}_{ev_no}_{suffix}");
                    let fk = dossier::compute_family_key(None, false, mc, docket, &fname);
                    let vl = dossier::extract_version_label(&fname);
                    let fpath = vault_dir.join(dir_spec.0).join(&fname);
                    let full_str = fpath.to_string_lossy().to_string();
                    let sha = if (i / 5) % 7 == 0 && v_idx == 1 {
                        // Intentionally share SHA across cases for cross-case duplicate cluster
                        format!("shared_cluster_{:02}", (i / 5) % 6)
                    } else {
                        format!("mega_sha_{inserted_count:06}_{ext}")
                    };
                    let size_b = if *ext == "pdf" {
                        let _ = fs::write(&fpath, &pdf_stub);
                        (180_000 + inserted_count * 313) as i64
                    } else {
                        let content = format!(
                            "【沙盒大卷宗演示】{fname}\n案件：{mc} | 案号：{docket}\n关联案件：{secondary}\n证据：{ev_no}\n版本：{vl}\n"
                        );
                        let _ = fs::write(&fpath, content.as_bytes());
                        (64_000 + inserted_count * 179) as i64
                    };
                    online_created_dirs += 1;
                    let starred = if v_idx == 2 && (i / 5) % 2 == 0 { 1i64 } else { 0i64 };
                    let form_tags = if *ext == "pdf" && v_idx == 2 {
                        "签章扫描件"
                    } else if *ext == "pdf" && v_idx == 3 {
                        "OCR双层PDF"
                    } else {
                        "电子文书"
                    };

                    ins.execute(params![
                        online_root_id,
                        full_str,
                        dir_spec.0,
                        fname,
                        ext,
                        size_b,
                        format!("{doc_date}T10:{:02}:00Z", inserted_count % 60),
                        sha,
                        mc,
                        secondary,
                        dir_spec.1,
                        dir_spec.2,
                        ev_no,
                        ev_num as i64,
                        docket,
                        form_tags,
                        doc_date,
                        starred,
                        if v_idx == 2 { "沙盒同族定稿签章件" } else { "" },
                        1i64,
                        now,
                        v_pin,
                        fk,
                        vl,
                    ])?;
                    let row_id = tx.last_insert_rowid();
                    if mc == "XL-101" && v_idx == 2 && xl101_pick_ids.len() < 8 {
                        xl101_pick_ids.push(row_id);
                    } else if mc == "XL-102" && v_idx == 1 && xl102_pick_ids.len() < 6 {
                        xl102_pick_ids.push(row_id);
                    }
                    inserted_count += 1;
                }
                i += 1;
                continue;
            }

            // Single entry (either online Vault or offline NAS archive)
            let is_unfiled = !is_offline && (inserted_count % 17 == 0);
            let m_idx = inserted_count % matters.len();
            let mc = if is_unfiled { "" } else { matters[m_idx] };
            let docket = if is_unfiled {
                format!("（2026）待分案收文{}号", (inserted_count % 90) + 1)
            } else {
                dockets[m_idx].to_string()
            };
            let (rel_dir, stage, party) = if is_offline {
                nas_dirs[inserted_count % nas_dirs.len()]
            } else if is_unfiled {
                ("00_待归案收件箱", "03 证据材料", "其他")
            } else {
                dir_specs[inserted_count % dir_specs.len()]
            };

            let topic = topics[inserted_count % topics.len()];
            let (ext, _) = ext_cycle[inserted_count % ext_cycle.len()];
            let ev_num = (inserted_count % 120) + 1;
            let ev_no = if stage == "03 证据材料" && !is_unfiled {
                format!("证据{ev_num}")
            } else {
                String::new()
            };
            let prefix = if mc.is_empty() { "待归案" } else { mc };
            let fname = format!("{prefix}_{topic}_{:04}.{ext}", inserted_count + 1);
            let fk = dossier::compute_family_key(None, false, mc, &docket, &fname);
            let vl = dossier::extract_version_label(&fname);
            let doc_date = format!("2026-10-{:02}", (inserted_count % 28) + 1);
            let pin = if inserted_count % 14 == 0 {
                pin_cycle[(inserted_count / 14) % pin_cycle.len()]
            } else {
                ""
            };
            let starred = if inserted_count % 19 == 0 { 1i64 } else { 0i64 };
            let secondary = if !mc.is_empty() && inserted_count % 16 == 0 {
                matters[(m_idx + 1) % matters.len()].to_string()
            } else {
                String::new()
            };
            let sha = if !mc.is_empty() && inserted_count % 23 == 0 {
                format!("shared_cluster_{:02}", inserted_count % 6)
            } else {
                format!("mega_sha_{inserted_count:06}_{ext}")
            };

            let (root_id_to_use, full_path_str, online_flag) = if is_offline {
                (
                    offline_root_id,
                    format!("{nas_virtual_root}/{rel_dir}/{fname}"),
                    0i64,
                )
            } else {
                let p = vault_dir.join(rel_dir).join(&fname);
                // Keep real disk files bounded cleanly when callers request extreme sizes (>1200)
                if online_created_dirs < 1200 {
                    match ext {
                        "pdf" => {
                            let _ = fs::write(&p, &pdf_stub);
                        }
                        "png" => {
                            let _ = fs::write(&p, &png_stub);
                        }
                        "csv" => {
                            let _ = fs::write(
                                &p,
                                format!("序号,案件,材料名称,证据编号\n1,{mc},{topic},{ev_no}\n").as_bytes(),
                            );
                        }
                        _ => {
                            let _ = fs::write(
                                &p,
                                format!("【沙盒演练卷宗文本】{fname}\n案件：{mc}\n案号：{docket}\n阶段：{stage}\n"),
                            );
                        }
                    }
                    online_created_dirs += 1;
                }
                (online_root_id, p.to_string_lossy().to_string(), 1i64)
            };

            ins.execute(params![
                root_id_to_use,
                full_path_str,
                rel_dir,
                fname,
                ext,
                (45_000 + inserted_count * 257) as i64,
                format!("{doc_date}T09:{:02}:00Z", inserted_count % 60),
                sha,
                mc,
                secondary,
                stage,
                party,
                ev_no,
                if ev_no.is_empty() { 999_999i64 } else { ev_num as i64 },
                docket,
                if ext == "pdf" { "电子文书" } else { "底稿资料" },
                doc_date,
                starred,
                if is_offline { "模拟离线 NAS 历史卷宗（支持重定位恢复）" } else { "" },
                online_flag,
                now,
                pin,
                fk,
                vl,
            ])?;
            let row_id = tx.last_insert_rowid();
            if mc == "XL-101" && !pin.is_empty() && xl101_pick_ids.len() < 8 {
                xl101_pick_ids.push(row_id);
            }
            inserted_count += 1;
            i += 1;
        }
        drop(ins);
        tx.commit()?;
    }

    // Create 2 frozen submission batches & 2 saved views for immediate mega-dossier workflow verification
    if !xl101_pick_ids.is_empty() {
        let _ = dossier::create_collection(
            &wb,
            "[演练] XL-101 第一次庭前证据交换批次",
            "submission",
            "XL-101",
            "沙盒冻存提交快照（签章定稿包）",
            &xl101_pick_ids,
        );
    }
    if !xl102_pick_ids.is_empty() {
        let _ = dossier::create_collection(
            &wb,
            "[演练] 4W119802 无效口审合议组呈递包",
            "hearing_pack",
            "XL-102",
            "沙盒冻存口审核心材料包",
            &xl102_pick_ids,
        );
    }
    let _ = dossier::save_dossier_view(
        &wb,
        "[演练] XL-101 庭审核心同族视图",
        r#"{"matterCode":"XL-101","groupByFamily":true,"sortBy":"evidence"}"#,
    );
    let _ = dossier::save_dossier_view(
        &wb,
        "[演练] 离线 NAS 归档清点",
        r#"{"smartView":"offline","sortBy":"recent"}"#,
    );

    if let Ok(pepin) = db::open_conn(&config.db_path) {
        let _ = seed_organizer_and_bilingual_sandbox(&wb, &pepin, config, &pdf_stub, &png_stub);
    }

    Ok(inserted_count)
}

pub fn seed_sandbox_demo_data(config: &AppConfig) -> Result<SandboxSeedResult> {
    ensure_sandbox_active(config)?;
    let _ = clear_sandbox_data(config)?;

    let pepin = db::open_conn(&config.db_path)?;
    let wb = workbench_db::open_workbench_conn(&config.workbench_db_path)?;

    let today = today_date();
    let d_str = |offset_days: i64| (today + Duration::days(offset_days)).format("%Y-%m-%d").to_string();
    let now = now_iso();

    struct SeedMatter<'a> {
        code: &'a str,
        client: &'a str,
        case_type: &'a str,
        title: &'a str,
        docket: &'a str,
        patent: &'a str,
        forum: &'a str,
        parties: &'a str,
        health: &'a str,
        stage: &'a str,
        owners: &'a str,
        next_steps: &'a str,
    }

    let matters_seed = vec![
        SeedMatter {
            code: "XL-101",
            client: "星澜光电",
            case_type: "民事诉讼",
            title: "星澜光电诉极目电子侵害发明专利权纠纷案",
            docket: "（2026）沪73知民初1088号",
            patent: "ZL202110880012.3",
            forum: "上海知识产权法院",
            parties: "原告：星澜光电科技股份有限公司 / 被告：极目微电子有限公司",
            health: "🔴 临期或受阻",
            stage: "已完成证据保全与庭前勘验，即将提交补充质证意见并进入一审正式开庭。",
            owners: "林知远、陈予安",
            next_steps: "核对微透镜阵列截面电镜比对表，于开庭前3日提交质证摘要。",
        },
        SeedMatter {
            code: "XL-102",
            client: "星澜光电",
            case_type: "专利无效",
            title: "ZL202110880012.3 发明专利无效宣告答辩案",
            docket: "4W119802",
            patent: "ZL202110880012.3",
            forum: "国家知识产权局",
            parties: "专利权人：星澜光电科技股份有限公司 / 请求人：极目微电子有限公司",
            health: "🟡 需关注或待确认",
            stage: "已收到国知局口头审理通知书，正在向客户确认是否采用从属权利要求合并修改方案。",
            owners: "林知远",
            next_steps: "取得客户对权利要求1-3限缩方案的书面确认并提交口审回执。",
        },
        SeedMatter {
            code: "XL-103",
            client: "星澜光电",
            case_type: "行政诉讼",
            title: "微透镜家族专利无效决定确权行政一审案",
            docket: "（2026）京73行初9921号",
            patent: "ZL202010550099.1",
            forum: "北京知识产权法院",
            parties: "原告：曜石光学（境外） / 被告：国家知识产权局 / 第三人：星澜光电",
            health: "🟢 正常推进",
            stage: "作为第三人收悉应诉通知与起诉状副本，适用涉外无住所 30 日意见陈述期。",
            owners: "林知远、周暮云",
            next_steps: "整理原无效审查档案对比文件D1-D4差异对照表。",
        },
        SeedMatter {
            code: "YF-201",
            client: "云帆智造",
            case_type: "行政裁决",
            title: "云帆智造应对工业传感器专利侵权行政处理案",
            docket: "（2026）粤知法裁字第038号",
            patent: "ZL202220112233.9",
            forum: "粤知局专利侵权处理处",
            parties: "请求人：宏图精密 / 被请求人：云帆智造科技公司",
            health: "🔴 临期或受阻",
            stage: "已提出评价报告核查与涉案同族无效中止申请，待提交现场勘验说明。",
            owners: "陈予安",
            next_steps: "立即清理超期勘验备忘录，并人工核对行政裁决15日救济预案。",
        },
        SeedMatter {
            code: "HY-301",
            client: "华曜半导体",
            case_type: "民事诉讼",
            title: "华曜半导体技术秘密二审上诉案",
            docket: "（2026）最高法知民终512号",
            patent: "核心蚀刻工艺秘密",
            forum: "最高人民法院知识产权法庭",
            parties: "上诉人：华曜半导体 / 被上诉人：锐芯材料",
            health: "⚪ 待通知",
            stage: "二审上诉状及答辩状已交换完毕，静默等待最高法排期询问或开庭通知。",
            owners: "林知远",
            next_steps: "持续关注12368电子送达短信与合议庭排期窗口。",
        },
        SeedMatter {
            code: "QY-401",
            client: "清源新材",
            case_type: "检测与诉前专项",
            title: "清源新材储能隔膜出海 FTO 排查与检测专项",
            docket: "QY-FTO-2026-09",
            patent: "CN114002211A 等6族",
            forum: "CNAS 合作实验室 / 客户法务部",
            parties: "委托人：清源新能源材料有限公司",
            health: "🟢 正常推进",
            stage: "已完成3批隔膜样品 XRD 与孔隙率检测，正在编制特征逐一比对矩阵。",
            owners: "周暮云",
            next_steps: "复核实验室原始谱图并向客户出具风险规避设计建议。",
        },
    ];

    for m in &matters_seed {
        pepin.execute(
            "INSERT INTO matters (
                matter_code, client_group, case_type, title, docket_no, patent_no,
                forum, parties, health_status, stage_summary, lead_owners,
                team_members, client_visible, next_steps_summary, archived, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, '团队协作', 1, ?12, 0, ?13, ?13)",
            params![
                m.code,
                m.client,
                m.case_type,
                m.title,
                m.docket,
                m.patent,
                m.forum,
                m.parties,
                m.health,
                m.stage,
                m.owners,
                m.next_steps,
                now
            ],
        )?;
    }

    // 4-track + 2-aux structured procedure profiles
    let profiles = vec![
        MatterProfile {
            matter_code: "XL-101".into(),
            procedure_track: "civil_litigation".into(),
            sub_track: "patent_infringement".into(),
            instance_level: "一审".into(),
            current_phase_key: "evidence_appraisal".into(),
            our_role: "原告".into(),
            our_entities: "星澜光电科技股份有限公司".into(),
            opponent_entities: "极目微电子有限公司".into(),
            third_party_entities: String::new(),
            is_foreign_related: false,
            has_foreign_no_domicile: false,
            poa_status: "已提交一审特别授权".into(),
            patent_type: "发明".into(),
            patent_title: "一种高数值孔径微透镜阵列光学模组".into(),
            priority_or_filing_date: "2021-05-12".into(),
            challenged_claims: "权利要求1、4、7".into(),
            accused_product: "JM-Optic M900 车载模组".into(),
            claim_amount_wan: 850.0,
            reasonable_expenses_wan: 45.0,
            decision_or_ruling_no: String::new(),
            decision_outcome: String::new(),
            stay_status: "未中止（密切盯防并行4W119802）".into(),
            presiding_judge: "沈明远".into(),
            panel_members: "沈明远、许清、技术调查官".into(),
            clerk_name: "赵书敏".into(),
            clerk_contact: "021-50000101".into(),
            filing_date: d_str(-48),
            statutory_trial_limit_date: d_str(132),
            updated_at: now.clone(),
        },
        MatterProfile {
            matter_code: "XL-102".into(),
            procedure_track: "patent_invalidation".into(),
            sub_track: "invention_4w".into(),
            instance_level: "无效审查".into(),
            current_phase_key: "oral_hearing".into(),
            our_role: "专利权人".into(),
            our_entities: "星澜光电科技股份有限公司".into(),
            opponent_entities: "极目微电子有限公司".into(),
            third_party_entities: String::new(),
            patent_type: "发明".into(),
            patent_title: "一种高数值孔径微透镜阵列光学模组".into(),
            challenged_claims: "权利要求1-8".into(),
            decision_or_ruling_no: "4W119802".into(),
            filing_date: d_str(-35),
            statutory_trial_limit_date: d_str(90),
            updated_at: now.clone(),
            ..Default::default()
        },
        MatterProfile {
            matter_code: "XL-103".into(),
            procedure_track: "admin_litigation".into(),
            sub_track: "cnipa_validity".into(),
            instance_level: "一审".into(),
            current_phase_key: "response_3rd".into(),
            our_role: "第三人".into(),
            our_entities: "星澜光电科技股份有限公司".into(),
            opponent_entities: "国家知识产权局".into(),
            third_party_entities: "曜石光学株式会社".into(),
            is_foreign_related: true,
            has_foreign_no_domicile: true,
            poa_status: "涉外手续齐备".into(),
            patent_type: "发明".into(),
            patent_title: "衍射光栅镀膜结构".into(),
            decision_or_ruling_no: "第567890号无效决定".into(),
            presiding_judge: "杨正衡".into(),
            clerk_contact: "010-80000103".into(),
            filing_date: d_str(-18),
            statutory_trial_limit_date: d_str(162),
            updated_at: now.clone(),
            ..Default::default()
        },
        MatterProfile {
            matter_code: "YF-201".into(),
            procedure_track: "admin_ruling".into(),
            sub_track: "infringement_ruling".into(),
            instance_level: "行政处理".into(),
            current_phase_key: "inspection".into(),
            our_role: "被请求人".into(),
            our_entities: "云帆智造科技公司".into(),
            opponent_entities: "宏图精密仪器公司".into(),
            patent_type: "实用新型".into(),
            patent_title: "工业高精度光电测距外壳".into(),
            accused_product: "YF-S20 传感器".into(),
            stay_status: "已申请中止待审".into(),
            filing_date: d_str(-22),
            statutory_trial_limit_date: d_str(68),
            updated_at: now.clone(),
            ..Default::default()
        },
        MatterProfile {
            matter_code: "HY-301".into(),
            procedure_track: "civil_litigation".into(),
            sub_track: "trade_secret".into(),
            instance_level: "二审".into(),
            current_phase_key: "trial".into(),
            our_role: "上诉人".into(),
            our_entities: "华曜半导体有限公司".into(),
            opponent_entities: "锐芯微材料公司".into(),
            claim_amount_wan: 1200.0,
            filing_date: d_str(-70),
            statutory_trial_limit_date: d_str(25),
            updated_at: now.clone(),
            ..Default::default()
        },
        MatterProfile {
            matter_code: "QY-401".into(),
            procedure_track: "pre_lit_testing".into(),
            sub_track: "fto_or_search".into(),
            instance_level: "诉前阶段".into(),
            current_phase_key: "report_review".into(),
            our_role: "委托人".into(),
            our_entities: "清源新能源材料有限公司".into(),
            filing_date: d_str(-14),
            updated_at: now.clone(),
            ..Default::default()
        },
    ];
    for prof in &profiles {
        procedures::save_matter_profile(&wb, prof)?;
    }

    // Explicit cross-track links
    procedures::add_matter_relation(
        &pepin,
        "XL-101",
        "XL-102",
        Some("并行无效"),
        Some("极目电子针对涉案专利ZL202110880012.3提起无效宣告"),
    )?;
    procedures::add_matter_relation(
        &pepin,
        "XL-101",
        "XL-103",
        Some("同族关联"),
        Some("同技术家族专利在京73行初进入确权行政诉讼"),
    )?;

    // Seed WBS + Urgent + Overdue + Review + Waiting + Completed Nodes
    let mut created_nodes_count = 0usize;

    // XL-101: L1 WP + 3 L2 children + standalone urgent + hearing + completed
    let wp_xl101 = db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-101".into(),
            node_code: Some("XL-101-WP1".into()),
            title: "一审庭审准备与质证工作包".into(),
            node_kind: Some("工作包/阶段(WP)".into()),
            date_certainty: Some("内部目标".into()),
            start_date: Some(d_str(-3)),
            due_date: Some(d_str(9)),
            status: Some("进行中".into()),
            review_status: Some("✅ 已核对".into()),
            wbs_level: Some("L1-阶段(Phase)".into()),
            assignee: Some("林知远".into()),
            client_visible: Some(true),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-101".into(),
            node_code: Some("XL-101-01".into()),
            parent_id: Some(wp_xl101.id),
            wbs_level: Some("L2-模块(Module)".into()),
            title: "提交补充质证意见与电镜特征比对表".into(),
            node_kind: Some("法定期限".into()),
            date_certainty: Some("正式日期".into()),
            start_date: Some(d_str(-2)),
            due_date: Some(d_str(3)),
            due_time: Some("17:00".into()),
            status: Some("进行中".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("陈予安".into()),
            next_action: Some("复核微透镜曲率半径测量原始谱图".into()),
            source_ref: Some("（2026）沪73知民初1088号举证通知书".into()),
            client_visible: Some(true),
            internal_draft_start: Some(d_str(-1)),
            internal_review_date: Some(d_str(1)),
            send_client_date: Some(d_str(2)),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-101".into(),
            node_code: Some("XL-101-02".into()),
            parent_id: Some(wp_xl101.id),
            wbs_level: Some("L2-模块(Module)".into()),
            title: "一审正式开庭审理（上海知产法院第3法庭）".into(),
            node_kind: Some("开庭/口审".into()),
            date_certainty: Some("正式日期".into()),
            due_date: Some(d_str(9)),
            due_time: Some("09:30".into()),
            status: Some("待召开".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("林知远".into()),
            next_action: Some("庭前1日携实物封存样品与技术专家彩排".into()),
            source_ref: Some("上海知产法院电子传票".into()),
            client_visible: Some(true),
            internal_draft_start: Some(d_str(4)),
            internal_review_date: Some(d_str(6)),
            send_client_date: Some(d_str(7)),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-101".into(),
            node_code: Some("XL-101-03".into()),
            parent_id: Some(wp_xl101.id),
            wbs_level: Some("L2-模块(Module)".into()),
            title: "整理法庭发问提纲与代理词初稿（仅内部）".into(),
            node_kind: Some("内部任务".into()),
            date_certainty: Some("内部目标".into()),
            start_date: Some(d_str(2)),
            due_date: Some(d_str(6)),
            status: Some("未开始".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("陈予安".into()),
            client_visible: Some(false),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-101".into(),
            node_code: Some("XL-101-00".into()),
            title: "完成被告涉案模组公证购买与封存".into(),
            node_kind: Some("内部任务".into()),
            date_certainty: Some("正式日期".into()),
            start_date: Some(d_str(-20)),
            due_date: Some(d_str(-10)),
            status: Some("已完成".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("陈予安".into()),
            progress_note: Some("已完成上海市公证处第0892号公证封存".into()),
            client_visible: Some(true),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    // XL-102: Client decision gate + Oral hearing
    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-102".into(),
            node_code: Some("XL-102-01".into()),
            title: "向客户确认权利要求合并修改策略".into(),
            node_kind: Some("待客户决策".into()),
            date_certainty: Some("客户约定".into()),
            due_date: Some(d_str(2)),
            status: Some("待客户确认".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("林知远".into()),
            next_action: Some("提示客户：修改不得影响沪73知民初1088号主张基础".into()),
            source_ref: Some("4W119802 口审通知及侵权协同评估".into()),
            client_visible: Some(true),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-102".into(),
            node_code: Some("XL-102-02".into()),
            title: "递交专利无效口审回执（≤4人）".into(),
            node_kind: Some("法定期限".into()),
            date_certainty: Some("正式日期".into()),
            due_date: Some(d_str(5)),
            status: Some("进行中".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("林知远".into()),
            source_ref: Some("国知局无效口审通知书（7日回执要求）".into()),
            client_visible: Some(true),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-102".into(),
            node_code: Some("XL-102-03".into()),
            title: "国知局 4W119802 无效口头审理".into(),
            node_kind: Some("开庭/口审".into()),
            date_certainty: Some("正式日期".into()),
            due_date: Some(d_str(21)),
            due_time: Some("09:00".into()),
            status: Some("待召开".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("林知远".into()),
            source_ref: Some("国知局第4W119802号口头审理通知书".into()),
            client_visible: Some(true),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    // XL-103: Admin litigation foreign 30d
    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "XL-103".into(),
            node_code: Some("XL-103-01".into()),
            title: "第三人书面意见陈述递交（涉外30日期限）".into(),
            node_kind: Some("法定期限".into()),
            date_certainty: Some("正式日期".into()),
            due_date: Some(d_str(12)),
            status: Some("进行中".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("周暮云".into()),
            source_ref: Some("北京知产法院涉外第三人应诉通知".into()),
            client_visible: Some(true),
            internal_draft_start: Some(d_str(4)),
            internal_review_date: Some(d_str(8)),
            send_client_date: Some(d_str(10)),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    // YF-201: 1 Overdue R1 + 1 Pending Review
    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "YF-201".into(),
            node_code: Some("YF-201-01".into()),
            title: "提交行政勘验对比说明及中止补充材料".into(),
            node_kind: Some("法定期限".into()),
            date_certainty: Some("正式日期".into()),
            due_date: Some(d_str(-2)),
            status: Some("进行中".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("陈予安".into()),
            next_action: Some("今日内加急联系经办执法员确认补交回执".into()),
            source_ref: Some("（2026）粤知法裁字第038号补正函".into()),
            client_visible: Some(true),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "YF-201".into(),
            node_code: Some("YF-201-02".into()),
            title: "核对行政裁决送达回证及15日起诉期起算日".into(),
            node_kind: Some("待澄清事项".into()),
            date_certainty: Some("期限待核".into()),
            due_date: Some(d_str(11)),
            status: Some("待核验".into()),
            review_status: Some("🔍 待人工核对".into()),
            assignee: Some("陈予安".into()),
            window_label: Some("待核实签收时间：区分电子或邮寄送达".into()),
            client_visible: Some(false),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    // HY-301: Quiet waiting official notice
    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "HY-301".into(),
            node_code: Some("HY-301-01".into()),
            title: "等待最高法知产法庭二审询问/开庭排期".into(),
            node_kind: Some("开庭/口审".into()),
            date_certainty: Some("待通知".into()),
            due_date: Some(d_str(45)),
            window_label: Some("预计 2027 年 Q1 排期，待官方正式通知".into()),
            status: Some("待通知".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("林知远".into()),
            client_visible: Some(true),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    // QY-401: Pre-litigation testing WBS
    db::create_node(
        &pepin,
        today,
        CreateNodeInput {
            matter_code: "QY-401".into(),
            node_code: Some("QY-401-01".into()),
            title: "交付储能隔膜 FTO 比对报告与风险规避建议".into(),
            node_kind: Some("内部任务".into()),
            date_certainty: Some("客户约定".into()),
            start_date: Some(d_str(-1)),
            due_date: Some(d_str(7)),
            status: Some("进行中".into()),
            review_status: Some("✅ 已核对".into()),
            assignee: Some("周暮云".into()),
            client_visible: Some(true),
            ..Default::default()
        },
    )?;
    created_nodes_count += 1;

    // Process Events
    let events_seed = vec![
        ("XL-101", "沟通记录", "与沈法官助理电话沟通庭前质证展示设备安排", "确认法庭支持 HDMI 投屏展示微透镜电镜对比图谱", -1),
        ("XL-101", "文书递交", "向上海知产法院提交补充证据清单及公证书原件核对申请", "已获网上诉讼服务平台受理回执", -4),
        ("XL-102", "客户指示", "星澜光电法务部确认暂不放弃独立权利要求1，优先合并从权4抗辩", "待明日最终会签修改文本", -1),
        ("XL-103", "文书递交", "完成第三人主体公证转递及授权委托书电子递交", "北京知产法院立案庭已核收", -5),
        ("YF-201", "沟通记录", "向经办执法员寄送涉案专利同族无效受理通知书请求中止", "快递已签收，电话确认本周审阅中止申请", -3),
        ("HY-301", "庭审纪要", "完成二审上诉状补充理由书核校归档", "等待最高法书记员通知合议庭成员及询问日期", -6),
        ("QY-401", "文书递交", "完成第3批样品孔隙率与热收缩率复测记录", "数据与CN114002211A实施例存在显著差异", -2),
    ];
    let mut events_count = 0usize;
    for (mc, cat, title, detail, offset) in events_seed {
        db::create_event(
            &pepin,
            today,
            CreateEventInput {
                matter_code: mc.into(),
                event_date: Some(d_str(offset)),
                category: Some(cat.into()),
                title: title.into(),
                detail: Some(detail.into()),
                source_channel: Some("sandbox".into()),
                importance: Some("normal".into()),
                ..Default::default()
            },
        )?;
        events_count += 1;
    }

    // Contacts
    let contacts_seed = vec![
        ("赵书敏（书记员）", "法院/机关", "上海知识产权法院", "021-50000101", "XL-101 对接庭审排期与质证提交", "XL-101"),
        ("沈明远（主审法官）", "法院/机关", "上海知识产权法院", "庭室转接", "关注微透镜阵列光学参数对比方式", "XL-101"),
        ("李法务总监", "客户对接人", "星澜光电法务部", "legal@xinglan-demo.example", "负责 XL-101/102/103 全局决策审批", "XL-101"),
        ("王主任（检测顾问）", "外部专家", "华东CNAS微纳检测中心", "lab@testing-demo.example", "负责 QY-401 XRD/电镜测试出证", "QY-401"),
    ];
    for (name, role, org, info, notes, mc) in contacts_seed {
        pepin.execute(
            "INSERT INTO contacts (name, role, organization, contact_info, notes, feishu_record_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, ?6)",
            params![name, role, org, info, notes, now],
        )?;
        let cid = pepin.last_insert_rowid();
        if let Ok(mid) = pepin.query_row::<i64, _, _>(
            "SELECT id FROM matters WHERE matter_code = ?1",
            params![mc],
            |r| r.get(0),
        ) {
            let _ = pepin.execute(
                "INSERT OR IGNORE INTO contact_matters (contact_id, matter_id) VALUES (?1, ?2)",
                params![cid, mid],
            );
        }
    }

    // Today's Top-3 Pins + Focus Footprint (14 days) + Quick Todos + Journal
    let _ = toggle_daily_pin(&wb, &pepin, &d_str(0), "YF-201-01");
    let _ = toggle_daily_pin(&wb, &pepin, &d_str(0), "XL-102-01");
    let _ = toggle_daily_pin(&wb, &pepin, &d_str(0), "XL-101-01");

    for (off, mc, nc, title, mins) in [
        (-12, "XL-101", "XL-101-00", "公证实物清点与封存检查", 45),
        (-9, "XL-102", "XL-102-01", "对比文件D1-D3技术特征拆解", 50),
        (-5, "XL-103", "XL-103-01", "涉外公证认证文书核对", 35),
        (-3, "YF-201", "YF-201-01", "起草行政中止申请书", 40),
        (-1, "XL-101", "XL-101-01", "整理电镜比对表格", 50),
        (0, "XL-101", "XL-101-01", "质证意见提纲深度研判", 25),
    ] {
        let _ = record_focus_session(
            &wb,
            &pepin,
            today,
            RecordFocusInput {
                matter_code: mc.into(),
                node_code: nc.into(),
                title: title.into(),
                minutes: mins,
                date_ymd: Some(d_str(off)),
            },
        );
    }

    let _ = save_journal_note(
        &wb,
        "daily",
        &d_str(0),
        "攻坚",
        "上午优先处理云帆超期补交回执，下午与星澜法务对齐权利要求合并方案，确保民诉与无效口径一致。",
    );

    let _ = create_quick_todo(&wb, "与星澜法务电话确认权利要求4修改底线", "XL-102", &d_str(1));
    let _ = create_quick_todo(&wb, "预约法院庭前多媒体投屏测试时间", "XL-101", &d_str(4));
    let _ = create_quick_todo(&wb, "导出本周星澜光电三案客户双周报 PDF", "XL-101", &d_str(2));

    // Create real valid local sample files for Dossier + OmniPocket + Recommendation testing
    let mock_dir = config.casy_data_dir.join("mock_dossiers");
    let xl_dir = mock_dir.join("星澜光电_XL系列");
    let yf_dir = mock_dir.join("云帆智造_YF201");
    let inbox_dir = mock_dir.join("收件箱");
    fs::create_dir_all(&xl_dir)?;
    fs::create_dir_all(&yf_dir)?;
    fs::create_dir_all(&inbox_dir)?;

    let f_pdf_report = xl_dir.join("XL-101_原告_证据1_涉案专利侵权比对分析报告_2026-11-28.pdf");
    let f_pdf_summons = xl_dir.join("XL-101_官方_开庭传票_（2026）沪73知民初1088号_2026-12-01.pdf");
    let f_txt_invalid = xl_dir.join("XL-102_专利权人_4W119802无效宣告口审通知书_2026-11-29.txt");
    let f_png_notary = xl_dir.join("XL-101_XL-102_公证书及封存实物图样_2026-11-20.png");
    let f_zip_yf = yf_dir.join("YF-201_被请求人_证据1-2_先用权合集_2026-11-25.zip");
    let f_inbox_notice = inbox_dir.join("待归案_（2026）沪73知民初1088号_补充举证期限通知_2026-12-02.txt");

    fs::write(
        &f_pdf_report,
        build_minimal_pdf_bytes(&[
            "Casy Sandbox Demo - Infringement Comparison Report",
            "Matter: XL-101 | Docket: (2026) Hu-73-Zhi-Min-Chu No.1088",
            "Patent: ZL202110880012.3 (Micro-lens Array Optical Module)",
            "Exhibit: Evidence 1 - Claim 1 Feature Chart & SEM Measurement",
            "Date: 2026-11-28 | Status: Ready for Court Hearing",
        ]),
    )?;
    fs::write(
        &f_pdf_summons,
        build_minimal_pdf_bytes(&[
            "Shanghai Intellectual Property Court - Hearing Summons (Demo)",
            "Case No: (2026) Hu-73-Zhi-Min-Chu No.1088",
            "Plaintiff: Xinglan Optoelectronics | Defendant: Jimu Microelectronics",
            "Courtroom: Tribunal 3 | Time: 09:30 AM",
            "Issued Date: 2026-12-01 (Sandbox Demo Document)",
        ]),
    )?;
    fs::write(
        &f_txt_invalid,
        format!(
            "国家知识产权局专利局复审和无效审理部（沙盒演示文本）\n\
             案件编号：4W119802\n\
             专利号：ZL202110880012.3\n\
             发文日期：{}\n\
             通知内容：合议组定于近期对上述专利权无效宣告请求举行口头审理，请专利权人星澜光电科技股份有限公司在收到本通知书之日起七日内提交口头审理回执，并确认出席人员名单（不超过4名）。\n",
            d_str(-2)
        ),
    )?;
    fs::write(&f_png_notary, build_minimal_png_bytes(160, 100))?;

    {
        let zf = File::create(&f_zip_yf)?;
        let mut zw = ZipWriter::new(zf);
        let opts = FileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("01_先用权生产台账摘要.txt", opts)?;
        zw.write_all("云帆智造 YF-201 先用权生产记录（沙盒演练压缩包样本）".as_bytes())?;
        zw.start_file("02_2021年设计图纸清单.csv", opts)?;
        zw.write_all("图号,版本,日期\nYF-DWG-001,V1.2,2021-08-15\n".as_bytes())?;
        zw.finish()?;
    }

    fs::write(
        &f_inbox_notice,
        format!(
            "上海知识产权法院举证期限通知书（沙盒待归案演示文书）\n\
             案号：（2026）沪73知民初1088号\n\
             涉案专利：ZL202110880012.3\n\
             送达日期：{}\n\
             内容：请原告星澜光电于收到本通知之日起15日内补充提交公证封存物开封检测原始记录。\n",
            d_str(-1)
        ),
    )?;

    // Register dossiers: first register XL/YF roots & files, then add the unfiled inbox doc explicitly unlinked!
    let _ = dossier::add_dossier_root(&wb, "沙盒模拟卷宗库 (星澜/云帆)", &xl_dir.to_string_lossy(), "");
    let _ = dossier::add_dossier_root(&wb, "沙盒模拟卷宗库 (云帆)", &yf_dir.to_string_lossy(), "YF-201");
    let _ = dossier::sync_with_connections(
        &wb,
        &pepin,
        None,
        &config.db_path.parent().unwrap_or(&config.pepin_root).join("files"),
    )?;

    let sample_paths = vec![
        f_pdf_report.to_string_lossy().to_string(),
        f_pdf_summons.to_string_lossy().to_string(),
        f_txt_invalid.to_string_lossy().to_string(),
        f_png_notary.to_string_lossy().to_string(),
        f_zip_yf.to_string_lossy().to_string(),
    ];

    // Add unfiled file directly (empty matter_code so it shows in 待归案收件台!)
    let _ = dossier::register_external_files(
        &wb,
        None,
        &[f_inbox_notice.to_string_lossy().to_string()],
        "",
        Some("01 官方文书"),
    )?;

    // Star key files & set cross-matter secondary link on PNG so shared/starred views are populated
    let all_entries = dossier::list_dossier_entries(&wb, None, None, None, None, None, None)?;
    for ent in &all_entries {
        if ent.original_name.contains("开庭传票") || ent.original_name.contains("侵权比对分析报告") {
            let _ = dossier::update_dossier_entry(
                &wb,
                Some(&pepin),
                ent.id,
                crate::dossier::UpdateDossierInput {
                    starred: Some(true),
                    notes: Some("核心庭审参考件（沙盒演示）".into()),
                    ..Default::default()
                },
            );
        }
        if ent.original_name.contains("公证书及封存实物图样") {
            let _ = dossier::update_dossier_entry(
                &wb,
                Some(&pepin),
                ent.id,
                crate::dossier::UpdateDossierInput {
                    matter_code: Some("XL-101".into()),
                    secondary_matters: Some("XL-102".into()),
                    starred: Some(true),
                    form_tags: Some("公证, 含实物封存".into()),
                    ..Default::default()
                },
            );
        }
    }

    let demo_pdf = build_minimal_pdf_bytes(&[
        "Casy Sandbox Bilingual & Mirror Sync Sample",
        "Matter: XL-103 (Sandbox Only)",
    ]);
    let demo_png = build_minimal_png_bytes(120, 80);
    let _ = seed_organizer_and_bilingual_sandbox(&wb, &pepin, config, &demo_pdf, &demo_png);

    let final_entries = dossier::list_dossier_entries(&wb, None, None, None, None, None, None)?;

    Ok(SandboxSeedResult {
        ok: true,
        matters_count: matters_seed.len(),
        nodes_count: created_nodes_count,
        events_count,
        dossier_count: final_entries.len(),
        sample_files: sample_paths,
        inbox_sample_path: f_inbox_notice.to_string_lossy().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn make_cfg(tmp: &TempDir, sandbox: bool) -> AppConfig {
        let mut cfg = AppConfig::load();
        cfg.sandbox_mode = sandbox;
        cfg.casy_data_dir = tmp.path().join("sandbox_data");
        cfg.pepin_root = cfg.casy_data_dir.join("pepin");
        cfg.db_path = cfg.casy_data_dir.join("data").join("pepin.db");
        cfg.workbench_db_path = cfg.casy_data_dir.join("casy_workbench.db");
        cfg.reports_dir = cfg.casy_data_dir.join("reports");
        cfg.sessions_dir = cfg.casy_data_dir.join("sessions");
        cfg.myna_library_root = cfg.casy_data_dir.join("mock_library");
        cfg
    }

    #[test]
    fn test_seed_sandbox_mega_dossier_scale_and_guard() {
        let tmp = TempDir::new().unwrap();
        let prod_cfg = make_cfg(&tmp, false);
        assert!(seed_sandbox_mega_dossier(&prod_cfg, Some(120)).is_err());

        let sb_cfg = make_cfg(&tmp, true);
        let inserted = seed_sandbox_mega_dossier(&sb_cfg, Some(1200)).unwrap();
        assert_eq!(inserted, 1200);

        let wb = workbench_db::open_workbench_conn(&sb_cfg.workbench_db_path).unwrap();
        let summary = dossier::get_dossier_summary(&wb).unwrap();
        assert!(summary.total_count >= 1200);
        assert!(summary.offline_count >= 150);
        assert!(summary.family_count < summary.total_count);
        assert!(summary.collections.len() >= 2);
        assert!(summary.saved_views.len() >= 2);
        assert!(!summary.pin_counts.is_empty());
        assert!(summary.bilingual_gap_count >= 2);
        assert!(organizer::list_sync_targets(&wb).unwrap().len() >= 2);
        assert!(sb_cfg.casy_data_dir.join("mock_dossiers").join("待整卷散乱收件夹").exists());
    }

    #[test]
    fn test_seed_and_clear_refuse_outside_sandbox() {
        let tmp = TempDir::new().unwrap();
        let cfg = make_cfg(&tmp, false);
        assert!(seed_sandbox_demo_data(&cfg).is_err());
        assert!(clear_sandbox_data(&cfg).is_err());
        assert!(!cfg.db_path.exists());
    }

    #[test]
    fn test_seed_and_clear_sandbox_demo_data_end_to_end() {
        let tmp = TempDir::new().unwrap();
        let cfg = make_cfg(&tmp, true);

        let seeded = seed_sandbox_demo_data(&cfg).unwrap();
        assert!(seeded.ok);
        assert_eq!(seeded.matters_count, 6);
        assert!(seeded.nodes_count >= 12);
        assert!(seeded.events_count >= 7);
        assert!(seeded.dossier_count >= 6);
        assert!(Path::new(&seeded.inbox_sample_path).exists());

        // Validate generated PDF, PNG, ZIP headers
        let pdf_bytes = fs::read(&seeded.sample_files[0]).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
        let png_bytes = fs::read(&seeded.sample_files[3]).unwrap();
        assert!(png_bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
        let zf = File::open(&seeded.sample_files[4]).unwrap();
        let zip = zip::ZipArchive::new(zf).unwrap();
        assert_eq!(zip.len(), 2);

        let status = get_sandbox_status(&cfg).unwrap();
        assert!(status.sandbox_mode);
        assert!(status.feishu_isolated);
        assert_eq!(status.matters_count, 6);
        assert!(status.dossier_count >= 6);

        let cleared = clear_sandbox_data(&cfg).unwrap();
        assert_eq!(cleared.matters_count, 0);
        assert_eq!(cleared.nodes_count, 0);
        assert_eq!(cleared.dossier_count, 0);
    }
}
