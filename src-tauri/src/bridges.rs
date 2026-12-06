use crate::config::AppConfig;
use crate::db::{
    delete_nodes_local, is_wbs_l1, is_wbs_l2, list_matters, list_nodes, open_conn, today_date,
};
use anyhow::{anyhow, Result};
use chrono::Local;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EcosystemHealth {
    pub sqlite_ok: bool,
    pub maiia_ok: bool,
    pub myna_ok: bool,
    pub mimo_configured: bool,
    pub feishu_configured: bool,
}

fn http_client(timeout_secs: u64) -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(timeout_secs))
        .build()?)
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
            mimo_configured: config.is_ai_ready(),
            feishu_configured: false,
        };
    }

    let client = http_client(3).ok();

    let maiia_ok = if let Some(ref c) = client {
        c.get(format!(
            "{}/api/v1/casy/digest?limit=1&only_unacked=0&tenant={}",
            config.maiia_url, config.maiia_tenant
        ))
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
    } else {
        false
    };

    let myna_ok = if let Some(ref c) = client {
        let mut req = c.get(format!("{}/api/healthz", config.myna_url));
        if !config.myna_api_token.is_empty() {
            req = req.bearer_auth(&config.myna_api_token);
        }
        req.send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    } else {
        false
    };

    EcosystemHealth {
        sqlite_ok,
        maiia_ok,
        myna_ok,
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
    let client = http_client(6)?;
    let url = format!("{}/api/v1/casy/digest", config.maiia_url);
    match client
        .get(&url)
        .query(&[
            ("limit", limit.clamp(1, 100).to_string()),
            ("only_unacked", if only_unacked { "1" } else { "0" }.to_string()),
            ("tenant", config.maiia_tenant.clone()),
        ])
        .send()
        .await
    {
        Ok(resp) => {
            let status = resp.status();
            let mut val: Value = resp.json().await.unwrap_or_else(|_| json!({ "items": [] }));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("online".into(), Value::Bool(status.is_success()));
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
    let client = http_client(6)?;
    let url = format!("{}/api/v1/casy/search", config.maiia_url);
    match client
        .get(&url)
        .query(&[
            ("q", query.to_string()),
            ("limit", limit.clamp(1, 100).to_string()),
            ("tenant", config.maiia_tenant.clone()),
        ])
        .send()
        .await
    {
        Ok(resp) => {
            let status = resp.status();
            let mut val: Value = resp.json().await.unwrap_or_else(|_| json!({ "items": [] }));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("online".into(), Value::Bool(status.is_success()));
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
    let client = http_client(6)?;
    let url = format!("{}/api/v1/casy/email", config.maiia_url);
    match client
        .get(&url)
        .query(&[
            ("folder_path", folder_path.to_string()),
            ("tenant", config.maiia_tenant.clone()),
        ])
        .send()
        .await
    {
        Ok(resp) => {
            let status = resp.status();
            let mut val: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("online".into(), Value::Bool(status.is_success()));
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
    let client = http_client(8)?;
    let url = format!("{}/api/search/query", config.myna_url);
    let mut req = client.post(&url).json(&json!({
        "query": query,
        "scope": "auto",
        "search_mode": "hybrid",
        "folder_prefix": "",
        "include_subfolders": true,
        "limit": limit.clamp(1, 50)
    }));
    if !config.myna_api_token.is_empty() {
        req = req.bearer_auth(&config.myna_api_token);
    }
    match req.send().await {
        Ok(resp) => {
            let status = resp.status();
            let mut val: Value = resp.json().await.unwrap_or_else(|_| json!({ "hits": [] }));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("online".into(), Value::Bool(status.is_success()));
                obj.insert("webUrl".into(), Value::String(config.myna_web_url.clone()));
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
    let p = Path::new(path);
    if !p.exists() {
        return Err(anyhow!("路径不存在: {path}"));
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        if reveal_in_finder {
            c.arg("-R");
        }
        c.arg(path);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("explorer");
        if reveal_in_finder {
            c.arg(format!("/select,{path}"));
        } else {
            c.arg(path);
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
}
