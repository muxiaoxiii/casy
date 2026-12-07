/// <reference types="vite/client" />
import { convertFileSrc, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AndroidStorageMode as DadaAndroidStorageMode,
  AppSettings as DadaAppSettings,
  DownloadedDoc as DadaDownloadedDoc,
  FallbackSessionSnapshot as DadaFallbackSnapshot,
  ImportTaskDocsResult as DadaImportTaskDocsResult,
  LegacyDocumentEntry as DadaLegacyDocumentEntry,
  LegacyExportResult as DadaLegacyExportResult,
  ParseBatchSummary as DadaParseBatchSummary,
  QueueSnapshot as DadaQueueSnapshot,
  RenameTemplate as DadaRenameTemplate,
  SubdirMode as DadaSubdirMode,
} from "../dadaduck/types";
import type {
  AgentQueueItem,
  AgentSessionMeta,
  AdoptRecommendationInput,
  AdoptRecommendationResult,
  AiConfigStatus,
  AiTestResult,
  AppUpdateInstallResult,
  AppUpdateStatus,
  ApprovalRequestEvent,
  BatchUpdateDossierInput,
  CalendarDayMark,
  CaseIntakeDraft,
  CloudAuditSummary,
  ContactRecord,
  CreateCaseIntakeResult,
  DossierSyncChange,
  SaveWebDavConfigInput,
  WebDavConfigStatus,
  WebDavSyncResult,
  WebDavTestResult,
  DailyBrief,
  DashboardData,
  DeadlineResult,
  DossierCollectionSummary,
  DossierEntry,
  DossierEvidenceAiInput,
  DossierEvidenceAiPreview,
  DossierInspectResult,
  DossierPageResult,
  DossierQueryRequest,
  DossierRoot,
  DossierSavedView,
  DossierSummary,
  DossierSyncTarget,
  DadaDuckIngestResult,
  DadaLegacyExportInput,
  EcosystemHealth,
  EventAiDraftInput,
  EventAiDraftPreview,
  EvidenceCollectionItem,
  ExportResult,
  ExtractedTaskDraft,
  FederationConfigStatus,
  FederationLoginInput,
  FederationTestResult,
  FeishuConfigStatus,
  FeishuSyncResult,
  FocusSession,
  FolderTidyPlan,
  FollowupTaskResult,
  JournalDraftAiInput,
  JournalDraftAiPreview,
  JournalNote,
  LegalPlaybook,
  LoadedSession,
  Matter,
  MatterDetail,
  MatterFile,
  MatterProcedureBundle,
  MatterProfile,
  NodeDependency,
  NodeDossierLinkItem,
  NodeItem,
  OrganizerBatchSummary,
  OrganizerExecuteItem,
  OrganizerOperationRecord,
  OrganizerRule,
  OrganizerUndoResult,
  PersonalBriefPayload,
  PocketAnalyzeResult,
  PocketCommitItem,
  PocketCommitResult,
  PocketOperationRecord,
  PocketRuleConfig,
  PocketUndoResult,
  ProcedureTrackDef,
  ProcessEvent,
  ProfessionalReportPreview,
  ProfessionalReportRequest,
  PublicConfigStatus,
  QuickQueryAnswer,
  QuickTodo,
  RecommendationBundle,
  RecommendationRequest,
  SandboxSeedResult,
  SandboxStatus,
  SaveAiConfigInput,
  SaveFederationConfigInput,
  SaveFeishuConfigInput,
  SaveUpdaterConfigInput,
  StageSummaryAiInput,
  StageSummaryAiPreview,
  StatutoryRuleMeta,
  SyncExecuteResult,
  SyncPreviewResult,
  TodayRhythm,
  UniversalInputPreview,
  UniversalSubmitInput,
  UniversalSubmitResult,
  UpdateCollectionItemInput,
  UpdateEventInput,
  UpdaterConfig,
  UpsertContactInput,
  UpsertOrganizerRuleInput,
  UpsertSyncTargetInput,
  UpsertWorkflowInput,
  WeeklySummary,
  WorkflowPreviewResult,
  WorkflowTemplate,
  WorkspaceSavedView,
} from "./types";

const devEventTarget = typeof EventTarget !== "undefined" ? new EventTarget() : null;

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__)
  );
}

export function isBackendAvailable(): boolean {
  return isTauriRuntime() || import.meta.env.DEV;
}

function emitDevEvent(name: string, payload: unknown): void {
  if (!devEventTarget) return;
  devEventTarget.dispatchEvent(new CustomEvent(name, { detail: payload }));
}

export async function invokeCmd<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isTauriRuntime()) {
    return tauriInvoke<T>(cmd, args);
  }
  if (!import.meta.env.DEV) {
    throw new Error("Tauri runtime unavailable");
  }
  const resp = await fetch("/__casy_dev_rpc", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ cmd, args: args ?? {} }),
  });
  const json = (await resp.json()) as { ok: boolean; data?: T; error?: string };
  if (!resp.ok || !json.ok) {
    throw new Error(json.error || `RPC ${cmd} failed (${resp.status})`);
  }

  // Simulate async Tauri push events in browser dev mode
  if (
    (cmd === "agent_send_message" || cmd === "agent_enqueue_message") &&
    args?.sessionId
  ) {
    setTimeout(() => {
      emitDevEvent("agent:done", { sessionId: args.sessionId });
    }, 60);
  } else if (
    cmd === "dadaduck_archive_demo_document" ||
    cmd === "dadaduck_parse_and_enqueue" ||
    cmd === "dadaduck_start_queue" ||
    cmd === "dadaduck_pause_queue" ||
    cmd === "dadaduck_resume_queue" ||
    cmd === "dadaduck_cancel_queue" ||
    cmd === "dadaduck_retry_failed" ||
    cmd === "dadaduck_clear_finished" ||
    cmd === "dadaduck_remove_queue_item" ||
    cmd === "dadaduck_clear_local_data" ||
    cmd === "dadaduck_update_item_case_number" ||
    cmd === "dadaduck_refresh_document_statuses" ||
    cmd === "dadaduck_retry_save_document" ||
    cmd === "dadaduck_remove_downloaded_file" ||
    cmd === "dadaduck_submit_identity" ||
    cmd === "dadaduck_respond_to_receipt"
  ) {
    void invokeCmd<DadaQueueSnapshot>("dadaduck_get_queue_snapshot")
      .then((snap) => emitDevEvent("dadaduck-queue-updated", snap))
      .catch(() => {});
  }

  return json.data as T;
}

