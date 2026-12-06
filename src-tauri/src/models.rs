use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Matter {
    pub id: i64,
    pub matter_code: String,
    pub client_group: String,
    pub case_type: String,
    pub title: String,
    pub docket_no: String,
    pub patent_no: String,
    pub forum: String,
    pub parties: String,
    pub health_status: String,
    pub stage_summary: String,
    pub lead_owners: String,
    pub team_members: String,
    pub client_visible: bool,
    pub internal_docket_no: String,
    pub jinzhuli_no: String,
    pub myna_folder_path: String,
    pub maiia_case_line: String,
    pub next_steps_summary: String,
    pub feishu_record_id: String,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub open_nodes_count: i64,
    #[serde(default)]
    pub real_open_nodes_count: i64,
    #[serde(default)]
    pub waiting_nodes_count: i64,
    #[serde(default)]
    pub nearest_due_date: Option<String>,
    #[serde(default)]
    pub nearest_node_title: Option<String>,
    #[serde(default)]
    pub nearest_node_code: Option<String>,
    #[serde(default)]
    pub nearest_certainty: Option<String>,
    #[serde(default)]
    pub nearest_window_label: Option<String>,
    #[serde(default)]
    pub nearest_days_remaining: Option<i64>,
    #[serde(default)]
    pub is_quiet_waiting: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeItem {
    pub id: i64,
    pub node_code: String,
    pub matter_id: i64,
    pub parent_id: Option<i64>,
    pub wbs_level: String,
    pub sort_order: i64,
    pub title: String,
    pub node_kind: String,
    pub date_certainty: String,
    pub start_date: String,
    pub due_date: String,
    pub due_time: String,
    pub window_label: String,
    pub status: String,
    pub rag_status: String,
    pub assignee: String,
    pub progress_pct: i64,
    pub progress_note: String,
    pub next_action: String,
    pub source_ref: String,
    pub fee_rmb: f64,
    pub client_visible: bool,
    pub internal_draft_start: String,
    pub internal_review_date: String,
    pub send_client_date: String,
    pub final_submit_note: String,
    pub feishu_record_id: String,
    pub node_origin: String,
    pub review_status: String,
    pub created_at: String,
    pub updated_at: String,
    // Enriched fields
    pub matter_code: String,
    pub matter_title: String,
    pub client_group: String,
    pub days_remaining: Option<i64>,
    pub is_overdue: bool,
    pub needs_review: bool,
    pub child_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessEvent {
    pub id: i64,
    pub matter_id: i64,
    pub matter_code: String,
    pub node_id: Option<i64>,
    pub event_date: String,
    pub category: String,
    pub title: String,
    pub detail: String,
    pub local_file_path: String,
    pub external_url: String,
    pub maiia_folder_path: String,
    pub myna_doc_id: String,
    pub source_channel: String,
    pub importance: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatterFile {
    pub id: i64,
    pub matter_id: i64,
    pub matter_code: String,
    pub client_group: String,
    pub event_id: Option<i64>,
    pub node_id: Option<i64>,
    pub category: String,
    pub original_name: String,
    pub stored_rel_path: String,
    pub external_path: String,
    pub storage_mode: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub sha256: String,
    pub myna_doc_id: String,
    pub myna_folder_path: String,
    pub myna_sync_status: String,
    pub notes: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    pub id: i64,
    pub name: String,
    pub role: String,
    pub organization: String,
    pub contact_info: String,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatterDetail {
    pub matter: Matter,
    pub nodes: Vec<NodeItem>,
    pub events: Vec<ProcessEvent>,
    pub files: Vec<MatterFile>,
    pub contacts: Vec<Contact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardKpis {
    pub active_matters_count: i64,
    pub total_nodes_count: i64,
    pub open_nodes_count: i64,
    pub near_14d_count: i64,
    pub overdue_count: i64,
    pub needs_review_count: i64,
    pub total_files_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientGroupSummary {
    pub client_group: String,
    pub matter_count: i64,
    pub open_node_count: i64,
    pub nearest_due_date: Option<String>,
    pub nearest_title: Option<String>,
    pub matters: Vec<Matter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardData {
    pub today: String,
    pub kpis: DashboardKpis,
    pub urgent_nodes: Vec<NodeItem>,
    pub review_nodes: Vec<NodeItem>,
    pub client_groups: Vec<ClientGroupSummary>,
    pub recent_events: Vec<ProcessEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTemplate {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub anchor_label: String,
    pub default_parent_title: String,
    pub steps_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreateNodeInput {
    pub matter_code: String,
    pub node_code: Option<String>,
    pub title: String,
    pub node_kind: Option<String>,
    pub date_certainty: Option<String>,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub due_time: Option<String>,
    pub window_label: Option<String>,
    pub status: Option<String>,
    pub assignee: Option<String>,
    pub progress_note: Option<String>,
    pub next_action: Option<String>,
    pub source_ref: Option<String>,
    pub review_status: Option<String>,
    pub wbs_level: Option<String>,
    pub parent_id: Option<i64>,
    pub client_visible: Option<bool>,
    pub internal_draft_start: Option<String>,
    pub internal_review_date: Option<String>,
    pub send_client_date: Option<String>,
    pub final_submit_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreateNodeBatchInput {
    pub matter_codes: Vec<String>,
    pub template: CreateNodeInput,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNodeInput {
    pub title: Option<String>,
    pub node_kind: Option<String>,
    pub date_certainty: Option<String>,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub due_time: Option<String>,
    pub window_label: Option<String>,
    pub status: Option<String>,
    pub review_status: Option<String>,
    pub assignee: Option<String>,
    pub progress_pct: Option<i64>,
    pub progress_note: Option<String>,
    pub next_action: Option<String>,
    pub source_ref: Option<String>,
    pub wbs_level: Option<String>,
    /// Pass -1 to detach parent_id to NULL, or positive id to attach.
    pub parent_id: Option<i64>,
    pub client_visible: Option<bool>,
    pub internal_draft_start: Option<String>,
    pub internal_review_date: Option<String>,
    pub send_client_date: Option<String>,
    pub final_submit_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BatchUpdateNodesInput {
    pub node_codes: Vec<String>,
    pub status: Option<String>,
    pub review_status: Option<String>,
    pub due_date: Option<String>,
    pub client_visible: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMatterInput {
    pub title: Option<String>,
    pub case_type: Option<String>,
    pub stage_summary: Option<String>,
    pub health_status: Option<String>,
    pub next_steps_summary: Option<String>,
    pub lead_owners: Option<String>,
    pub docket_no: Option<String>,
    pub patent_no: Option<String>,
    pub forum: Option<String>,
    pub parties: Option<String>,
    pub client_visible: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreateEventInput {
    pub matter_code: String,
    pub node_id: Option<i64>,
    pub event_date: Option<String>,
    pub category: Option<String>,
    pub title: String,
    pub detail: Option<String>,
    pub source_channel: Option<String>,
    pub importance: Option<String>,
    #[serde(default)]
    pub local_file_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEventInput {
    pub matter_code: Option<String>,
    pub event_date: Option<String>,
    pub category: Option<String>,
    pub title: Option<String>,
    pub detail: Option<String>,
    pub importance: Option<String>,
    pub local_file_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStepSpec {
    pub key: String,
    pub title: String,
    #[serde(alias = "date_mode")]
    pub date_mode: String,
    #[serde(default, alias = "offset_value")]
    pub offset_value: Option<i32>,
    #[serde(default, alias = "duration_workdays")]
    pub duration_workdays: Option<i32>,
    #[serde(default, alias = "ref_step_key")]
    pub ref_step_key: Option<String>,
    #[serde(default, alias = "deadline_rule_id")]
    pub deadline_rule_id: Option<String>,
    #[serde(default, alias = "node_kind")]
    pub node_kind: Option<String>,
    #[serde(default, alias = "date_certainty")]
    pub date_certainty: Option<String>,
    #[serde(default, alias = "default_status")]
    pub default_status: Option<String>,
    #[serde(default, alias = "next_action")]
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPreviewStep {
    pub key: String,
    pub title: String,
    pub node_kind: String,
    pub date_certainty: String,
    pub default_status: String,
    pub start_date: String,
    pub due_date: String,
    pub derivation_note: String,
    pub holiday_verified: bool,
    pub next_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPreviewResult {
    pub template_code: String,
    pub template_name: String,
    pub parent_title: String,
    pub anchor_date: String,
    pub steps: Vec<WorkflowPreviewStep>,
    pub has_unverified_year: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpsertWorkflowInput {
    pub id: Option<i64>,
    pub code: Option<String>,
    pub name: String,
    pub category: String,
    pub anchor_label: String,
    pub default_parent_title: String,
    pub description: String,
    pub steps: Vec<WorkflowStepSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactRecord {
    pub id: i64,
    pub name: String,
    pub role: String,
    pub organization: String,
    pub contact_info: String,
    pub notes: String,
    pub matter_codes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpsertContactInput {
    pub id: Option<i64>,
    pub name: String,
    pub role: String,
    pub organization: String,
    pub contact_info: String,
    pub notes: String,
    #[serde(default)]
    pub matter_codes: Vec<String>,
}
