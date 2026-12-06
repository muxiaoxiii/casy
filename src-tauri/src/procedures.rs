use crate::config::AppConfig;
use crate::db::{create_event, create_node, now_iso, open_conn, today_date};
use crate::deadlines::{calculate_deadline, HolidayCalendar};
use crate::dossier::{self, register_external_files, CANONICAL_STAGE_FOLDERS};
use crate::models::{CreateEventInput, CreateNodeInput, Matter, NodeItem};
use crate::pocket::PocketRuleConfig;
use crate::recommender::extract_doc_head_text;
use crate::workbench_db::open_workbench_conn;
use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use regex::Regex;
use reqwest::Client;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcedureStageDef {
    pub key: String,
    pub label: String,
    pub short_label: String,
    pub hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubTrackOption {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcedureTrackDef {
    pub track: String,
    pub label: String,
    pub badge_label: String,
    pub subtitle: String,
    pub valid_roles: Vec<String>,
    pub sub_tracks: Vec<SubTrackOption>,
    pub instance_options: Vec<String>,
    pub stages: Vec<ProcedureStageDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MatterProfile {
    pub matter_code: String,
    pub procedure_track: String,
    pub sub_track: String,
    pub instance_level: String,
    pub current_phase_key: String,
    pub our_role: String,
    pub our_entities: String,
    pub opponent_entities: String,
    pub third_party_entities: String,
    pub is_foreign_related: bool,
    pub has_foreign_no_domicile: bool,
    pub poa_status: String,
    pub patent_type: String,
    pub patent_title: String,
    pub priority_or_filing_date: String,
    pub challenged_claims: String,
    pub accused_product: String,
    pub claim_amount_wan: f64,
    pub reasonable_expenses_wan: f64,
    pub decision_or_ruling_no: String,
    pub decision_outcome: String,
    pub stay_status: String,
    pub presiding_judge: String,
    pub panel_members: String,
    pub clerk_name: String,
    pub clerk_contact: String,
    pub filing_date: String,
    pub statutory_trial_limit_date: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedMatterLink {
    pub matter_code: String,
    pub title: String,
    pub procedure_track: String,
    pub badge_label: String,
    pub our_role: String,
    pub docket_no: String,
    pub current_phase_label: String,
    pub relation_type: String,
    pub relation_reason: String,
    pub is_explicit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatterProcedureBundle {
    pub matter_code: String,
    pub profile: MatterProfile,
    pub track_def: ProcedureTrackDef,
    pub related_matters: Vec<RelatedMatterLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CaseIntakeDraft {
    #[serde(default)]
    pub matter_code: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub client_group: String,
    #[serde(default)]
    pub procedure_track: String,
    #[serde(default)]
    pub sub_track: String,
    #[serde(default)]
    pub instance_level: String,
    #[serde(default)]
    pub current_phase_key: String,
    #[serde(default)]
    pub our_role: String,
    #[serde(default)]
    pub our_entities: String,
    #[serde(default)]
    pub opponent_entities: String,
    #[serde(default)]
    pub third_party_entities: String,
    #[serde(default)]
    pub forum: String,
    #[serde(default)]
    pub docket_no: String,
    #[serde(default)]
    pub patent_no: String,
    #[serde(default)]
    pub patent_title: String,
    #[serde(default)]
    pub patent_type: String,
    #[serde(default)]
    pub challenged_claims: String,
    #[serde(default)]
    pub accused_product: String,
    #[serde(default)]
    pub claim_amount_wan: f64,
    #[serde(default)]
    pub reasonable_expenses_wan: f64,
    #[serde(default)]
    pub is_foreign_related: bool,
    #[serde(default)]
    pub has_foreign_no_domicile: bool,
    #[serde(default)]
    pub poa_status: String,
    #[serde(default)]
    pub decision_or_ruling_no: String,
    #[serde(default)]
    pub presiding_judge: String,
    #[serde(default)]
    pub clerk_name: String,
    #[serde(default)]
    pub clerk_contact: String,
    #[serde(default)]
    pub filing_date: String,
    #[serde(default)]
    pub anchor_date: String,
    #[serde(default = "default_true_flag")]
    pub create_starter_nodes: bool,
    #[serde(default = "default_true_flag")]
    pub init_archive_folders: bool,
    #[serde(default)]
    pub related_matter_codes: Vec<String>,
    #[serde(default)]
    pub source_file_paths: Vec<String>,
    #[serde(default)]
    pub matched_related_hints: Vec<RelatedMatterLink>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub ai_used: bool,
    #[serde(default)]
    pub extracted_snippet: String,
}

fn default_true_flag() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCaseIntakeResult {
    pub matter: Matter,
    pub profile: MatterProfile,
    pub created_nodes: Vec<NodeItem>,
    pub linked_matters: Vec<RelatedMatterLink>,
    pub archive_folder: Option<String>,
    pub archived_files_count: usize,
}

pub fn list_procedure_tracks() -> Vec<ProcedureTrackDef> {
    vec![
        ProcedureTrackDef {
            track: "civil_litigation".into(),
            label: "民事诉讼".into(),
            badge_label: "民诉".into(),
            subtitle: "专利/技术秘密/不正当竞争一审、二审、再审及诉前行为保全".into(),
            valid_roles: vec![
                "原告".into(),
                "被告".into(),
                "上诉人".into(),
                "被上诉人".into(),
                "再审申请人".into(),
                "再审被申请人".into(),
                "第三人".into(),
            ],
            sub_tracks: vec![
                SubTrackOption { key: "patent_infringement".into(), label: "专利侵权民事诉讼".into() },
                SubTrackOption { key: "trade_secret".into(), label: "商业/技术秘密侵权".into() },
                SubTrackOption { key: "ownership_or_comp".into(), label: "权属/不正当竞争/合同".into() },
            ],
            instance_options: vec!["一审".into(), "二审".into(), "再审".into(), "诉前/行为保全".into(), "执行".into()],
            stages: vec![
                ProcedureStageDef { key: "prep".into(), label: "诉前取证与比对".into(), short_label: "诉前取证".into(), hint: "公证购置、实验室检测与管辖选址评估".into() },
                ProcedureStageDef { key: "filing".into(), label: "立案与保全".into(), short_label: "立案保全".into(), hint: "网上立案审查、财产/行为保全及5日复议监控".into() },
                ProcedureStageDef { key: "service_defense".into(), label: "送达答辩与管辖异议".into(), short_label: "答辩管辖".into(), hint: "送达回证核验、答辩/管辖异议（15日或涉外30日）及反制无效评估".into() },
                ProcedureStageDef { key: "evidence_appraisal".into(), label: "举证交换与司法鉴定".into(), short_label: "举证鉴定".into(), hint: "举证期届满、勘验抽样、司法鉴定质证及技术调查".into() },
                ProcedureStageDef { key: "trial".into(), label: "开庭审理与代理词".into(), short_label: "开庭审理".into(), hint: "庭前预演、正式开庭质证及庭后书面代理意见".into() },
                ProcedureStageDef { key: "judgment_appeal".into(), label: "裁判送达与上诉期".into(), short_label: "裁判上诉".into(), hint: "判决15日/裁定10日/涉外30日上诉期监控与汇报".into() },
                ProcedureStageDef { key: "closed_or_enforce".into(), label: "二审移送或生效执行".into(), short_label: "生效结案".into(), hint: "判项履行、禁令执行或和解撤诉归档".into() },
            ],
        },
        ProcedureTrackDef {
            track: "admin_ruling".into(),
            label: "专利侵权行政裁决".into(),
            badge_label: "行政裁决".into(),
            subtitle: "地方知产局侵权处理（5工作日立案·15日答辩·3月审限·15日起诉）".into(),
            valid_roles: vec!["请求人".into(), "被请求人".into()],
            sub_tracks: vec![
                SubTrackOption { key: "infringement_ruling".into(), label: "专利侵权纠纷行政裁决".into() },
                SubTrackOption { key: "mediation".into(), label: "专利纠纷行政调解".into() },
                SubTrackOption { key: "passing_off".into(), label: "假冒专利查处".into() },
            ],
            instance_options: vec!["行政处理".into()],
            stages: vec![
                ProcedureStageDef { key: "request_prep".into(), label: "请求准备与评价报告".into(), short_label: "请求准备".into(), hint: "准备专利权属证明、实用新型/外观评价报告及侵权线索".into() },
                ProcedureStageDef { key: "acceptance_5wd".into(), label: "立案审查（5个工作日）".into(), short_label: "立案审查".into(), hint: "管理专利工作部门5个工作日内审查受理并起算3个月审限".into() },
                ProcedureStageDef { key: "defense_stay".into(), label: "15日答辩与中止评估".into(), short_label: "答辩中止".into(), hint: "被请求人15日内答辩举证；如提起专利无效评估申请中止处理".into() },
                ProcedureStageDef { key: "inspection".into(), label: "现场勘验与抽样调查".into(), short_label: "勘验调查".into(), hint: "执法人员现场勘验、拍照取证及技术特征核对".into() },
                ProcedureStageDef { key: "oral_mediation".into(), label: "行政口审与调解".into(), short_label: "口审调解".into(), hint: "开展口头审理或行政调解，制作行政调解协议/笔录".into() },
                ProcedureStageDef { key: "ruling_15d_sue".into(), label: "裁决结案（15日起诉期）".into(), short_label: "裁决救济".into(), hint: "3个月法定期限内作出处理决定；不服决定仅15日法院起诉期（非3个月）".into() },
            ],
        },
        ProcedureTrackDef {
            track: "patent_invalidation".into(),
            label: "专利无效宣告".into(),
            badge_label: "专利无效".into(),
            subtitle: "国知局确权程序（4W/5W/6W · 1月转文答复不可延 · 7日口审回执）".into(),
            valid_roles: vec!["专利权人".into(), "请求人".into()],
            sub_tracks: vec![
                SubTrackOption { key: "invention_4w".into(), label: "发明专利无效 (4W)".into() },
                SubTrackOption { key: "utility_5w".into(), label: "实用新型专利无效 (5W)".into() },
                SubTrackOption { key: "design_6w".into(), label: "外观设计专利无效 (6W)".into() },
            ],
            instance_options: vec!["无效审查".into()],
            stages: vec![
                ProcedureStageDef { key: "prior_art_filing".into(), label: "对比文件检索与立项".into(), short_label: "检索立项".into(), hint: "锁定对比文件、现有技术使用公开公证或请求书定稿".into() },
                ProcedureStageDef { key: "formal_accept".into(), label: "形式受理与官方转文".into(), short_label: "受理转文".into(), hint: "获取4W/5W/6W案件编号，核实官方电子发文送达日".into() },
                ProcedureStageDef { key: "first_round_1m".into(), label: "首轮1个月答辩/补充期".into(), short_label: "首轮1月期".into(), hint: "请求人提出后1个月内补充理由证据 / 专利权人1个月内答复与权要修改".into() },
                ProcedureStageDef { key: "second_exchange".into(), label: "交叉转送与二次质证".into(), short_label: "二次转文".into(), hint: "转送补充意见后1个月指定答复（不可延长），完成译文与域名公证质证".into() },
                ProcedureStageDef { key: "oral_hearing".into(), label: "7日回执与口头审理".into(), short_label: "口头审理".into(), hint: "收到口审通知7日内交回执（限≤4名出席人），进行口审预演与审理".into() },
                ProcedureStageDef { key: "decision_3m_sue".into(), label: "审查决定与3个月救济".into(), short_label: "决定救济".into(), hint: "无效决定书发文回灌并行侵权案，监测3个月北京知产行政起诉期".into() },
            ],
        },
        ProcedureTrackDef {
            track: "admin_litigation".into(),
            label: "行政诉讼".into(),
            badge_label: "行政诉讼".into(),
            subtitle: "北京知产法院/最高法确权行初·行终 或 不服地方行政裁决起诉".into(),
            valid_roles: vec!["原告".into(), "第三人".into(), "上诉人".into(), "被上诉人".into(), "被告".into()],
            sub_tracks: vec![
                SubTrackOption { key: "cnipa_validity".into(), label: "专利授权确权行政诉讼（京73行初/最高法知行终）".into() },
                SubTrackOption { key: "ruling_review".into(), label: "不服地方知产局行政裁决诉讼（15日起诉）".into() },
            ],
            instance_options: vec!["一审".into(), "二审".into(), "再审".into()],
            stages: vec![
                ProcedureStageDef { key: "sue_filing".into(), label: "起诉立案与决定拆解".into(), short_label: "起诉立案".into(), hint: "确权3个月/侵权行政裁决15日起诉，国知局或地方知产局列为被告".into() },
                ProcedureStageDef { key: "foreign_poa".into(), label: "涉外公证与主体资格".into(), short_label: "涉外手续".into(), hint: "境外无住所当事人在法定/指定期内补交海牙认证或公证转递授权".into() },
                ProcedureStageDef { key: "response_3rd".into(), label: "答辩述称（15/30日）".into(), short_label: "答辩述称".into(), hint: "作为第三人或被告提交书面意见陈述（境内15日/涉外无住所30日）".into() },
                ProcedureStageDef { key: "dossier_verify".into(), label: "审查档案调阅与质证".into(), short_label: "调卷质证".into(), hint: "核对原无效/裁决审查档案、驳斥新增超限证据".into() },
                ProcedureStageDef { key: "court_trial".into(), label: "开庭审理与技术澄清".into(), short_label: "开庭审理".into(), hint: "就对比文件公开性、区别技术特征或裁决合法性进行当庭辩论".into() },
                ProcedureStageDef { key: "judgment_supreme".into(), label: "裁判送达与二审上诉".into(), short_label: "裁判上诉".into(), hint: "监测一审判决15日/涉外30日向最高法知产法庭上诉期".into() },
            ],
        },
        ProcedureTrackDef {
            track: "pre_lit_testing".into(),
            label: "诉前与技术检测专项".into(),
            badge_label: "检测专项".into(),
            subtitle: "公证购样、CNAS/CMA 实验室分析（SEM/EBSD/物相分析）与可诉性评估".into(),
            valid_roles: vec!["委托人".into(), "潜在原告".into(), "潜在被告".into()],
            sub_tracks: vec![
                SubTrackOption { key: "sample_testing".into(), label: "侵权样品检测分析专项".into() },
                SubTrackOption { key: "fto_or_search".into(), label: "FTO排查与稳定性检索".into() },
            ],
            instance_options: vec!["诉前阶段".into()],
            stages: vec![
                ProcedureStageDef { key: "protocol_sign".into(), label: "方案与费用协议会签".into(), short_label: "协议会签".into(), hint: "明确检测方案、垫付额度与 CNAS/CMA 资质要求".into() },
                ProcedureStageDef { key: "lab_execution".into(), label: "交样封存与分批实验".into(), short_label: "交样实验".into(), hint: "保护珍贵留样并完成微观/成分/力学检验".into() },
                ProcedureStageDef { key: "report_review".into(), label: "原始图谱与报告复核".into(), short_label: "报告复核".into(), hint: "复核原始电镜数据与权利要求逐一比对矩阵".into() },
                ProcedureStageDef { key: "litigation_handoff".into(), label: "起诉/行政裁决转入决定".into(), short_label: "转入程序".into(), hint: "依据检测结论决定是否启动民诉、行政裁决或无效".into() },
            ],
        },
        ProcedureTrackDef {
            track: "patent_prosecution".into(),
            label: "专利实审与复审".into(),
            badge_label: "实审复审".into(),
            subtitle: "国知局审查意见答复（2024电子无15日邮路 · OA1 4月 / 二通2月）与分案".into(),
            valid_roles: vec!["申请人".into(), "专利权人".into()],
            sub_tracks: vec![
                SubTrackOption { key: "oa_examination".into(), label: "实质审查 OA 答复".into() },
                SubTrackOption { key: "reexamination".into(), label: "驳回复审与分案".into() },
            ],
            instance_options: vec!["实质审查".into(), "复审程序".into()],
            stages: vec![
                ProcedureStageDef { key: "oa_received".into(), label: "审查通知收文核期".into(), short_label: "收文核期".into(), hint: "区分电子发文（当日送达）与邮寄（+15日）".into() },
                ProcedureStageDef { key: "client_proposal".into(), label: "对比分析与答复提案".into(), short_label: "答复提案".into(), hint: "排查同族侵权案件禁止反悔与主动分案窗口".into() },
                ProcedureStageDef { key: "oa_filing".into(), label: "OA/复审意见定稿递交".into(), short_label: "定稿递交".into(), hint: "严格按4月/2月/3月法定期限提交或缴纳延长期限费".into() },
                ProcedureStageDef { key: "grant_or_decision".into(), label: "授权登记或复审决定".into(), short_label: "授权结案".into(), hint: "完成办登、同日分案跟进或复审行政起诉评估".into() },
            ],
        },
    ]
}

pub fn get_track_def(track: &str) -> ProcedureTrackDef {
    list_procedure_tracks()
        .into_iter()
        .find(|t| t.track == track)
        .unwrap_or_else(|| list_procedure_tracks().into_iter().next().unwrap())
}

pub fn track_to_pepin_case_type(track: &str) -> &'static str {
    match track {
        "civil_litigation" => "民事诉讼",
        "admin_ruling" => "行政裁决",
        "patent_invalidation" => "专利无效",
        "admin_litigation" => "行政诉讼",
        "pre_lit_testing" => "检测与诉前专项",
        "patent_prosecution" => "专利审查",
        _ => "民事诉讼",
    }
}

pub fn normalize_patent_key(raw: &str) -> String {
    let re = Regex::new(r"(?i)(?:ZL|CN)?(20\d{2}[0-9X\.]{7,11})").ok();
    if let Some(ref r) = re {
        if let Some(cap) = r.captures(raw) {
            return cap[1].replace('.', "").to_uppercase();
        }
    }
    String::new()
}

fn contains_foreign_marker(text: &str) -> bool {
    let up = text.to_uppercase();
    [
        "INC", "LTD", "CORP", "GMBH", "KK", "S.A.", "CO.,LTD", "PTE",
        "株式会社", "韩国", "日本", "德国", "美国", "法国", "英国", "涉外",
    ]
    .iter()
    .any(|kw| up.contains(kw))
}

fn infer_patent_type_from_str(patent_no: &str, docket_no: &str) -> String {
    let up = format!("{patent_no} {docket_no}").to_uppercase();
    if up.contains("4W") || up.contains("100") {
        return "发明专利".into();
    }
    if up.contains("5W") {
        return "实用新型".into();
    }
    if up.contains("6W") {
        return "外观设计".into();
    }
    let key = normalize_patent_key(patent_no);
    if key.len() >= 5 {
        match key.as_bytes()[4] {
            b'1' | b'8' => return "发明专利".into(),
            b'2' | b'9' => return "实用新型".into(),
            b'3' => return "外观设计".into(),
            _ => {}
        }
    }
    String::new()
}

fn extract_party_segments(parties: &str) -> (String, String, String, HashMap<String, String>) {
    let mut role_map: HashMap<String, String> = HashMap::new();
    for seg in parties.split(&['；', ';', '\n'][..]) {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        if let Some((k, v)) = s.split_once('：').or_else(|| s.split_once(':')) {
            role_map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    let our_guess = String::new();
    let opp_guess = String::new();
    let third = role_map.get("第三人").cloned().unwrap_or_default();
    (our_guess, opp_guess, third, role_map)
}

fn client_aliases(client_group: &str) -> Vec<String> {
    client_group
        .split(|c: char| matches!(c, '(' | ')' | '（' | '）' | '/' | '、' | '·' | ',' | '，'))
        .map(|s| s.trim().to_string())
        .filter(|s| s.chars().count() >= 2)
        .collect()
}

fn entity_matches_client(entity: &str, client_group: &str) -> bool {
    if entity.trim().is_empty() || client_group.trim().is_empty() {
        return false;
    }
    if entity.contains(client_group) || client_group.contains(entity) {
        return true;
    }
    let up = entity.to_uppercase();
    client_aliases(client_group).iter().any(|a| up.contains(&a.to_uppercase()))
}

fn load_stored_profile(wb: &Connection, matter_code: &str) -> Option<MatterProfile> {
    wb.query_row(
        "SELECT matter_code, procedure_track, sub_track, instance_level, current_phase_key,
                our_role, our_entities, opponent_entities, third_party_entities,
                is_foreign_related, has_foreign_no_domicile, poa_status,
                patent_type, patent_title, priority_or_filing_date, challenged_claims,
                accused_product, claim_amount_wan, reasonable_expenses_wan,
                decision_or_ruling_no, decision_outcome, stay_status,
                presiding_judge, panel_members, clerk_name, clerk_contact,
                filing_date, statutory_trial_limit_date, updated_at
         FROM matter_profiles WHERE matter_code = ?1",
        params![matter_code],
        |r| {
            Ok(MatterProfile {
                matter_code: r.get(0)?,
                procedure_track: r.get(1)?,
                sub_track: r.get(2)?,
                instance_level: r.get(3)?,
                current_phase_key: r.get(4)?,
                our_role: r.get(5)?,
                our_entities: r.get(6)?,
                opponent_entities: r.get(7)?,
                third_party_entities: r.get(8)?,
                is_foreign_related: r.get::<_, i64>(9)? != 0,
                has_foreign_no_domicile: r.get::<_, i64>(10)? != 0,
                poa_status: r.get(11)?,
                patent_type: r.get(12)?,
                patent_title: r.get(13)?,
                priority_or_filing_date: r.get(14)?,
                challenged_claims: r.get(15)?,
                accused_product: r.get(16)?,
                claim_amount_wan: r.get(17)?,
                reasonable_expenses_wan: r.get(18)?,
                decision_or_ruling_no: r.get(19)?,
                decision_outcome: r.get(20)?,
                stay_status: r.get(21)?,
                presiding_judge: r.get(22)?,
                panel_members: r.get(23)?,
                clerk_name: r.get(24)?,
                clerk_contact: r.get(25)?,
                filing_date: r.get(26)?,
                statutory_trial_limit_date: r.get(27)?,
                updated_at: r.get(28)?,
            })
        },
    )
    .optional()
    .ok()
    .flatten()
}

pub fn save_matter_profile(wb: &Connection, profile: &MatterProfile) -> Result<()> {
    let now = now_iso();
    wb.execute(
        "INSERT OR REPLACE INTO matter_profiles (
            matter_code, procedure_track, sub_track, instance_level, current_phase_key,
            our_role, our_entities, opponent_entities, third_party_entities,
            is_foreign_related, has_foreign_no_domicile, poa_status,
            patent_type, patent_title, priority_or_filing_date, challenged_claims,
            accused_product, claim_amount_wan, reasonable_expenses_wan,
            decision_or_ruling_no, decision_outcome, stay_status,
            presiding_judge, panel_members, clerk_name, clerk_contact,
            filing_date, statutory_trial_limit_date, updated_at
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5,
            ?6, ?7, ?8, ?9,
            ?10, ?11, ?12,
            ?13, ?14, ?15, ?16,
            ?17, ?18, ?19,
            ?20, ?21, ?22,
            ?23, ?24, ?25, ?26,
            ?27, ?28, ?29
        )",
        params![
            profile.matter_code,
            profile.procedure_track,
            profile.sub_track,
            profile.instance_level,
            profile.current_phase_key,
            profile.our_role,
            profile.our_entities,
            profile.opponent_entities,
            profile.third_party_entities,
            if profile.is_foreign_related { 1 } else { 0 },
            if profile.has_foreign_no_domicile { 1 } else { 0 },
            profile.poa_status,
            profile.patent_type,
            profile.patent_title,
            profile.priority_or_filing_date,
            profile.challenged_claims,
            profile.accused_product,
            profile.claim_amount_wan,
            profile.reasonable_expenses_wan,
            profile.decision_or_ruling_no,
            profile.decision_outcome,
            profile.stay_status,
            profile.presiding_judge,
            profile.panel_members,
            profile.clerk_name,
            profile.clerk_contact,
            profile.filing_date,
            profile.statutory_trial_limit_date,
            now
        ],
    )?;
    Ok(())
}

fn infer_profile_from_matter(matter: &Matter) -> MatterProfile {
    let hay = format!("{} {} {}", matter.case_type, matter.docket_no, matter.title);
    let docket_up = matter.docket_no.to_uppercase();

    let procedure_track = if matter.case_type.contains("裁决")
        || hay.contains("知法裁")
        || hay.contains("专利侵权纠纷处理")
        || hay.contains("行政裁决")
    {
        "admin_ruling"
    } else if matter.case_type.contains("无效")
        || docket_up.starts_with("4W")
        || docket_up.starts_with("5W")
        || docket_up.starts_with("6W")
    {
        "patent_invalidation"
    } else if matter.case_type.contains("行政诉讼")
        || hay.contains("行初")
        || hay.contains("行终")
        || hay.contains("京73行")
    {
        "admin_litigation"
    } else if matter.case_type.contains("审查")
        || hay.contains("OA")
        || hay.contains("复审")
    {
        "patent_prosecution"
    } else if matter.case_type.contains("检测") || matter.case_type.contains("专项") {
        "pre_lit_testing"
    } else {
        "civil_litigation"
    }
    .to_string();

    let patent_type = infer_patent_type_from_str(&matter.patent_no, &matter.docket_no);
    let sub_track = match procedure_track.as_str() {
        "patent_invalidation" => {
            if docket_up.starts_with("5W") || patent_type == "实用新型" {
                "utility_5w".into()
            } else if docket_up.starts_with("6W") || patent_type == "外观设计" {
                "design_6w".into()
            } else {
                "invention_4w".into()
            }
        }
        "admin_litigation" => {
            if matter.parties.contains("国家知识产权局")
                || hay.contains("京73")
                || hay.contains("知行终")
            {
                "cnipa_validity".into()
            } else {
                "ruling_review".into()
            }
        }
        "admin_ruling" => "infringement_ruling".into(),
        "pre_lit_testing" => "sample_testing".into(),
        "patent_prosecution" => "oa_examination".into(),
        _ => {
            if hay.contains("技术秘密") {
                "trade_secret".into()
            } else {
                "patent_infringement".into()
            }
        }
    };

    let instance_level = match procedure_track.as_str() {
        "admin_ruling" => "行政处理".into(),
        "patent_invalidation" => "无效审查".into(),
        "pre_lit_testing" => "诉前阶段".into(),
        "patent_prosecution" => "实质审查".into(),
        _ => {
            if hay.contains("二审") || hay.contains("民终") || hay.contains("行终") {
                "二审".into()
            } else if hay.contains("再审") || hay.contains("民申") || hay.contains("行申") {
                "再审".into()
            } else if hay.contains("行为保全") || hay.contains("诉前禁令") {
                "诉前/行为保全".into()
            } else {
                "一审".into()
            }
        }
    };

    let (_, _, third, role_map) = extract_party_segments(&matter.parties);
    let mut our_role = String::new();
    let mut our_entities = String::new();
    let mut opp_parts = Vec::new();
    for (role, val) in &role_map {
        if role == "委托人" {
            our_role = "委托人".into();
            our_entities = val.clone();
            continue;
        }
        if role == "第三人" {
            if entity_matches_client(val, &matter.client_group)
                || matter.title.contains("作为第三人")
            {
                our_role = "第三人".into();
                our_entities = val.clone();
            }
            continue;
        }
        if entity_matches_client(val, &matter.client_group) {
            our_role = role.clone();
            our_entities = val.clone();
        } else {
            opp_parts.push(format!("{role}：{val}"));
        }
    }
    if our_role.is_empty() {
        our_role = if procedure_track == "patent_invalidation" {
            if matter.title.contains("被") || matter.title.contains("答辩") || matter.title.contains("专利权人") {
                "专利权人".into()
            } else {
                "请求人".into()
            }
        } else if matter.title.contains("作为第三人") {
            "第三人".into()
        } else if matter.title.contains("作为原告") {
            "原告".into()
        } else {
            get_track_def(&procedure_track)
                .valid_roles
                .first()
                .cloned()
                .unwrap_or_default()
        };
    }

    let is_foreign_related = contains_foreign_marker(&format!(
        "{} {} {}",
        matter.client_group, matter.parties, matter.title
    ));
    let has_foreign_no_domicile = is_foreign_related
        && contains_foreign_marker(&format!("{} {}", matter.parties, matter.client_group));

    let track_def = get_track_def(&procedure_track);
    let mut phase_key = track_def
        .stages
        .first()
        .map(|s| s.key.clone())
        .unwrap_or_default();

    // Quick stage heuristic from stage_summary / title
    let st_hay = format!("{} {}", matter.stage_summary, matter.title);
    match procedure_track.as_str() {
        "patent_invalidation" => {
            if st_hay.contains("决定") {
                phase_key = "decision_3m_sue".into();
            } else if st_hay.contains("口审") || st_hay.contains("口头审理") {
                phase_key = "oral_hearing".into();
            } else if st_hay.contains("二次") || st_hay.contains("转送") {
                phase_key = "second_exchange".into();
            } else if st_hay.contains("答辩") || st_hay.contains("补充") {
                phase_key = "first_round_1m".into();
            }
        }
        "civil_litigation" => {
            if st_hay.contains("判决") || (st_hay.contains("上诉") && !st_hay.contains("管辖")) {
                phase_key = "judgment_appeal".into();
            } else if st_hay.contains("开庭") || st_hay.contains("听证") {
                phase_key = "trial".into();
            } else if st_hay.contains("检测") || st_hay.contains("鉴定") || st_hay.contains("举证") {
                phase_key = "evidence_appraisal".into();
            } else if st_hay.contains("管辖") || st_hay.contains("答辩") || st_hay.contains("送达") {
                phase_key = "service_defense".into();
            }
        }
        "admin_litigation" => {
            if st_hay.contains("二审") || st_hay.contains("上诉") || instance_level == "二审" {
                phase_key = "judgment_supreme".into();
            } else if st_hay.contains("开庭") {
                phase_key = "court_trial".into();
            } else if st_hay.contains("公证") || st_hay.contains("海牙") {
                phase_key = "foreign_poa".into();
            } else if st_hay.contains("第三人") || st_hay.contains("答辩") {
                phase_key = "response_3rd".into();
            }
        }
        "admin_ruling" => {
            if st_hay.contains("决定") || st_hay.contains("裁决") {
                phase_key = "ruling_15d_sue".into();
            } else if st_hay.contains("口审") || st_hay.contains("调解") {
                phase_key = "oral_mediation".into();
            } else if st_hay.contains("答辩") || st_hay.contains("中止") {
                phase_key = "defense_stay".into();
            }
        }
        _ => {}
    }

    MatterProfile {
        matter_code: matter.matter_code.clone(),
        procedure_track,
        sub_track,
        instance_level,
        current_phase_key: phase_key,
        our_role,
        our_entities: if our_entities.is_empty() {
            matter.client_group.clone()
        } else {
            our_entities
        },
        opponent_entities: opp_parts.join("；"),
        third_party_entities: third,
        is_foreign_related,
        has_foreign_no_domicile,
        poa_status: if has_foreign_no_domicile {
            "涉外主体系境外无住所，需关注公证认证/海牙认证及30日特殊期限".into()
        } else {
            String::new()
        },
        patent_type,
        patent_title: matter.title.clone(),
        updated_at: now_iso(),
        ..Default::default()
    }
}

pub fn infer_and_hydrate_profile(
    _pepin: &Connection,
    wb: Option<&Connection>,
    matter: &Matter,
) -> MatterProfile {
    if let Some(wb_conn) = wb {
        if let Some(mut stored) = load_stored_profile(wb_conn, &matter.matter_code) {
            if stored.procedure_track.trim().is_empty() {
                stored = infer_profile_from_matter(matter);
                let _ = save_matter_profile(wb_conn, &stored);
            }
            return stored;
        }
        let inferred = infer_profile_from_matter(matter);
        let _ = save_matter_profile(wb_conn, &inferred);
        return inferred;
    }
    infer_profile_from_matter(matter)
}

pub fn list_related_matters_for_case(
    pepin: &Connection,
    wb: Option<&Connection>,
    matter_code: &str,
) -> Result<Vec<RelatedMatterLink>> {
    let today = today_date();
    let all_matters = crate::db::list_matters(pepin, today, None, None, true)?;
    let Some(current) = all_matters.iter().find(|m| m.matter_code == matter_code) else {
        return Ok(Vec::new());
    };

    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(current.matter_code.clone());

    // 1. Explicit rows in pepin.db `matter_relations`
    let mut explicit_codes: Vec<(String, String, String)> = Vec::new();
    if let Ok(mut stmt) = pepin.prepare(
        "SELECT CASE WHEN m1.matter_code = ?1 THEN m2.matter_code ELSE m1.matter_code END,
                r.relation_type, r.note
         FROM matter_relations r
         JOIN matters m1 ON m1.id = r.source_matter_id
         JOIN matters m2 ON m2.id = r.target_matter_id
         WHERE m1.matter_code = ?1 OR m2.matter_code = ?1",
    ) {
        if let Ok(rows) = stmt.query_map(params![matter_code], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        }) {
            for row in rows.flatten() {
                explicit_codes.push(row);
            }
        }
    }

    for (other_code, rel_type, note) in explicit_codes {
        if !seen.insert(other_code.clone()) {
            continue;
        }
        if let Some(other) = all_matters.iter().find(|m| m.matter_code == other_code) {
            let prof = infer_and_hydrate_profile(pepin, wb, other);
            let tdef = get_track_def(&prof.procedure_track);
            let phase_lbl = tdef
                .stages
                .iter()
                .find(|s| s.key == prof.current_phase_key)
                .map(|s| s.short_label.clone())
                .unwrap_or_default();
            out.push(RelatedMatterLink {
                matter_code: other.matter_code.clone(),
                title: other.title.clone(),
                procedure_track: prof.procedure_track,
                badge_label: tdef.badge_label,
                our_role: prof.our_role,
                docket_no: other.docket_no.clone(),
                current_phase_label: phase_lbl,
                relation_type: rel_type,
                relation_reason: if note.trim().is_empty() {
                    "已登记跨程序关联".into()
                } else {
                    note
                },
                is_explicit: true,
            });
        }
    }

    // 2. Automatic same-patent cross-track matching (e.g. ZL202210000001.X ties 民事/无效/行诉)
    let cur_pat = normalize_patent_key(&current.patent_no);
    if !cur_pat.is_empty() {
        for other in &all_matters {
            if seen.contains(&other.matter_code) {
                continue;
            }
            let other_pat = normalize_patent_key(&other.patent_no);
            if other_pat == cur_pat {
                seen.insert(other.matter_code.clone());
                let prof = infer_and_hydrate_profile(pepin, wb, other);
                let tdef = get_track_def(&prof.procedure_track);
                let phase_lbl = tdef
                    .stages
                    .iter()
                    .find(|s| s.key == prof.current_phase_key)
                    .map(|s| s.short_label.clone())
                    .unwrap_or_default();
                out.push(RelatedMatterLink {
                    matter_code: other.matter_code.clone(),
                    title: other.title.clone(),
                    procedure_track: prof.procedure_track,
                    badge_label: tdef.badge_label,
                    our_role: prof.our_role,
                    docket_no: other.docket_no.clone(),
                    current_phase_label: phase_lbl,
                    relation_type: "同一专利交叉程序".into(),
                    relation_reason: format!("同涉专利 {}", other.patent_no),
                    is_explicit: false,
                });
            }
        }
    }

    Ok(out)
}

pub fn get_matter_procedure_bundle(
    pepin: &Connection,
    wb: Option<&Connection>,
    matter_code: &str,
) -> Result<MatterProcedureBundle> {
    let today = today_date();
    let detail = crate::db::get_matter_detail(pepin, today, matter_code)?;
    let profile = infer_and_hydrate_profile(pepin, wb, &detail.matter);
    let track_def = get_track_def(&profile.procedure_track);
    let related_matters = list_related_matters_for_case(pepin, wb, matter_code)?;
    Ok(MatterProcedureBundle {
        matter_code: detail.matter.matter_code,
        profile,
        track_def,
        related_matters,
    })
}

pub fn list_all_matter_procedure_bundles(
    pepin: &Connection,
    wb: Option<&Connection>,
) -> Result<Vec<MatterProcedureBundle>> {
    let today = today_date();
    let matters = crate::db::list_matters(pepin, today, None, None, false)?;
    let mut out = Vec::with_capacity(matters.len());
    for m in &matters {
        let profile = infer_and_hydrate_profile(pepin, wb, m);
        let track_def = get_track_def(&profile.procedure_track);
        let related_matters = list_related_matters_for_case(pepin, wb, &m.matter_code).unwrap_or_default();
        out.push(MatterProcedureBundle {
            matter_code: m.matter_code.clone(),
            profile,
            track_def,
            related_matters,
        });
    }
    Ok(out)
}

pub fn update_matter_procedure_profile(
    pepin: &Connection,
    wb: &Connection,
    matter_code: &str,
    mut profile: MatterProfile,
) -> Result<MatterProcedureBundle> {
    profile.matter_code = matter_code.trim().to_string();
    let tdef = get_track_def(&profile.procedure_track);
    if profile.procedure_track != tdef.track {
        profile.procedure_track = tdef.track.clone();
    }
    if profile.procedure_track == "admin_ruling"
        && !profile.filing_date.trim().is_empty()
        && profile.statutory_trial_limit_date.trim().is_empty()
    {
        if let Ok(dl) = calculate_deadline("admin_ruling_trial_limit_3m", &profile.filing_date, None) {
            profile.statutory_trial_limit_date = dl.final_due_date;
        }
    }
    save_matter_profile(wb, &profile)?;

    let case_type = track_to_pepin_case_type(&profile.procedure_track);
    let now = now_iso();
    let _ = pepin.execute(
        "UPDATE matters SET case_type = ?1, updated_at = ?2 WHERE matter_code = ?3",
        params![case_type, now, profile.matter_code],
    );

    get_matter_procedure_bundle(pepin, Some(wb), &profile.matter_code)
}

pub fn add_matter_relation(
    pepin: &Connection,
    source_code: &str,
    target_code: &str,
    relation_type: Option<&str>,
    note: Option<&str>,
) -> Result<()> {
    if source_code.trim() == target_code.trim() {
        anyhow::bail!("不能关联案件自身");
    }
    let src_id: i64 = pepin
        .query_row(
            "SELECT id FROM matters WHERE matter_code = ?1",
            params![source_code.trim()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow!("未找到主案件: {source_code}"))?;
    let tgt_id: i64 = pepin
        .query_row(
            "SELECT id FROM matters WHERE matter_code = ?1",
            params![target_code.trim()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow!("未找到关联案件: {target_code}"))?;
    let now = now_iso();
    pepin.execute(
        "INSERT OR IGNORE INTO matter_relations (source_matter_id, target_matter_id, relation_type, note, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            src_id,
            tgt_id,
            relation_type.unwrap_or("平行程序协同"),
            note.unwrap_or(""),
            now
        ],
    )?;
    Ok(())
}

pub fn remove_matter_relation(pepin: &Connection, source_code: &str, target_code: &str) -> Result<()> {
    pepin.execute(
        "DELETE FROM matter_relations
         WHERE (source_matter_id = (SELECT id FROM matters WHERE matter_code = ?1)
                AND target_matter_id = (SELECT id FROM matters WHERE matter_code = ?2))
            OR (source_matter_id = (SELECT id FROM matters WHERE matter_code = ?2)
                AND target_matter_id = (SELECT id FROM matters WHERE matter_code = ?1))",
        params![source_code.trim(), target_code.trim()],
    )?;
    Ok(())
}

pub async fn parse_case_intake_async(
    config: AppConfig,
    raw_text: String,
    file_paths: Vec<String>,
    use_ai: bool,
) -> Result<CaseIntakeDraft> {
    let paths_clone = file_paths.clone();
    let extracted_chunks: Vec<String> = tokio::task::spawn_blocking(move || {
        paths_clone
            .into_iter()
            .filter_map(|p| {
                let pb = PathBuf::from(p.trim());
                if pb.exists() && pb.is_file() {
                    Some(format!(
                        "【文件: {}】\n{}",
                        pb.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                        extract_doc_head_text(&pb)
                    ))
                } else {
                    None
                }
            })
            .collect()
    })
    .await
    .unwrap_or_default();

    let combined = format!("{raw_text}\n{}", extracted_chunks.join("\n"));

    let mut draft = CaseIntakeDraft {
        procedure_track: "civil_litigation".into(),
        sub_track: "patent_infringement".into(),
        instance_level: "一审".into(),
        our_role: "原告".into(),
        create_starter_nodes: true,
        init_archive_folders: true,
        source_file_paths: file_paths.clone(),
        extracted_snippet: combined.chars().take(600).collect(),
        ..Default::default()
    };

    // Deterministic extraction of identifiers & procedure track
    if let Ok(re_docket) = Regex::new(r"[（(]20\d{2}[)）][^\s，。；、]{2,18}号") {
        if let Some(m) = re_docket.find(&combined) {
            draft.docket_no = m.as_str().to_string();
        }
    }
    if draft.docket_no.is_empty() {
        if let Ok(re_w) = Regex::new(r"\b([456]W\d{5,7})\b") {
            if let Some(m) = re_w.find(&combined.to_uppercase()) {
                draft.docket_no = m.as_str().to_string();
            }
        }
    }
    if let Ok(re_pat) = Regex::new(r"(?i)(?:ZL|CN)?20\d{2}[0-9\.]{7,11}[0-9X]?") {
        if let Some(m) = re_pat.find(&combined) {
            draft.patent_no = m.as_str().to_string();
        }
    }

    // Track detection
    if combined.contains("专利侵权纠纷处理")
        || combined.contains("知法裁")
        || combined.contains("行政裁决")
        || combined.contains("管理专利工作的部门")
        || combined.contains("市场监督管理局")
    {
        draft.procedure_track = "admin_ruling".into();
        draft.sub_track = "infringement_ruling".into();
        draft.instance_level = "行政处理".into();
        draft.our_role = if combined.contains("被请求人") || combined.contains("答辩") {
            "被请求人".into()
        } else {
            "请求人".into()
        };
    } else if combined.contains("无效宣告")
        || draft.docket_no.starts_with("4W")
        || draft.docket_no.starts_with("5W")
        || draft.docket_no.starts_with("6W")
    {
        draft.procedure_track = "patent_invalidation".into();
        draft.sub_track = if draft.docket_no.starts_with("5W") {
            "utility_5w".into()
        } else if draft.docket_no.starts_with("6W") {
            "design_6w".into()
        } else {
            "invention_4w".into()
        };
        draft.instance_level = "无效审查".into();
        draft.our_role = if combined.contains("请求人") && !combined.contains("专利权人") {
            "请求人".into()
        } else {
            "专利权人".into()
        };
    } else if combined.contains("行政诉讼")
        || combined.contains("京73行")
        || combined.contains("知行终")
        || combined.contains("北京知识产权法院")
    {
        draft.procedure_track = "admin_litigation".into();
        draft.sub_track = if combined.contains("处理决定") && !combined.contains("国家知识产权局") {
            "ruling_review".into()
        } else {
            "cnipa_validity".into()
        };
        draft.instance_level = if combined.contains("终") || combined.contains("二审") {
            "二审".into()
        } else {
            "一审".into()
        };
        draft.our_role = if combined.contains("第三人") {
            "第三人".into()
        } else {
            "原告".into()
        };
    } else if combined.contains("审查意见通知书") || combined.contains("复审") {
        draft.procedure_track = "patent_prosecution".into();
        draft.sub_track = if combined.contains("复审") {
            "reexamination".into()
        } else {
            "oa_examination".into()
        };
        draft.instance_level = "实质审查".into();
        draft.our_role = "申请人".into();
    } else if combined.contains("检测") && !combined.contains("起诉状") {
        draft.procedure_track = "pre_lit_testing".into();
        draft.sub_track = "sample_testing".into();
        draft.instance_level = "诉前阶段".into();
        draft.our_role = "委托人".into();
    }

    draft.patent_type = infer_patent_type_from_str(&draft.patent_no, &draft.docket_no);
    draft.is_foreign_related = contains_foreign_marker(&combined);
    draft.has_foreign_no_domicile = draft.is_foreign_related;

    // Auto-extract forum name & dates
    if let Ok(re_court) = Regex::new(
        r"([\u{4e00}-\u{9fa5}]{2,16}(?:高级人民法院|中级人民法院|知识产权法院|人民法院|知识产权局|国家知识产权局))",
    ) {
        if let Some(m) = re_court.find(&combined) {
            draft.forum = m.as_str().to_string();
        }
    }
    if draft.procedure_track == "admin_litigation" && draft.sub_track == "cnipa_validity" {
        if draft.forum.is_empty() {
            draft.forum = "北京知识产权法院".into();
        }
        draft.opponent_entities = "国家知识产权局".into();
    } else if draft.procedure_track == "patent_invalidation" && draft.forum.is_empty() {
        draft.forum = "国家知识产权局".into();
    }

    if let Ok(re_ymd) = Regex::new(r"(20\d{2})[-年/.](0?[1-9]|1[0-2])[-月/.](0?[1-9]|[12]\d|3[01])日?") {
        if let Some(cap) = re_ymd.captures(&combined) {
            if let (Ok(y), Ok(m), Ok(d)) = (
                cap[1].parse::<i32>(),
                cap[2].parse::<u32>(),
                cap[3].parse::<u32>(),
            ) {
                if let Some(nd) = NaiveDate::from_ymd_opt(y, m, d) {
                    draft.anchor_date = nd.format("%Y-%m-%d").to_string();
                }
            }
        }
    }

    // Optional AI structured enrichment via configured provider when requested
    if use_ai && config.is_ai_ready() && !combined.trim().is_empty() {
        let prompt = format!(
            "你是中国知识产权诉讼立案专家，请阅读以下新案材料，严格只返回 1 个合法 JSON 对象（无 Markdown 代码块）：
{{
  \"title\": \"简明专业案件标题（如：甲公司诉乙公司专利侵权纠纷）\",
  \"clientGroup\": \"我方委托客户简称（如：甲科技、乙制造等）\",
  \"procedureTrack\": \"只能选之一: civil_litigation | admin_ruling | patent_invalidation | admin_litigation | pre_lit_testing | patent_prosecution\",
  \"instanceLevel\": \"一审 | 二审 | 再审 | 行政处理 | 无效审查 | 诉前阶段\",
  \"ourRole\": \"原告 | 被告 | 第三人 | 上诉人 | 请求人 | 被请求人 | 专利权人 | 申请人\",
  \"ourEntities\": \"我方完整当事人名称\",
  \"opponentEntities\": \"对方完整当事人名称\",
  \"thirdPartyEntities\": \"第三人名称（没有留空）\",
  \"forum\": \"审理法院或行政机关（如某市中级人民法院/国家知识产权局/某市知识产权局）\",
  \"docketNo\": \"案号（如无则留空）\",
  \"patentNo\": \"专利号或申请号\",
  \"patentTitle\": \"发明/专利名称\",
  \"accusedProduct\": \"被控侵权产品或型号（没有留空）\",
  \"claimAmountWan\": 0,
  \"hasForeignNoDomicile\": false,
  \"anchorDate\": \"文书收文或发文日期 YYYY-MM-DD（未写则留空）\"
}}

材料正文:
{}",
            combined.chars().take(4200).collect::<String>()
        );
        if let Ok(client) = Client::builder().no_proxy().timeout(std::time::Duration::from_secs(24)).build() {
            if let Ok(resp) = config
                .post_chat_completions(&client)
                .json(&config.fast_chat_payload(
                    serde_json::json!([
                        {"role": "system", "content": "严格区分民事诉讼、地方专利行政裁决、国知局专利无效、专利行政诉讼，客观提取立案字段。"},
                        {"role": "user", "content": prompt}
                    ]),
                    0.1,
                    520,
                ))
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(val) = crate::config::parse_json_response(resp).await {
                        let content = val["choices"][0]["message"]["content"].as_str().unwrap_or("").trim();
                        let slice = content
                            .find('{')
                            .and_then(|s| content.rfind('}').map(|e| &content[s..=e]))
                            .unwrap_or(content);
                        if let Ok(parsed) = serde_json::from_str::<Value>(slice) {
                            draft.ai_used = true;
                            for (json_k, dst) in [
                                ("title", &mut draft.title),
                                ("clientGroup", &mut draft.client_group),
                                ("forum", &mut draft.forum),
                                ("docketNo", &mut draft.docket_no),
                                ("patentNo", &mut draft.patent_no),
                                ("patentTitle", &mut draft.patent_title),
                                ("ourEntities", &mut draft.our_entities),
                                ("opponentEntities", &mut draft.opponent_entities),
                                ("thirdPartyEntities", &mut draft.third_party_entities),
                                ("accusedProduct", &mut draft.accused_product),
                                ("ourRole", &mut draft.our_role),
                                ("instanceLevel", &mut draft.instance_level),
                            ] {
                                if let Some(s) = parsed[json_k].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                    *dst = s.to_string();
                                }
                            }
                            if let Some(tr) = parsed["procedureTrack"].as_str() {
                                if matches!(tr, "civil_litigation" | "admin_ruling" | "patent_invalidation" | "admin_litigation" | "pre_lit_testing" | "patent_prosecution") {
                                    draft.procedure_track = tr.to_string();
                                }
                            }
                            if let Some(amt) = parsed["claimAmountWan"].as_f64() {
                                if amt >= 0.0 {
                                    draft.claim_amount_wan = amt;
                                }
                            }
                            if let Some(f) = parsed["hasForeignNoDomicile"].as_bool() {
                                draft.has_foreign_no_domicile = f;
                                if f {
                                    draft.is_foreign_related = true;
                                }
                            }
                            if let Some(ad) = parsed["anchorDate"].as_str().and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()) {
                                draft.anchor_date = ad.format("%Y-%m-%d").to_string();
                            }
                        }
                    }
                }
            }
        }
    }

    // Populate title fallback if still blank
    if draft.title.trim().is_empty() && !raw_text.trim().is_empty() {
        let cleaned = raw_text
            .trim()
            .trim_start_matches("立案:")
            .trim_start_matches("立案：")
            .trim_start_matches("新案:")
            .trim_start_matches("新案：")
            .trim();
        draft.title = cleaned.chars().take(36).collect();
    }
    if draft.current_phase_key.is_empty() {
        draft.current_phase_key = get_track_def(&draft.procedure_track)
            .stages
            .first()
            .map(|s| s.key.clone())
            .unwrap_or_default();
    }

    // Match existing same-patent matters in pepin.db to suggest instant cross-track links
    let pat_key = normalize_patent_key(&draft.patent_no);
    let cfg_clone = config.clone();
    let hints: Vec<RelatedMatterLink> = tokio::task::spawn_blocking(move || {
        let Ok(pepin) = open_conn(&cfg_clone.db_path) else {
            return Vec::new();
        };
        let wb = open_workbench_conn(&cfg_clone.workbench_db_path).ok();
        let all = crate::db::list_matters(&pepin, today_date(), None, None, true).unwrap_or_default();
        let mut links = Vec::new();
        for m in all {
            if !pat_key.is_empty() && normalize_patent_key(&m.patent_no) == pat_key {
                let prof = infer_and_hydrate_profile(&pepin, wb.as_ref(), &m);
                let tdef = get_track_def(&prof.procedure_track);
                links.push(RelatedMatterLink {
                    matter_code: m.matter_code,
                    title: m.title,
                    procedure_track: prof.procedure_track,
                    badge_label: tdef.badge_label,
                    our_role: prof.our_role,
                    docket_no: m.docket_no,
                    current_phase_label: String::new(),
                    relation_type: "同一专利交叉程序".into(),
                    relation_reason: format!("同涉专利 {}", m.patent_no),
                    is_explicit: false,
                });
            }
        }
        links
    })
    .await
    .unwrap_or_default();

    draft.related_matter_codes = hints.iter().map(|h| h.matter_code.clone()).collect();
    draft.matched_related_hints = hints;

    Ok(draft)
}

fn generate_matter_code(pepin: &Connection, track: &str, client_group: &str) -> String {
    let track_prefix = match track {
        "admin_ruling" => 'R',
        "patent_invalidation" => 'W',
        "admin_litigation" => 'A',
        "pre_lit_testing" => 'T',
        "patent_prosecution" => 'O',
        _ => 'C',
    };
    let client_initial = client_group
        .chars()
        .find(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase());
    let prefix = match track {
        "civil_litigation" => client_initial.unwrap_or(track_prefix),
        _ => track_prefix,
    };
    let existing: HashSet<String> = pepin
        .prepare("SELECT matter_code FROM matters")
        .ok()
        .and_then(|mut st| {
            st.query_map([], |r| r.get::<_, String>(0))
                .ok()
                .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();

    for idx in 101..=9999 {
        let candidate = format!("{prefix}-{idx}");
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    format!("{prefix}-{}", chrono::Utc::now().timestamp() % 100000)
}

pub fn create_case_intake(
    pepin: &Connection,
    wb: &Connection,
    rules: &PocketRuleConfig,
    mut draft: CaseIntakeDraft,
) -> Result<CreateCaseIntakeResult> {
    if draft.title.trim().is_empty() {
        anyhow::bail!("请填写案件名称");
    }
    if draft.client_group.trim().is_empty() {
        draft.client_group = "默认客户".into();
    }

    let tdef = get_track_def(&draft.procedure_track);
    if draft.procedure_track != tdef.track {
        draft.procedure_track = tdef.track.clone();
    }
    if draft.current_phase_key.trim().is_empty() {
        draft.current_phase_key = tdef
            .stages
            .first()
            .map(|s| s.key.clone())
            .unwrap_or_default();
    }

    let matter_code = if draft.matter_code.trim().is_empty() {
        generate_matter_code(pepin, &draft.procedure_track, &draft.client_group)
    } else {
        draft.matter_code.trim().to_string()
    };

    let exists_cnt: i64 = pepin.query_row(
        "SELECT COUNT(*) FROM matters WHERE matter_code = ?1",
        params![matter_code],
        |r| r.get(0),
    )?;
    if exists_cnt > 0 {
        anyhow::bail!("案件编号 {matter_code} 已存在，请换一个编码或留空自动生成");
    }

    let case_type = track_to_pepin_case_type(&draft.procedure_track);
    let our_role = if draft.our_role.trim().is_empty() {
        tdef.valid_roles.first().cloned().unwrap_or_default()
    } else {
        draft.our_role.trim().to_string()
    };
    let our_ent = if draft.our_entities.trim().is_empty() {
        draft.client_group.trim().to_string()
    } else {
        draft.our_entities.trim().to_string()
    };
    let opp_ent = if draft.opponent_entities.trim().is_empty()
        && draft.procedure_track == "admin_litigation"
        && draft.sub_track == "cnipa_validity"
    {
        "国家知识产权局".to_string()
    } else {
        draft.opponent_entities.trim().to_string()
    };

    let mut party_segs = vec![format!("{our_role}：{our_ent}")];
    if !opp_ent.is_empty() {
        let opp_label = match (draft.procedure_track.as_str(), our_role.as_str()) {
            ("patent_invalidation", "专利权人") => "请求人",
            ("patent_invalidation", _) => "专利权人",
            ("admin_ruling", "请求人") => "被请求人",
            ("admin_ruling", _) => "请求人",
            ("civil_litigation" | "admin_litigation", "原告") => "被告",
            ("civil_litigation" | "admin_litigation", "上诉人") => "被上诉人",
            ("civil_litigation" | "admin_litigation", "第三人") => "原告/被告",
            _ => "对方",
        };
        party_segs.push(format!("{opp_label}：{opp_ent}"));
    }
    if !draft.third_party_entities.trim().is_empty() {
        party_segs.push(format!("第三人：{}", draft.third_party_entities.trim()));
    }
    let parties_str = party_segs.join("；");

    let today = today_date();
    let now = now_iso();
    let stage_label = tdef
        .stages
        .iter()
        .find(|s| s.key == draft.current_phase_key)
        .map(|s| s.label.clone())
        .unwrap_or_else(|| "立项建档".into());

    pepin.execute(
        "INSERT INTO matters (
            matter_code, client_group, case_type, title, docket_no, patent_no, forum,
            parties, health_status, stage_summary, client_visible, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '🟢 正常推进', ?9, 1, ?10, ?10)",
        params![
            matter_code,
            draft.client_group.trim(),
            case_type,
            draft.title.trim(),
            draft.docket_no.trim(),
            draft.patent_no.trim(),
            draft.forum.trim(),
            parties_str,
            format!("{}｜{}（{}）", tdef.label, stage_label, our_role),
            now
        ],
    )?;

    let mut trial_limit = String::new();
    let filing_anchor = if !draft.filing_date.trim().is_empty() {
        draft.filing_date.trim().to_string()
    } else if !draft.anchor_date.trim().is_empty() {
        draft.anchor_date.trim().to_string()
    } else {
        String::new()
    };
    if draft.procedure_track == "admin_ruling" && !filing_anchor.is_empty() {
        if let Ok(dl) = calculate_deadline("admin_ruling_trial_limit_3m", &filing_anchor, None) {
            trial_limit = dl.final_due_date;
        }
    }

    let profile = MatterProfile {
        matter_code: matter_code.clone(),
        procedure_track: draft.procedure_track.clone(),
        sub_track: draft.sub_track.clone(),
        instance_level: draft.instance_level.clone(),
        current_phase_key: draft.current_phase_key.clone(),
        our_role: our_role.clone(),
        our_entities: our_ent,
        opponent_entities: opp_ent,
        third_party_entities: draft.third_party_entities.trim().to_string(),
        is_foreign_related: draft.is_foreign_related || draft.has_foreign_no_domicile,
        has_foreign_no_domicile: draft.has_foreign_no_domicile,
        poa_status: draft.poa_status.clone(),
        patent_type: if draft.patent_type.trim().is_empty() {
            infer_patent_type_from_str(&draft.patent_no, &draft.docket_no)
        } else {
            draft.patent_type.clone()
        },
        patent_title: draft.patent_title.clone(),
        challenged_claims: draft.challenged_claims.clone(),
        accused_product: draft.accused_product.clone(),
        claim_amount_wan: draft.claim_amount_wan,
        reasonable_expenses_wan: draft.reasonable_expenses_wan,
        decision_or_ruling_no: draft.decision_or_ruling_no.clone(),
        presiding_judge: draft.presiding_judge.clone(),
        clerk_name: draft.clerk_name.clone(),
        clerk_contact: draft.clerk_contact.clone(),
        filing_date: filing_anchor.clone(),
        statutory_trial_limit_date: trial_limit.clone(),
        updated_at: now.clone(),
        ..Default::default()
    };
    save_matter_profile(wb, &profile)?;

    for rel_mc in &draft.related_matter_codes {
        if !rel_mc.trim().is_empty() {
            let _ = add_matter_relation(
                pepin,
                &matter_code,
                rel_mc,
                Some("交叉/关联程序"),
                Some("立案自动关联同专利程序"),
            );
        }
    }

    // Starter Procedure WBS Nodes tailored strictly to Chinese procedural law & our role
    let mut created_nodes = Vec::new();
    if draft.create_starter_nodes {
        let cal = HolidayCalendar::builtin();
        let anchor_ymd = if !draft.anchor_date.trim().is_empty() {
            draft.anchor_date.trim().to_string()
        } else if !draft.filing_date.trim().is_empty() {
            draft.filing_date.trim().to_string()
        } else {
            today.format("%Y-%m-%d").to_string()
        };
        let anchor_parsed = NaiveDate::parse_from_str(&anchor_ymd, "%Y-%m-%d").unwrap_or(today);
        let plus3wd = cal.add_workdays(anchor_parsed, 3).format("%Y-%m-%d").to_string();

        let mut specs: Vec<CreateNodeInput> = Vec::new();
        match draft.procedure_track.as_str() {
            "civil_litigation" => {
                if our_role == "被告" || our_role == "被申请人" || our_role == "被上诉人" {
                    let rule_id = if draft.has_foreign_no_domicile {
                        "civil_defense_foreign_30d"
                    } else {
                        "civil_defense_15d"
                    };
                    if let Ok(dl) = calculate_deadline(rule_id, &anchor_ymd, None) {
                        specs.push(CreateNodeInput {
                            matter_code: matter_code.clone(),
                            title: format!("答辩期及管辖权异议法定绝限（{}）", if draft.has_foreign_no_domicile { "涉外30日" } else { "境内15日" }),
                            node_kind: Some("法定期限".into()),
                            date_certainty: Some("正式日期".into()),
                            due_date: Some(dl.final_due_date),
                            window_label: Some(dl.basis),
                            source_ref: Some("立案起算日".into()),
                            client_visible: Some(true),
                            internal_draft_start: Some(dl.internal_draft_start),
                            internal_review_date: Some(dl.internal_review_date),
                            send_client_date: Some(dl.send_client_date),
                            ..Default::default()
                        });
                    }
                    specs.push(CreateNodeInput {
                        matter_code: matter_code.clone(),
                        title: "评估提起专利无效反制及管辖异议方案".into(),
                        node_kind: Some("内部任务".into()),
                        date_certainty: Some("内部计划".into()),
                        due_date: Some(plus3wd),
                        next_action: Some("核查涉案专利同族、先用权及管辖依据".into()),
                        ..Default::default()
                    });
                } else {
                    specs.push(CreateNodeInput {
                        matter_code: matter_code.clone(),
                        title: "确认法院立案受理、缴纳诉讼费及诉中保全评估".into(),
                        node_kind: Some("内部任务".into()),
                        date_certainty: Some("内部计划".into()),
                        due_date: Some(plus3wd),
                        ..Default::default()
                    });
                    specs.push(CreateNodeInput {
                        matter_code: matter_code.clone(),
                        title: format!("等待{}开庭/证据交换排期通知", if draft.forum.is_empty() { "法院" } else { &draft.forum }),
                        node_kind: Some("开庭/口审".into()),
                        date_certainty: Some("待通知".into()),
                        status: Some("待通知".into()),
                        ..Default::default()
                    });
                }
            }
            "admin_ruling" => {
                if our_role == "请求人" {
                    if let Ok(dl5) = calculate_deadline("admin_ruling_filing_5wd", &anchor_ymd, None) {
                        specs.push(CreateNodeInput {
                            matter_code: matter_code.clone(),
                            title: "跟进地方知产局立案审查通知（5个工作日）".into(),
                            node_kind: Some("内部任务".into()),
                            date_certainty: Some("正式日期".into()),
                            due_date: Some(dl5.final_due_date),
                            window_label: Some(dl5.basis),
                            ..Default::default()
                        });
                    }
                    if let Ok(dl3m) = calculate_deadline("admin_ruling_trial_limit_3m", &anchor_ymd, None) {
                        specs.push(CreateNodeInput {
                            matter_code: matter_code.clone(),
                            title: "专利侵权行政裁决3个月法定审限监控".into(),
                            node_kind: Some("法定期限".into()),
                            date_certainty: Some("预计窗口".into()),
                            due_date: Some(dl3m.final_due_date),
                            window_label: Some("自立案之日起3个月结案；不服处理决定起诉期仅15日".into()),
                            client_visible: Some(true),
                            ..Default::default()
                        });
                    }
                } else {
                    if let Ok(dl15) = calculate_deadline("admin_ruling_defense_15d", &anchor_ymd, None) {
                        specs.push(CreateNodeInput {
                            matter_code: matter_code.clone(),
                            title: "行政裁决被请求人提交答辩书并举证绝限（15日）".into(),
                            node_kind: Some("法定期限".into()),
                            date_certainty: Some("正式日期".into()),
                            due_date: Some(dl15.final_due_date),
                            window_label: Some(dl15.basis),
                            client_visible: Some(true),
                            ..Default::default()
                        });
                    }
                    specs.push(CreateNodeInput {
                        matter_code: matter_code.clone(),
                        title: "评估向国知局提专利无效并申请知产局中止行政处理".into(),
                        node_kind: Some("客户汇报".into()),
                        date_certainty: Some("内部计划".into()),
                        due_date: Some(plus3wd),
                        ..Default::default()
                    });
                }
            }
            "patent_invalidation" => {
                let (rule_id, title_str) = if our_role == "请求人" {
                    ("patent_invalid_supplement_1m", "请求人补充无效理由/新证据法定绝限（1个月）")
                } else {
                    ("patent_invalid_response_1m", "专利权人无效转送文件答辩与权要修改绝限（1个月不可延）")
                };
                if let Ok(dl) = calculate_deadline(rule_id, &anchor_ymd, None) {
                    specs.push(CreateNodeInput {
                        matter_code: matter_code.clone(),
                        title: title_str.into(),
                        node_kind: Some("法定期限".into()),
                        date_certainty: Some("正式日期".into()),
                        due_date: Some(dl.final_due_date),
                        window_label: Some(dl.basis),
                        client_visible: Some(true),
                        internal_draft_start: Some(dl.internal_draft_start),
                        internal_review_date: Some(dl.internal_review_date),
                        send_client_date: Some(dl.send_client_date),
                        ..Default::default()
                    });
                }
                specs.push(CreateNodeInput {
                    matter_code: matter_code.clone(),
                    title: "等待国知局合议组口头审理通知书（收到后7日交回执）".into(),
                    node_kind: Some("开庭/口审".into()),
                    date_certainty: Some("待通知".into()),
                    status: Some("待通知".into()),
                    ..Default::default()
                });
            }
            "admin_litigation" => {
                if draft.has_foreign_no_domicile {
                    specs.push(CreateNodeInput {
                        matter_code: matter_code.clone(),
                        title: "核办涉外主体资格与授权委托书公证/海牙认证转递".into(),
                        node_kind: Some("内部任务".into()),
                        date_certainty: Some("内部计划".into()),
                        due_date: Some(plus3wd.clone()),
                        ..Default::default()
                    });
                }
                if our_role == "第三人" || our_role == "被告" {
                    let rule_id = if draft.has_foreign_no_domicile {
                        "civil_defense_foreign_30d"
                    } else {
                        "civil_defense_15d"
                    };
                    if let Ok(dl) = calculate_deadline(rule_id, &anchor_ymd, None) {
                        specs.push(CreateNodeInput {
                            matter_code: matter_code.clone(),
                            title: format!("行政诉讼第三人/被告答辩意见期限（{}）", if draft.has_foreign_no_domicile { "30日" } else { "15日" }),
                            node_kind: Some("法定期限".into()),
                            date_certainty: Some("正式日期".into()),
                            due_date: Some(dl.final_due_date),
                            window_label: Some(dl.basis),
                            client_visible: Some(true),
                            ..Default::default()
                        });
                    }
                }
                specs.push(CreateNodeInput {
                    matter_code: matter_code.clone(),
                    title: format!("调阅原{}档案并准备法庭争议焦点预演", if draft.sub_track == "ruling_review" { "行政裁决" } else { "专利无效审查" }),
                    node_kind: Some("内部任务".into()),
                    date_certainty: Some("待通知".into()),
                    status: Some("待通知".into()),
                    ..Default::default()
                });
            }
            "patent_prosecution" => {
                specs.push(CreateNodeInput {
                    matter_code: matter_code.clone(),
                    title: "核查官方发文方式（电子无15日邮路）及对比文件分析".into(),
                    node_kind: Some("内部任务".into()),
                    date_certainty: Some("内部计划".into()),
                    due_date: Some(plus3wd),
                    ..Default::default()
                });
            }
            _ => {
                specs.push(CreateNodeInput {
                    matter_code: matter_code.clone(),
                    title: "明确委托范围、样品封存方案与实验室排期".into(),
                    node_kind: Some("内部任务".into()),
                    date_certainty: Some("内部计划".into()),
                    due_date: Some(plus3wd),
                    ..Default::default()
                });
            }
        }

        for spec in specs {
            if let Ok(n) = create_node(pepin, today, spec) {
                created_nodes.push(n);
            }
        }
    }

    let _ = create_event(
        pepin,
        today,
        CreateEventInput {
            matter_code: matter_code.clone(),
            event_date: Some(today.format("%Y-%m-%d").to_string()),
            category: Some("立项建档".into()),
            title: format!("完成【{}】正式立案建档", tdef.label),
            detail: Some(format!(
                "我方：{} · 审理机构：{} · 案号：{}",
                our_role, draft.forum, draft.docket_no
            )),
            source_channel: Some("casy-intake".into()),
            importance: Some("high".into()),
            ..Default::default()
        },
    );

    // Initialize 01..06 standard archive directory tree and register initial files if provided
    let mut archive_folder = None;
    let mut archived_files_count = 0usize;
    let detail = crate::db::get_matter_detail(pepin, today, &matter_code)?;
    if draft.init_archive_folders {
        let short_t: String = detail
            .matter
            .title
            .split('｜')
            .next()
            .unwrap_or(&detail.matter.title)
            .trim()
            .chars()
            .take(24)
            .collect();
        let sanitize = |s: &str| -> String {
            s.replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "_")
                .trim_matches(|c: char| c == ' ' || c == '.')
                .to_string()
        };
        let matter_dir = PathBuf::from(rules.archive_root.trim())
            .join(sanitize(&detail.matter.client_group))
            .join(format!("{}_{}", sanitize(&matter_code), sanitize(&short_t)));
        for stage in CANONICAL_STAGE_FOLDERS {
            let _ = fs::create_dir_all(matter_dir.join(stage));
        }
        archive_folder = Some(matter_dir.to_string_lossy().to_string());
    }

    if !draft.source_file_paths.is_empty() {
        let valid_files: Vec<String> = draft
            .source_file_paths
            .iter()
            .filter(|p| PathBuf::from(p.trim()).exists())
            .cloned()
            .collect();
        if !valid_files.is_empty() {
            let _ = register_external_files(
                wb,
                Some(pepin),
                &valid_files,
                &matter_code,
                Some("01 官方文书"),
            );
            archived_files_count = valid_files.len();
        }
    }

    let linked_matters = list_related_matters_for_case(pepin, Some(wb), &matter_code)?;
    let _ = dossier::update_dossier_entry; // keep import clean if unused

    Ok(CreateCaseIntakeResult {
        matter: detail.matter,
        profile,
        created_nodes,
        linked_matters,
        archive_folder,
        archived_files_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::setup_test_db;
    use tempfile::TempDir;

    #[test]
    fn test_four_tracks_profile_inference_and_cross_track_relations() {
        let (_ptmp, pepin) = setup_test_db();
        let tmp = TempDir::new().unwrap();
        let wb = open_workbench_conn(&tmp.path().join("wb.db")).unwrap();

        pepin
            .execute(
                "INSERT INTO matters (matter_code, client_group, case_type, title, docket_no, patent_no, forum, parties, stage_summary, created_at, updated_at)
                 VALUES
                 ('C-105', '甲科技(ALPHA)', '民事诉讼', '105号专利侵权民事诉讼 VS 乙制造', '（2026）示例民初105号', 'ZL202210000105.X', '示例市中级人民法院', '原告：ALPHA株式会社；被告：乙制造', '管辖裁定上诉中', '2026-12-01', '2026-12-01'),
                 ('W-105', '甲科技(ALPHA)', '专利无效', '105号专利无效宣告请求', '4W900105', 'ZL202210000105.X', '国家知识产权局', '请求人：丙公司；专利权人：ALPHA株式会社', '收到口审通知', '2026-12-01', '2026-12-01'),
                 ('A-105', '甲科技(ALPHA)', '行政诉讼', '105号专利行政诉讼（第三人）', '（2026）示例行初105号', 'ZL202210000105.X', '示例知识产权法院', '原告：丙公司；被告：国家知识产权局；第三人：ALPHA株式会社', '等待开庭', '2026-12-01', '2026-12-01'),
                 ('R-105', '甲科技(ALPHA)', '行政裁决', '行政裁决纠纷示例', '示例知法裁字〔2026〕8号', 'ZL202210000105.X', '示例市知识产权局', '请求人：ALPHA株式会社；被请求人：某制造企业', '', '2026-12-01', '2026-12-01')",
                [],
            )
            .unwrap();

        let b_civil = get_matter_procedure_bundle(&pepin, Some(&wb), "C-105").unwrap();
        assert_eq!(b_civil.profile.procedure_track, "civil_litigation");
        assert_eq!(b_civil.profile.our_role, "原告");
        assert!(b_civil.profile.has_foreign_no_domicile);
        assert_eq!(b_civil.profile.current_phase_key, "service_defense");

        let b_inv = get_matter_procedure_bundle(&pepin, Some(&wb), "W-105").unwrap();
        assert_eq!(b_inv.profile.procedure_track, "patent_invalidation");
        assert_eq!(b_inv.profile.our_role, "专利权人");
        assert_eq!(b_inv.profile.sub_track, "invention_4w");
        assert_eq!(b_inv.profile.current_phase_key, "oral_hearing");

        let b_adm = get_matter_procedure_bundle(&pepin, Some(&wb), "A-105").unwrap();
        assert_eq!(b_adm.profile.procedure_track, "admin_litigation");
        assert_eq!(b_adm.profile.our_role, "第三人");
        assert_eq!(b_adm.profile.sub_track, "cnipa_validity");

        let b_rul = get_matter_procedure_bundle(&pepin, Some(&wb), "R-105").unwrap();
        assert_eq!(b_rul.profile.procedure_track, "admin_ruling");
        assert_eq!(b_rul.profile.our_role, "请求人");

        // Same-patent cross-track linking ties all 4 procedures together automatically!
        assert!(b_civil.related_matters.iter().any(|r| r.matter_code == "W-105"));
        assert!(b_civil.related_matters.iter().any(|r| r.matter_code == "A-105"));
        assert!(b_civil.related_matters.iter().any(|r| r.matter_code == "R-105"));
    }

    #[test]
    fn test_smart_case_intake_creates_matter_profile_relations_and_starter_nodes() {
        let (_ptmp, pepin) = setup_test_db();
        let tmp = TempDir::new().unwrap();
        let wb = open_workbench_conn(&tmp.path().join("wb.db")).unwrap();

        let mut rules = PocketRuleConfig::default_for_machine();
        rules.archive_root = tmp.path().join("arc").to_string_lossy().to_string();

        // 1. Create an Admin Ruling case as 请求人
        let res1 = create_case_intake(
            &pepin,
            &wb,
            &rules,
            CaseIntakeDraft {
                title: "示例市知产局专利侵权行政裁决".into(),
                client_group: "甲科技(ALPHA)".into(),
                procedure_track: "admin_ruling".into(),
                sub_track: "infringement_ruling".into(),
                instance_level: "行政处理".into(),
                our_role: "请求人".into(),
                opponent_entities: "某汽车公司".into(),
                forum: "示例市知识产权局".into(),
                patent_no: "ZL202210000105.X".into(),
                filing_date: "2026-12-01".into(),
                anchor_date: "2026-12-01".into(),
                create_starter_nodes: true,
                init_archive_folders: true,
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(res1.matter.case_type, "行政裁决");
        assert_eq!(res1.profile.statutory_trial_limit_date, "2027-03-01");
        assert_eq!(res1.created_nodes.len(), 2);
        assert!(PathBuf::from(res1.archive_folder.unwrap()).join("01 官方文书").exists());

        // 2. Create Admin Litigation challenging CNIPA decision with foreign no-domicile flag -> auto links same patent!
        let res2 = create_case_intake(
            &pepin,
            &wb,
            &rules,
            CaseIntakeDraft {
                title: "ALPHA诉国知局无效决定行政诉讼".into(),
                client_group: "甲科技(ALPHA)".into(),
                procedure_track: "admin_litigation".into(),
                sub_track: "cnipa_validity".into(),
                instance_level: "一审".into(),
                our_role: "原告".into(),
                forum: "示例知识产权法院".into(),
                patent_no: "ZL202210000105.X".into(),
                has_foreign_no_domicile: true,
                anchor_date: "2026-12-02".into(),
                related_matter_codes: vec![res1.matter.matter_code.clone()],
                create_starter_nodes: true,
                init_archive_folders: true,
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(res2.profile.opponent_entities, "国家知识产权局");
        assert!(res2.linked_matters.iter().any(|l| l.matter_code == res1.matter.matter_code));
    }
}