const invoke = invokeCmd;

export function localTodayYmd(): string {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export const api = {
  getConfigStatus: () => invoke<PublicConfigStatus>("get_config_status"),
  aiGetConfigStatus: () => invoke<AiConfigStatus>("ai_get_config_status"),
  aiSaveConfig: (input: SaveAiConfigInput) =>
    invoke<AiConfigStatus>("ai_save_config", { input }),
  aiTestConnection: (input?: SaveAiConfigInput) =>
    invoke<AiTestResult>("ai_test_connection", { input }),
  checkEcosystemHealth: () => invoke<EcosystemHealth>("check_ecosystem_health"),
  getDashboard: () => invoke<DashboardData>("get_dashboard"),
  listMatters: (params?: { clientGroup?: string; search?: string; includeArchived?: boolean }) =>
    invoke<Matter[]>("list_matters", params ?? {}),
  getMatterDetail: (matterCode: string) =>
    invoke<MatterDetail>("get_matter_detail", { matterCode }),
  updateMatter: (
    matterCode: string,
    patch: {
      title?: string;
      caseType?: string;
      stageSummary?: string;
      healthStatus?: string;
      nextStepsSummary?: string;
      leadOwners?: string;
      docketNo?: string;
      patentNo?: string;
      forum?: string;
      parties?: string;
      clientVisible?: boolean;
    }
  ) => invoke<Matter>("update_matter", { matterCode, patch }),
  listNodes: (params?: {
    matterCode?: string;
    clientGroup?: string;
    status?: string;
    onlyOpen?: boolean;
    onlyNeedsReview?: boolean;
    search?: string;
  }) => invoke<NodeItem[]>("list_nodes", params ?? {}),
  createNode: (input: {
    matterCode: string;
    nodeCode?: string;
    title: string;
    nodeKind?: string;
    dateCertainty?: string;
    startDate?: string;
    dueDate?: string;
    dueTime?: string;
    windowLabel?: string;
    status?: string;
    assignee?: string;
    progressNote?: string;
    nextAction?: string;
    sourceRef?: string;
    reviewStatus?: string;
    wbsLevel?: string;
    parentId?: number | null;
    clientVisible?: boolean;
    internalDraftStart?: string;
    internalReviewDate?: string;
    sendClientDate?: string;
    finalSubmitNote?: string;
  }) => invoke<NodeItem>("create_node", { input }),
  createNodesBatch: (input: {
    matterCodes: string[];
    template: {
      matterCode: string;
      title: string;
      nodeKind?: string;
      dateCertainty?: string;
      startDate?: string;
      dueDate?: string;
      dueTime?: string;
      windowLabel?: string;
      status?: string;
      assignee?: string;
      progressNote?: string;
      nextAction?: string;
      sourceRef?: string;
      reviewStatus?: string;
      wbsLevel?: string;
      parentId?: number | null;
      clientVisible?: boolean;
      internalDraftStart?: string;
      internalReviewDate?: string;
      sendClientDate?: string;
      finalSubmitNote?: string;
    };
  }) => invoke<NodeItem[]>("create_nodes_batch", { input }),
  updateNode: (
    nodeCode: string,
    patch: {
      title?: string;
      nodeKind?: string;
      dateCertainty?: string;
      startDate?: string;
      dueDate?: string;
      dueTime?: string;
      windowLabel?: string;
      status?: string;
      reviewStatus?: string;
      assignee?: string;
      progressPct?: number;
      progressNote?: string;
      nextAction?: string;
      sourceRef?: string;
      wbsLevel?: string;
      parentId?: number | null;
      clientVisible?: boolean;
      internalDraftStart?: string;
      internalReviewDate?: string;
      sendClientDate?: string;
      finalSubmitNote?: string;
    }
  ) => invoke<NodeItem>("update_node", { nodeCode, patch }),
  batchUpdateNodes: (input: {
    nodeCodes: string[];
    status?: string;
    reviewStatus?: string;
    dueDate?: string;
    clientVisible?: boolean;
  }) => invoke<NodeItem[]>("batch_update_nodes", { input }),
  completeNodes: (nodeCodes: string[], note?: string) =>
    invoke<NodeItem[]>("complete_nodes", { nodeCodes, note }),
  deleteNodes: (nodeCodes: string[]) =>
    invoke<Record<string, unknown>>("delete_nodes", { nodeCodes }),
  listEvents: (matterCode?: string, limit?: number) =>
    invoke<ProcessEvent[]>("list_events", { matterCode, limit }),
  createEvent: (input: {
    matterCode: string;
    nodeId?: number | null;
    category?: string;
    title: string;
    detail?: string;
    eventDate?: string;
    importance?: string;
    localFilePath?: string;
  }) => invoke<ProcessEvent>("create_event", { input }),
  updateEvent: (eventId: number, patch: UpdateEventInput) =>
    invoke<ProcessEvent>("update_event", { eventId, patch }),
  enrichEventDraftAi: (input: EventAiDraftInput) =>
    invoke<EventAiDraftPreview>("enrich_event_draft_ai", { input }),
  enrichStageSummaryAi: (input: StageSummaryAiInput) =>
    invoke<StageSummaryAiPreview>("enrich_stage_summary_ai", { input }),
  enrichJournalDraftAi: (input: JournalDraftAiInput) =>
    invoke<JournalDraftAiPreview>("enrich_journal_draft_ai", { input }),
  listFiles: (matterCode?: string) => invoke<MatterFile[]>("list_files", { matterCode }),
  listWorkflows: () => invoke<WorkflowTemplate[]>("list_workflows"),
  applyWorkflow: (templateCode: string, matterCode: string, anchorDate: string) =>
    invoke<NodeItem[]>("apply_workflow", { templateCode, matterCode, anchorDate }),
  listDeadlineRules: () => invoke<StatutoryRuleMeta[]>("list_deadline_rules"),
  calculateDeadline: (ruleId: string, baseDate: string, customAmount?: number) =>
    invoke<DeadlineResult>("calculate_deadline", { ruleId, baseDate, customAmount }),
  getDailyBrief: (date?: string) => invoke<DailyBrief>("get_daily_brief", { date }),
  getWeeklySummary: (date?: string) => invoke<WeeklySummary>("get_weekly_summary", { date }),
  polishReport: (markdown: string, kind: "daily" | "weekly", model?: string) =>
    invoke<string>("polish_report", { markdown, kind, model }),
  exportReport: (params: {
    kind: "daily" | "weekly";
    format: "pdf" | "html" | "md";
    styleId: string;
    date: string;
    polishedNarrative?: string;
  }) => invoke<ExportResult>("export_report", params),
  previewProfessionalReport: (req: ProfessionalReportRequest) =>
    invoke<ProfessionalReportPreview>("preview_professional_report", { req }),
  exportProfessionalReport: (req: ProfessionalReportRequest, format: "pdf" | "html" | "png") =>
    invoke<ExportResult>("export_professional_report", { req, format }),
  saveReportPng: (filename: string, base64Png: string) =>
    invoke<ExportResult>("save_report_png", { filename, base64Png }),
  generatePersonalBrief: (kind: "morning" | "evening" | "todo" | "weekly", date?: string) =>
    invoke<PersonalBriefPayload>("generate_personal_brief", { kind, date }),
  exportHtmlSnapshotToPdf: (fileStem: string, html: string, layout?: string) =>
    invoke<ExportResult>("export_html_snapshot_to_pdf", { fileStem, html, layout }),
  exportHtmlSnapshotToPng: (fileStem: string, html: string, viewportWidth?: number) =>
    invoke<ExportResult>("export_html_snapshot_to_png", { fileStem, html, viewportWidth }),
  hydrateKeepsakeHtml: (html: string) =>
    invoke<string>("hydrate_keepsake_html_cmd", { html }),
  exportHtmlSnapshotToHtml: (fileStem: string, html: string) =>
    invoke<ExportResult>("export_html_snapshot_to_html", { fileStem, html }),

  // Emotional Rhythm & Focus
  getTodayRhythm: (date?: string) => invoke<TodayRhythm>("get_today_rhythm", { date }),
  toggleDailyPin: (nodeCode: string, date?: string) =>
    invoke<string[]>("toggle_daily_pin", { nodeCode, date }),
  autoRecommendTop3: (date?: string) => invoke<TodayRhythm>("auto_recommend_top3", { date }),
  recordFocusSession: (input: {
    matterCode: string;
    nodeCode: string;
    title: string;
    minutes: number;
    dateYmd?: string;
  }) => invoke<FocusSession>("record_focus_session", { input }),
  saveJournalNote: (kind: string, dateKey: string, mood: string, noteText: string) =>
    invoke<JournalNote>("save_journal_note", { kind, dateKey, mood, noteText }),
  loadJournalNote: (kind: string, dateKey: string) =>
    invoke<JournalNote | null>("load_journal_note", { kind, dateKey }),

  // Dossier & Case File Library
  dossierSync: () => invoke<DossierSummary>("dossier_sync"),
  dossierSummary: () => invoke<DossierSummary>("dossier_summary"),
  dossierList: (params?: {
    matterCode?: string;
    stageFolder?: string;
    partyRole?: string;
    smartView?: string;
    search?: string;
    sortBy?: string;
    limit?: number;
  }) => invoke<DossierEntry[]>("dossier_list", params ?? {}),
  dossierQueryPage: (req: DossierQueryRequest) =>
    invoke<DossierPageResult>("dossier_query_page", { req }),
  dossierInspect: (fullPath: string) =>
    invoke<DossierInspectResult>("dossier_inspect", { fullPath }),
  dossierUpdate: (
    entryId: number,
    patch: {
      matterCode?: string;
      secondaryMatters?: string;
      stageFolder?: string;
      partyRole?: string;
      evidenceNo?: string;
      formTags?: string;
      docDate?: string;
      starred?: boolean;
      notes?: string;
      pinLabel?: string;
      versionLabel?: string;
      familyDetached?: boolean;
      langVariant?: string;
      audienceScope?: string;
      counterpartKey?: string;
      translationStatus?: string;
    }
  ) => invoke<DossierEntry>("dossier_update", { entryId, patch }),
  dossierBatchUpdate: (input: BatchUpdateDossierInput) =>
    invoke<number>("dossier_batch_update", { input }),
  dossierAddRoot: (label: string, rootPath: string, defaultMatterCode?: string) =>
    invoke<DossierRoot>("dossier_add_root", { label, rootPath, defaultMatterCode }),
  dossierRelinkRoot: (rootId: number, newRootPath: string) =>
    invoke<DossierRoot>("dossier_relink_root", { rootId, newRootPath }),
  dossierRemoveRoot: (rootId: number) => invoke<void>("dossier_remove_root", { rootId }),
  dossierImportManifest: (
    manifestPath: string,
    virtualRootPath: string,
    label: string,
    defaultMatterCode?: string
  ) =>
    invoke<number>("dossier_import_manifest", {
      manifestPath,
      virtualRootPath,
      label,
      defaultMatterCode,
    }),
  dossierComputeHashes: (rootId?: number, maxMb?: number) =>
    invoke<number>("dossier_compute_hashes", { rootId, maxMb }),
  dossierCreateCollection: (params: {
    name: string;
    kind?: string;
    matterCode?: string;
    note?: string;
    entryIds: number[];
  }) => invoke<DossierCollectionSummary>("dossier_create_collection", params),
  dossierAddToCollection: (collectionId: number, entryIds: number[]) =>
    invoke<number>("dossier_add_to_collection", { collectionId, entryIds }),
  dossierRemoveFromCollection: (collectionId: number, entryIds: number[]) =>
    invoke<number>("dossier_remove_from_collection", { collectionId, entryIds }),
  dossierDeleteCollection: (collectionId: number) =>
    invoke<void>("dossier_delete_collection", { collectionId }),
  dossierExportCollection: (collectionId: number) =>
    invoke<ExportResult>("dossier_export_collection", { collectionId }),
  dossierSaveView: (name: string, queryJson: string) =>
    invoke<DossierSavedView>("dossier_save_view", { name, queryJson }),
  dossierDeleteView: (viewId: number) => invoke<void>("dossier_delete_view", { viewId }),
  dossierRegisterFiles: (paths: string[], matterCode?: string, stageFolder?: string) =>
    invoke<number>("dossier_register_files", { paths, matterCode, stageFolder }),
  dossierRematchAll: (onlyUnfiled = true) =>
    invoke<number>("dossier_rematch_all", { onlyUnfiled }),
  dossierExportCatalog: (matterCode?: string, format: "html" | "md" | "csv" = "html") =>
    invoke<ExportResult>("dossier_export_catalog", { matterCode, format }),
  pickLocalPaths: (directory: boolean, multiple: boolean) =>
    invoke<string[]>("pick_local_paths", { directory, multiple }),

  // Dynamic Legal Workflow Recommendations & Playbooks (v1.1)
  recommendForTarget: (req: RecommendationRequest) =>
    invoke<RecommendationBundle>("recommend_for_target", { req }),
  recommendAiEnrich: (req: RecommendationRequest) =>
    invoke<RecommendationBundle>("recommend_ai_enrich", { req }),
  adoptRecommendations: (input: AdoptRecommendationInput) =>
    invoke<AdoptRecommendationResult>("adopt_recommendations", { input }),
  listPlaybooks: () => invoke<LegalPlaybook[]>("list_playbooks"),
  upsertPlaybook: (playbook: LegalPlaybook) =>
    invoke<LegalPlaybook[]>("upsert_playbook", { playbook }),
  deletePlaybook: (id: string) => invoke<LegalPlaybook[]>("delete_playbook", { id }),
  resetPlaybooks: () => invoke<LegalPlaybook[]>("reset_playbooks"),

  // Omni-Pocket ("万能大口袋": AI 7-Slot Extraction + 2-Round Retrieval + Universal Input Router)
  pocketGetRules: () => invoke<PocketRuleConfig>("pocket_get_rules"),
  pocketSaveRules: (rules: PocketRuleConfig) =>
    invoke<PocketRuleConfig>("pocket_save_rules", { rules }),
  pocketAnalyzeFiles: (
    paths: string[],
    useAi = false,
    defaultMatterCode?: string,
    userNote?: string
  ) =>
    invoke<PocketAnalyzeResult>("pocket_analyze_files", {
      paths,
      useAi,
      defaultMatterCode,
      userNote,
    }),
  pocketPreviewInput: (rawText: string, defaultMatterCode?: string) =>
    invoke<UniversalInputPreview>("pocket_preview_input", { rawText, defaultMatterCode }),
  pocketEnrichInputAi: (rawText: string, defaultMatterCode?: string) =>
    invoke<UniversalInputPreview>("pocket_enrich_input_ai", { rawText, defaultMatterCode }),
  pocketSubmitInput: (input: UniversalSubmitInput) =>
    invoke<UniversalSubmitResult>("pocket_submit_input", { input }),
  pocketExecutePlan: (items: PocketCommitItem[]) =>
    invoke<PocketCommitResult>("pocket_execute_plan", { items }),
  pocketUndoBatch: (batchId: string) =>
    invoke<PocketUndoResult>("pocket_undo_batch", { batchId }),
  pocketListRecentBatches: (limit = 16) =>
    invoke<PocketOperationRecord[]>("pocket_list_recent_batches", { limit }),
  pocketSaveClipboardImage: (base64Data: string) =>
    invoke<string>("pocket_save_clipboard_image", { base64Data }),
  pocketAnswerQuery: (query: string, defaultMatterCode?: string) =>
    invoke<QuickQueryAnswer>("pocket_answer_query", { query, defaultMatterCode }),
  extractTasksFromText: (text: string, defaultMatterCodes?: string[]) =>
    invoke<ExtractedTaskDraft[]>("extract_tasks_from_text", { text, defaultMatterCodes }),

  // 4-Track IP Procedure & Case Intake Engine (v2.0)
  listProcedureTracks: () => invoke<ProcedureTrackDef[]>("list_procedure_tracks"),
  listMatterProcedureBundles: () =>
    invoke<MatterProcedureBundle[]>("list_matter_procedure_bundles"),
  getMatterProcedureBundle: (matterCode: string) =>
    invoke<MatterProcedureBundle>("get_matter_procedure_bundle", { matterCode }),
  updateMatterProcedureProfile: (matterCode: string, profile: MatterProfile) =>
    invoke<MatterProcedureBundle>("update_matter_procedure_profile", { matterCode, profile }),
  addMatterRelation: (
    sourceCode: string,
    targetCode: string,
    relationType?: string,
    note?: string
  ) => invoke<boolean>("add_matter_relation", { sourceCode, targetCode, relationType, note }),
  removeMatterRelation: (sourceCode: string, targetCode: string) =>
    invoke<boolean>("remove_matter_relation", { sourceCode, targetCode }),
  parseCaseIntake: (rawText?: string, filePaths?: string[], useAi = false) =>
    invoke<CaseIntakeDraft>("parse_case_intake", { rawText, filePaths, useAi }),
  createCaseIntake: (draft: CaseIntakeDraft) =>
    invoke<CreateCaseIntakeResult>("create_case_intake", { draft }),
  quickTodoList: (includeDone = false) =>
    invoke<QuickTodo[]>("quick_todo_list", { includeDone }),
  quickTodoCreate: (title: string, matterCode?: string, dueDate?: string) =>
    invoke<QuickTodo>("quick_todo_create", { title, matterCode, dueDate }),
  quickTodoToggle: (id: number, done: boolean) =>
    invoke<QuickTodo>("quick_todo_toggle", { id, done }),
  quickTodoUpdate: (
    id: number,
    patch: { title?: string; matterCode?: string; dueDate?: string }
  ) =>
    invoke<QuickTodo>("quick_todo_update", {
      id,
      title: patch.title,
      matterCode: patch.matterCode,
      dueDate: patch.dueDate,
    }),
  quickTodoDelete: (id: number) => invoke<boolean>("quick_todo_delete", { id }),

  // Maiia / Myna / Feishu
  maiiaDigest: (limit = 20, onlyUnacked = false) =>
    invoke<Record<string, unknown>>("maiia_digest", { limit, onlyUnacked }),
  maiiaSearch: (query: string, limit = 20) =>
    invoke<Record<string, unknown>>("maiia_search", { query, limit }),
  maiiaReadEmail: (folderPath: string) =>
    invoke<Record<string, unknown>>("maiia_read_email", { folderPath }),
  mynaSearch: (query: string, limit = 15) =>
    invoke<Record<string, unknown>>("myna_search", { query, limit }),
  feishuGetStatus: () => invoke<FeishuConfigStatus>("feishu_get_status"),
  feishuSaveConfig: (input: SaveFeishuConfigInput) =>
    invoke<FeishuConfigStatus>("feishu_save_config", { input }),
  syncFeishuPull: () => invoke<FeishuSyncResult>("sync_feishu_pull"),
  syncFeishuPush: () => invoke<FeishuSyncResult>("sync_feishu_push"),
  exportPepinSheet: (
    kind: "pem" | "wbs",
    matterCode?: string,
    format?: string,
    matterCodes?: string[],
    nodeCodes?: string[]
  ) =>
    invoke<Record<string, unknown>>("export_pepin_sheet", {
      kind,
      matterCode,
      matterCodes,
      nodeCodes,
      format,
    }),
  openLocalPath: (path: string, revealInFinder = false) =>
    invoke<void>("open_local_path", { path, revealInFinder }),

  // Native Rust AI Agent Harness
  agentListSessions: () => invoke<AgentSessionMeta[]>("agent_list_sessions"),
  agentCreateSession: (title?: string, model?: string) =>
    invoke<AgentSessionMeta>("agent_create_session", { title, model }),
  agentLoadSession: (sessionId: string) =>
    invoke<LoadedSession>("agent_load_session", { sessionId }),
  agentRenameSession: (sessionId: string, title: string) =>
    invoke<AgentSessionMeta>("agent_rename_session", { sessionId, title }),
  agentDeleteSession: (sessionId: string) =>
    invoke<void>("agent_delete_session", { sessionId }),
  agentCompactSession: (sessionId: string) =>
    invoke<LoadedSession>("agent_compact_session", { sessionId }),
  agentSendMessage: (
    sessionId: string,
    message: string,
    model: string,
    matterContext?: string
  ) => invoke<string>("agent_send_message", { sessionId, message, model, matterContext }),
  agentEnqueueMessage: (
    sessionId: string,
    message: string,
    mode: "steer" | "queue",
    model: string,
    matterContext?: string
  ) =>
    invoke<AgentQueueItem[]>("agent_enqueue_message", {
      sessionId,
      message,
      mode,
      model,
      matterContext,
    }),
  agentManageQueue: (
    sessionId: string,
    action: "list" | "remove" | "promote_to_steer",
    itemId?: string
  ) =>
    invoke<AgentQueueItem[]>("agent_manage_queue", {
      sessionId,
      action,
      itemId,
    }),
  agentListApprovals: (sessionId?: string) =>
    invoke<ApprovalRequestEvent[]>("agent_list_approvals", { sessionId }),
  agentResolveApproval: (approvalId: string, approved: boolean) =>
    invoke<boolean>("agent_resolve_approval", { approvalId, approved }),
  agentResolveAllApprovals: (sessionId?: string, approved = true) =>
    invoke<number>("agent_resolve_all_approvals", { sessionId, approved }),
  agentCancelRun: (sessionId: string) =>
    invoke<boolean>("agent_cancel_run", { sessionId }),
  agentExportDiagnostics: () =>
    invoke<ExportResult>("agent_export_diagnostics"),

  // Sandbox Mode & Demo Seed
  getSandboxStatus: () => invoke<SandboxStatus>("get_sandbox_status"),
  setSandboxMode: (enabled: boolean) => invoke<SandboxStatus>("set_sandbox_mode", { enabled }),
  seedSandboxDemoData: () => invoke<SandboxSeedResult>("seed_sandbox_demo_data"),
  seedSandboxMegaDossier: (count?: number) =>
    invoke<number>("seed_sandbox_mega_dossier", { count }),
  clearSandboxData: () => invoke<SandboxStatus>("clear_sandbox_data"),

  // DadaDuck Delivery Helpers
  dadaduckGetSettings: () => invoke<DadaAppSettings>("dadaduck_get_settings"),
  dadaduckUpdateSettings: (settings: DadaAppSettings) =>
    invoke<DadaAppSettings>("dadaduck_update_settings", { settings }),
  dadaduckSaveLawyerProfile: (name: string, mobileLast4: string, idLast4?: string | null) =>
    invoke<DadaAppSettings>("dadaduck_save_lawyer_profile", {
      name,
      mobileLast4,
      idLast4: idLast4 ?? null,
    }),
  dadaduckBatchSaveLawyerProfiles: (rawText: string) =>
    invoke<[DadaAppSettings, number]>("dadaduck_batch_save_lawyer_profiles", { rawText }),
  dadaduckDeleteLawyerProfile: (profileId: string) =>
    invoke<DadaAppSettings>("dadaduck_delete_lawyer_profile", { profileId }),
  dadaduckGetQueueSnapshot: () => invoke<DadaQueueSnapshot>("dadaduck_get_queue_snapshot"),
  dadaduckSupportsEmbeddedFallback: () => invoke<boolean>("dadaduck_supports_embedded_fallback"),
  dadaduckGetFallbackSession: () =>
    invoke<DadaFallbackSnapshot | null>("dadaduck_get_fallback_session"),
  dadaduckParseAndEnqueue: (rawInput: string) =>
    invoke<DadaParseBatchSummary>("dadaduck_parse_and_enqueue", { rawInput }),
  dadaduckStartQueue: () => invoke<boolean>("dadaduck_start_queue"),
  dadaduckRespondToReceipt: (promptId: string, submit: boolean, remember: boolean) =>
    invoke<DadaAppSettings>("dadaduck_respond_to_receipt", { promptId, submit, remember }),
  dadaduckPauseQueue: () => invoke<void>("dadaduck_pause_queue"),
  dadaduckResumeQueue: () => invoke<void>("dadaduck_resume_queue"),
  dadaduckCancelQueue: () => invoke<void>("dadaduck_cancel_queue"),
  dadaduckRetryFailed: () => invoke<boolean>("dadaduck_retry_failed"),
  dadaduckRemoveQueueItem: (taskId: string) =>
    invoke<void>("dadaduck_remove_queue_item", { taskId }),
  dadaduckClearFinished: () => invoke<void>("dadaduck_clear_finished"),
  dadaduckClearLocalData: () => invoke<DadaAppSettings>("dadaduck_clear_local_data"),
  dadaduckSubmitIdentity: (taskId: string, method: string, tail: string) =>
    invoke<void>("dadaduck_submit_identity", { taskId, method, tail }),
  dadaduckArchiveDemoDocument: () =>
    invoke<DadaDownloadedDoc>("dadaduck_archive_demo_document"),
  dadaduckOpenOutputDir: () => invoke<void>("dadaduck_open_output_dir"),
  dadaduckOpenDownload: (taskId: string, index: number, reveal = false) =>
    invoke<void>("dadaduck_open_download", { taskId, index, reveal }),
  dadaduckOpenExternalUrl: (url: string) =>
    invoke<void>("dadaduck_open_external_url", { url }),
  dadaduckRetrySaveDocument: (taskId: string, index: number) =>
    invoke<void>("dadaduck_retry_save_document", { taskId, index }),
  dadaduckRefreshDocumentStatuses: () =>
    invoke<string>("dadaduck_refresh_document_statuses"),
  dadaduckRemoveDownloadedFile: (taskId: string, index: number) =>
    invoke<void>("dadaduck_remove_downloaded_file", { taskId, index }),
  dadaduckUpdateItemCaseNumber: (taskId: string, caseNumber?: string | null) =>
    invoke<void>("dadaduck_update_item_case_number", {
      taskId,
      caseNumber: caseNumber ?? null,
    }),
  dadaduckPreviewArchivePath: (params: {
    subdirMode: DadaSubdirMode;
    renameTemplate: DadaRenameTemplate;
    customTemplate: string;
    prefixIndex: boolean;
    outputDir?: string | null;
    androidStorageMode?: DadaAndroidStorageMode | null;
    androidTreeLabel?: string | null;
  }) => invoke<string>("dadaduck_preview_archive_path", params),
  dadaduckScanLegacyDocuments: () =>
    invoke<DadaLegacyDocumentEntry[]>("dadaduck_scan_legacy_documents"),
  dadaduckOpenLegacyDocument: (path: string) =>
    invoke<void>("dadaduck_open_legacy_document", { path }),
  dadaduckExportLegacyDocuments: (items: DadaLegacyExportInput[]) =>
    invoke<DadaLegacyExportResult>("dadaduck_export_legacy_documents", { items }),
  dadaduckOpenFallbackBrowser: (taskId: string) =>
    invoke<DadaFallbackSnapshot>("dadaduck_open_fallback_browser", { taskId }),
  dadaduckFillFallbackCode: (code: string) =>
    invoke<void>("dadaduck_fill_fallback_code", { code }),
  dadaduckScanFallbackDocuments: () => invoke<void>("dadaduck_scan_fallback_documents"),
  dadaduckFocusFallbackWindow: () => invoke<void>("dadaduck_focus_fallback_window"),
  dadaduckCloseFallbackWindow: () => invoke<void>("dadaduck_close_fallback_window"),
  dadaduckImportTaskDocuments: (taskId: string, paths: string[]) =>
    invoke<DadaImportTaskDocsResult>("dadaduck_import_task_documents", { taskId, paths }),
  dadaduckMatchPreview: (
    caseNumber?: string | null,
    courtName?: string | null,
    docNames: string[] = []
  ) =>
    invoke<string | null>("dadaduck_match_preview", {
      caseNumber: caseNumber ?? null,
      courtName: courtName ?? null,
      docNames,
    }),
  dadaduckIngestTaskToCasy: (
    taskId: string,
    matterCodeOverride?: string | null,
    createMatterIfMissing = false
  ) =>
    invoke<DadaDuckIngestResult>("dadaduck_ingest_task_to_casy", {
      taskId,
      matterCodeOverride: matterCodeOverride ?? null,
      createMatterIfMissing,
    }),

  // Arrayo / Forel Organizer + Bilingual Dual-Track Sync
  organizerScanFolder: (folderPath: string, namingStyle?: string, organizeMode?: string) =>
    invoke<FolderTidyPlan>("organizer_scan_folder", { folderPath, namingStyle, organizeMode }),
  organizerExecutePlan: (items: OrganizerExecuteItem[]) =>
    invoke<OrganizerBatchSummary>("organizer_execute_plan", { items }),
  organizerRenameEntry: (entryId: number, newFileName: string) =>
    invoke<DossierEntry>("organizer_rename_entry", { entryId, newFileName }),
  organizerListRules: () => invoke<OrganizerRule[]>("organizer_list_rules"),
  organizerUpsertRule: (input: UpsertOrganizerRuleInput) =>
    invoke<OrganizerRule>("organizer_upsert_rule", { input }),
  organizerDeleteRule: (ruleId: number) => invoke<boolean>("organizer_delete_rule", { ruleId }),
  organizerDryRunRules: (folderPath: string) =>
    invoke<FolderTidyPlan>("organizer_dry_run_rules", { folderPath }),
  organizerRunRules: (folderPath: string) =>
    invoke<OrganizerBatchSummary>("organizer_run_rules", { folderPath }),
  organizerListBatches: (limit?: number) =>
    invoke<OrganizerOperationRecord[]>("organizer_list_batches", { limit }),
  organizerUndoBatch: (batchId: string) =>
    invoke<OrganizerUndoResult>("organizer_undo_batch", { batchId }),
  dossierLinkBilingual: (zhEntryId: number, enEntryId: number) =>
    invoke<string>("dossier_link_bilingual", { zhEntryId, enEntryId }),
  dossierUnlinkBilingual: (entryId: number) =>
    invoke<boolean>("dossier_unlink_bilingual", { entryId }),
  dossierCreateFollowupTask: (entryId: number, taskKind: string, dueDate?: string) =>
    invoke<FollowupTaskResult>("dossier_create_followup_task", { entryId, taskKind, dueDate }),
  syncTargetList: () => invoke<DossierSyncTarget[]>("sync_target_list"),
  syncTargetUpsert: (input: UpsertSyncTargetInput) =>
    invoke<DossierSyncTarget>("sync_target_upsert", { input }),
  syncTargetDelete: (targetId: number) => invoke<boolean>("sync_target_delete", { targetId }),
  syncTargetPreview: (targetId: number) => invoke<SyncPreviewResult>("sync_target_preview", { targetId }),
  syncTargetExecute: (
    targetId: number,
    pushMissing = true,
    pushOutdated = true,
    pullExtra = false
  ) =>
    invoke<SyncExecuteResult>("sync_target_execute", {
      targetId,
      pushMissing,
      pushOutdated,
      pullExtra,
    }),

  // Step 1-4 Polish APIs (Holidays, Workflows Studio, Events Loop, Contacts, Saved Views, Deps, Court DOCX)
  listCalendarMarks: (fromDate: string, toDate: string) =>
    invoke<CalendarDayMark[]>("list_calendar_marks", { fromDate, toDate }),
  previewWorkflow: (templateCode: string, anchorDate: string) =>
    invoke<WorkflowPreviewResult>("preview_workflow", { templateCode, anchorDate }),
  applyWorkflowSelected: (
    templateCode: string,
    matterCode: string,
    anchorDate: string,
    selectedKeys?: string[]
  ) =>
    invoke<NodeItem[]>("apply_workflow_selected", {
      templateCode,
      matterCode,
      anchorDate,
      selectedKeys,
    }),
  upsertWorkflowTemplate: (input: UpsertWorkflowInput) =>
    invoke<WorkflowTemplate>("upsert_workflow_template", { input }),
  deleteWorkflowTemplate: (id: number) =>
    invoke<boolean>("delete_workflow_template", { id }),
  resetBuiltinWorkflows: () =>
    invoke<WorkflowTemplate[]>("reset_builtin_workflows"),
  promoteEventToNode: (eventId: number, dueDate?: string, nodeKind?: string) =>
    invoke<NodeItem>("promote_event_to_node", { eventId, dueDate, nodeKind }),
  updateEventImportance: (eventId: number, importance: "key" | "normal") =>
    invoke<boolean>("update_event_importance", { eventId, importance }),
  deleteEvent: (eventId: number) => invoke<boolean>("delete_event", { eventId }),
  exportMatterChronicle: (matterCode: string) =>
    invoke<ExportResult>("export_matter_chronicle", { matterCode }),
  listContacts: (matterCode?: string) =>
    invoke<ContactRecord[]>("list_contacts", { matterCode }),
  upsertContact: (input: UpsertContactInput) =>
    invoke<ContactRecord>("upsert_contact", { input }),
  deleteContact: (id: number) => invoke<boolean>("delete_contact", { id }),
  savedViewList: (scope: string) =>
    invoke<WorkspaceSavedView[]>("saved_view_list", { scope }),
  savedViewUpsert: (
    scope: string,
    name: string,
    stateJson: string,
    id?: number | null,
    pinned?: boolean
  ) => invoke<WorkspaceSavedView>("saved_view_upsert", { id, scope, name, stateJson, pinned }),
  savedViewDelete: (id: number) => invoke<boolean>("saved_view_delete", { id }),
  nodeDepList: (matterCode?: string) =>
    invoke<NodeDependency[]>("node_dep_list", { matterCode }),
  nodeDepAdd: (fromNodeCode: string, toNodeCode: string) =>
    invoke<NodeDependency>("node_dep_add", { fromNodeCode, toNodeCode }),
  nodeDepRemove: (fromNodeCode: string, toNodeCode: string) =>
    invoke<boolean>("node_dep_remove", { fromNodeCode, toNodeCode }),
  nodeLinkDossierList: (nodeCode?: string, dossierEntryId?: number) =>
    invoke<NodeDossierLinkItem[]>("node_link_dossier_list", { nodeCode, dossierEntryId }),
  nodeLinkDossierAdd: (
    nodeCode: string,
    dossierEntryId: number,
    role?: string,
    note?: string
  ) =>
    invoke<NodeDossierLinkItem>("node_link_dossier_add", {
      nodeCode,
      dossierEntryId,
      role,
      note,
    }),
  nodeLinkDossierRemove: (nodeCode: string, dossierEntryId: number) =>
    invoke<boolean>("node_link_dossier_remove", { nodeCode, dossierEntryId }),
  dossierListCollectionItems: (collectionId: number) =>
    invoke<EvidenceCollectionItem[]>("dossier_list_collection_items", { collectionId }),
  dossierUpdateCollectionItem: (
    collectionId: number,
    entryId: number,
    patch: UpdateCollectionItemInput
  ) =>
    invoke<EvidenceCollectionItem[]>("dossier_update_collection_item", {
      collectionId,
      entryId,
      patch,
    }),
  dossierExportEvidenceDocx: (collectionId: number, customTitle?: string) =>
    invoke<ExportResult>("dossier_export_evidence_docx", { collectionId, customTitle }),
  dossierEnrichEvidenceAi: (input: DossierEvidenceAiInput) =>
    invoke<DossierEvidenceAiPreview>("dossier_enrich_evidence_ai", { input }),

  // WebDAV Sync & Cloud Dossier Follower
  webdavGetStatus: () => invoke<WebDavConfigStatus>("webdav_get_status"),
  webdavSaveConfig: (input: SaveWebDavConfigInput) =>
    invoke<WebDavConfigStatus>("webdav_save_config", { input }),
  webdavTestConnection: () => invoke<WebDavTestResult>("webdav_test_connection"),
  webdavSyncPush: () => invoke<WebDavSyncResult>("webdav_sync_push"),
  webdavSyncPull: () => invoke<WebDavSyncResult>("webdav_sync_pull"),
  dossierConfigureCloudRoot: (
    rootId: number,
    syncKey: string,
    cloudProvider: string,
    localPathOverride?: string
  ) =>
    invoke<DossierRoot>("dossier_configure_cloud_root", {
      rootId,
      syncKey,
      cloudProvider,
      localPathOverride,
    }),
  dossierAuditCloudSync: (rootId?: number) =>
    invoke<CloudAuditSummary>("dossier_audit_cloud_sync", { rootId }),
  dossierListSyncChanges: (rootId?: number, includeAcknowledged?: boolean, limit?: number) =>
    invoke<DossierSyncChange[]>("dossier_list_sync_changes", {
      rootId,
      includeAcknowledged,
      limit,
    }),
  dossierAckSyncChanges: (ids?: number[], rootId?: number) =>
    invoke<number>("dossier_ack_sync_changes", { ids, rootId }),

  // Federation (Maiia / Myna Local + External :44 / 302)
  federationGetStatus: () => invoke<FederationConfigStatus>("federation_get_status"),
  federationSaveConfig: (input: SaveFederationConfigInput) =>
    invoke<FederationConfigStatus>("federation_save_config", { input }),
  federationTestConnection: (input?: SaveFederationConfigInput) =>
    invoke<FederationTestResult>("federation_test_connection", { input }),
  federationLogin: (input: FederationLoginInput) =>
    invoke<FederationConfigStatus>("federation_login", { input }),

  // In-App Auto-Updater
  appGetUpdateConfig: () => invoke<UpdaterConfig>("app_get_update_config"),
  appSaveUpdateConfig: (input: SaveUpdaterConfigInput) =>
    invoke<UpdaterConfig>("app_save_update_config", { input }),
  appCheckUpdate: () => invoke<AppUpdateStatus>("app_check_update"),
  appInstallUpdate: (autoRelaunch = true) =>
    invoke<AppUpdateInstallResult>("app_install_update", { autoRelaunch }),
};

export function toAssetUrl(fullPath: string): string {
  if (!isTauriRuntime() && import.meta.env.DEV) {
    return `/__casy_dev_asset?path=${encodeURIComponent(fullPath)}`;
  }
  try {
    return convertFileSrc(fullPath);
  } catch {
    return fullPath;
  }
}

export function subscribeEvent<T>(name: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    if (import.meta.env.DEV && devEventTarget) {
      const listener = (ev: Event) => {
        handler((ev as CustomEvent<T>).detail);
      };
      devEventTarget.addEventListener(name, listener);
      return Promise.resolve(() => devEventTarget.removeEventListener(name, listener));
    }
    return Promise.resolve(() => {});
  }
  return listen<T>(name, (ev) => handler(ev.payload));
}
