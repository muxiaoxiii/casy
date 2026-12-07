export type ViewId =
  | "today"
  | "schedule"
  | "cases"
  | "dossier"
  | "reports";

export type MatterDetailTab = "plan" | "dossier" | "contacts" | "profile";
export type CaseViewTab = MatterDetailTab;

export interface NodeOptimisticPatch {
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
  clientVisible?: boolean;
  internalDraftStart?: string;
  internalReviewDate?: string;
  sendClientDate?: string;
}

export type ThemeId =
  | "rice-paper"
  | "judicial-light"
  | "chambers-dark"
  | "celadon"
  | "vellum-sand"
  | "obsidian-gold";

export interface ThemeMeta {
  id: ThemeId;
  label: string;
  subtitle: string;
  swatchBg: string;
  swatchCard: string;
  swatchAccent: string;
  isDark: boolean;
}

export const CASY_THEMES: ThemeMeta[] = [
  {
    id: "rice-paper",
    label: "宣纸朱批",
    subtitle: "手工微纹宣纸 · 朱砂朱批",
    swatchBg: "#f2e8d4",
    swatchCard: "#fcf6e8",
    swatchAccent: "#933c2e",
    isDark: false,
  },
  {
    id: "judicial-light",
    label: "卷宗白昼",
    subtitle: "冷冽法庭白 · 钴蓝高亮",
    swatchBg: "#f4f6fa",
    swatchCard: "#ffffff",
    swatchAccent: "#1a4ed8",
    isDark: false,
  },
  {
    id: "chambers-dark",
    label: "深夜书房",
    subtitle: "静谧墨蓝夜读 · 高对比护眼",
    swatchBg: "#0a101d",
    swatchCard: "#131e33",
    swatchAccent: "#82aaff",
    isDark: true,
  },
  {
    id: "celadon",
    label: "青瓷宋韵",
    subtitle: "汝窑天青釉 · 松烟墨绿",
    swatchBg: "#edf2ee",
    swatchCard: "#f9fbf9",
    swatchAccent: "#2e6051",
    isDark: false,
  },
  {
    id: "vellum-sand",
    label: "暖砂羊皮",
    subtitle: "温润典籍米纸 · 陶褐深棕",
    swatchBg: "#f8f4ec",
    swatchCard: "#fffdf8",
    swatchAccent: "#7d4a2d",
    isDark: false,
  },
  {
    id: "obsidian-gold",
    label: "黑金合伙人",
    subtitle: "黑曜石桌面 · 鎏金卷宗章",
    swatchBg: "#11100e",
    swatchCard: "#1b1915",
    swatchAccent: "#d8ad54",
    isDark: true,
  },
];

export interface PublicConfigStatus {
  mimoConfigured: boolean;
  mimoBaseUrl: string;
  availableModels: string[];
  defaultModel: string;
  fastModel?: string;
  providerLabel?: string;
  aiSource?: string;
  dbPath: string;
  workbenchDbPath: string;
  dbExists: boolean;
  reportsDir: string;
  sessionsDir: string;
  maiiaUrl: string;
  mynaUrl: string;
  mynaWebUrl: string;
  sandboxMode?: boolean;
  casyDataDir?: string;
}

export interface AiConfigStatus {
  configured: boolean;
  source: "local_ui" | "env" | "myna" | "none" | string;
  providerLabel: string;
  baseUrl: string;
  hasApiKey: boolean;
  apiKeyMasked: string;
  defaultModel: string;
  fastModel: string;
  availableModels: string[];
  extraModels: string[];
  configPath: string;
  sandboxMode: boolean;
}

export interface SaveAiConfigInput {
  providerLabel: string;
  baseUrl: string;
  apiKey?: string;
  clearApiKey?: boolean;
  defaultModel: string;
  fastModel: string;
  extraModels: string[];
}

export interface AiTestResult {
  ok: boolean;
  model: string;
  latencyMs: number;
  replyPreview: string;
  error?: string | null;
}

export interface SandboxStatus {
  sandboxMode: boolean;
  casyDataDir: string;
  dbPath: string;
  workbenchDbPath: string;
  reportsDir: string;
  mockDossiersDir: string;
  mattersCount: number;
  nodesCount: number;
  dossierCount: number;
  feishuIsolated: boolean;
}

export interface SandboxSeedResult {
  ok: boolean;
  mattersCount: number;
  nodesCount: number;
  eventsCount: number;
  dossierCount: number;
  sampleFiles: string[];
  inboxSamplePath: string;
}

export interface FederationConfigStatus {
  mode: "auto" | "local" | "remote" | string;
  localMaiiaUrl: string;
  localMynaUrl: string;
  externalPort: string;
  remoteMaiiaUrl: string;
  remoteMynaUrl: string;
  tenant: string;
  hasAuthToken: boolean;
  authTokenMasked: string;
  tokenSource: "local_ui" | "env" | "myna" | "maiia_gate" | "none" | string;
  configPath: string;
  sandboxMode: boolean;
}

export interface SaveFederationConfigInput {
  mode: string;
  localMaiiaUrl: string;
  localMynaUrl: string;
  externalPort: string;
  remoteMaiiaUrl: string;
  remoteMynaUrl: string;
  tenant: string;
  authToken?: string;
  clearAuthToken?: boolean;
}

export interface FederationLoginInput {
  tenantId: string;
  passcode: string;
}

export interface FederationServiceProbe {
  ok: boolean;
  route: string;
  resolvedUrl: string;
  latencyMs: number;
  statusCode: number;
  principal: string;
  error?: string | null;
}

export interface FederationTestResult {
  maiia: FederationServiceProbe;
  myna: FederationServiceProbe;
}

export interface EcosystemHealth {
  sqliteOk: boolean;
  maiiaOk: boolean;
  mynaOk: boolean;
  maiiaRoute?: string;
  mynaRoute?: string;
  mimoConfigured: boolean;
  feishuConfigured?: boolean;
}

export interface FeishuConfigStatus {
  configured: boolean;
  canPull: boolean;
  source: "casy_local" | "pepin_env" | "unconfigured" | string;
  appId: string;
  hasAppSecret: boolean;
  maskedSecret: string;
  appToken: string;
  appUrl: string;
  lastPullAt: string;
  lastPushAt: string;
}

export interface SaveFeishuConfigInput {
  appId: string;
  appSecret?: string;
  appTokenOrUrl: string;
}

export interface FeishuSyncResult {
  ok: boolean;
  direction: "pull" | "push" | string;
  appToken: string;
  appUrl: string;
  mattersCount: number;
  nodesCount: number;
  contactsCount: number;
  createdMatters: number;
  updatedMatters: number;
  createdNodes: number;
  updatedNodes: number;
  backfilledNodes: number;
  syncedAt: string;
}

export interface Matter {
  id: number;
  matterCode: string;
  clientGroup: string;
  caseType: string;
  title: string;
  docketNo: string;
  patentNo: string;
  forum: string;
  parties: string;
  healthStatus: string;
  stageSummary: string;
  leadOwners: string;
  teamMembers: string;
  clientVisible: boolean;
  internalDocketNo: string;
  jinzhuliNo: string;
  mynaFolderPath: string;
  maiiaCaseLine: string;
  nextStepsSummary: string;
  feishuRecordId: string;
  archived: boolean;
  createdAt: string;
  updatedAt: string;
  openNodesCount: number;
  realOpenNodesCount: number;
  waitingNodesCount: number;
  nearestDueDate?: string | null;
  nearestNodeTitle?: string | null;
  nearestNodeCode?: string | null;
  nearestCertainty?: string | null;
  nearestWindowLabel?: string | null;
  nearestDaysRemaining?: number | null;
  isQuietWaiting: boolean;
}

export interface NodeItem {
  id: number;
  nodeCode: string;
  matterId: number;
  parentId?: number | null;
  wbsLevel: string;
  sortOrder: number;
  title: string;
  nodeKind: string;
  dateCertainty: string;
  startDate: string;
  dueDate: string;
  dueTime: string;
  windowLabel: string;
  status: string;
  ragStatus: string;
  assignee: string;
  progressPct: number;
  progressNote: string;
  nextAction: string;
  sourceRef: string;
  feeRmb: number;
  clientVisible: boolean;
  internalDraftStart: string;
  internalReviewDate: string;
  sendClientDate: string;
  finalSubmitNote: string;
  feishuRecordId: string;
  nodeOrigin: string;
  reviewStatus: string;
  createdAt: string;
  updatedAt: string;
  matterCode: string;
  matterTitle: string;
  clientGroup: string;
  daysRemaining?: number | null;
  isOverdue: boolean;
  needsReview: boolean;
  childCount: number;
}

export interface ProcessEvent {
  id: number;
  matterId: number;
  matterCode: string;
  nodeId?: number | null;
  eventDate: string;
  category: string;
  title: string;
  detail: string;
  localFilePath: string;
  externalUrl: string;
  maiiaFolderPath: string;
  mynaDocId: string;
  sourceChannel: string;
  importance: string;
  createdAt: string;
}

export interface UpdateEventInput {
  matterCode?: string;
  eventDate?: string;
  category?: string;
  title?: string;
  detail?: string;
  importance?: string;
  localFilePath?: string;
}

export interface EventAiDraftInput {
  matterCode: string;
  rawText: string;
  eventDate?: string;
  filePaths?: string[];
}

export interface EventAiDraftPreview {
  matterCode: string;
  matterTitle: string;
  eventDate: string;
  category: string;
  importance: "key" | "normal" | string;
  title: string;
  detail: string;
  localFilePath: string;
  aiUsed: boolean;
  suggestedTodoTitle?: string | null;
  suggestedNodeTitle?: string | null;
  suggestedDueDate?: string | null;
}

export interface DossierEvidenceAiInput {
  entryId?: number | null;
  filePath: string;
  matterCode?: string;
  existingName?: string;
  hint?: string;
}

export interface DossierEvidenceAiPreview {
  evidenceContent: string;
  proofPurpose: string;
  sourceLabel: string;
  stageFolder: string;
  partyRole: string;
  abstractText: string;
  aiUsed: boolean;
}

export interface StageSummaryAiInput {
  matterCode: string;
  shortNote?: string;
  currentStage?: string;
}

export interface StageSummaryAiPreview {
  currentStage: string;
  stageSummary: string;
  suggestedNextStep?: string | null;
  referencedCount: number;
  aiUsed: boolean;
}

export interface JournalDraftAiInput {
  kind: "morning" | "evening" | "weekly" | string;
  date: string;
  completedTitles: string[];
  eventTitles: string[];
  pendingTitles: string[];
  shortNote?: string;
}

export interface JournalDraftAiPreview {
  title: string;
  draftMarkdown: string;
  highlights: string[];
  nextFocus: string[];
  aiUsed: boolean;
}

export interface MatterFile {
  id: number;
  matterId: number;
  matterCode: string;
  clientGroup: string;
  category: string;
  originalName: string;
  storedRelPath: string;
  externalPath: string;
  storageMode: string;
  mimeType: string;
  sizeBytes: number;
  mynaDocId: string;
  mynaFolderPath: string;
  mynaSyncStatus: string;
  notes: string;
  createdAt: string;
}

export interface Contact {
  id: number;
  name: string;
  role: string;
  organization: string;
  contactInfo: string;
  notes: string;
}

export interface MatterDetail {
  matter: Matter;
  nodes: NodeItem[];
  events: ProcessEvent[];
  files: MatterFile[];
  contacts: Contact[];
}

export interface DashboardKpis {
  activeMattersCount: number;
  totalNodesCount: number;
  openNodesCount: number;
  near14dCount: number;
  overdueCount: number;
  needsReviewCount: number;
  totalFilesCount: number;
}

export interface ClientGroupSummary {
  clientGroup: string;
  matterCount: number;
  openNodeCount: number;
  nearestDueDate?: string | null;
  nearestTitle?: string | null;
  matters: Matter[];
}

export interface DashboardData {
  today: string;
  kpis: DashboardKpis;
  urgentNodes: NodeItem[];
  reviewNodes: NodeItem[];
  clientGroups: ClientGroupSummary[];
  recentEvents: ProcessEvent[];
}

export interface WorkflowTemplate {
  id: number;
  code: string;
  name: string;
  category: string;
  description: string;
  anchorLabel: string;
  defaultParentTitle: string;
  stepsJson: string;
}

export interface StatutoryRuleMeta {
  id: string;
  label: string;
  unit: string;
  defaultAmount: number;
  postalGraceDays?: number;
  basis: string;
  defaultNodeKind: string;
}

export interface DeadlineResult {
  ruleId: string;
  ruleLabel: string;
  baseDate: string;
  effectiveBaseDate?: string;
  postalGraceDays?: number;
  rawDueDate: string;
  finalDueDate: string;
  extendedReasons: string[];
  holidayVerified: boolean;
  warning?: string | null;
  basis: string;
  defaultNodeKind: string;
  internalDraftStart: string;
  internalReviewDate: string;
  sendClientDate: string;
}

export interface Achievement {
  kind: string;
  count: number;
  label: string;
  highlights: string[];
}

export interface DailyBrief {
  date: string;
  yesterdayCompletedCount: number;
  focusMinutes: number;
  journalNote: string;
  mood: string;
  achievements: Achievement[];
  hardSchedule: NodeItem[];
  near7d: NodeItem[];
  waitingAlerts: NodeItem[];
  encouragement: string;
  markdown: string;
}

export interface ClientBreakdown {
  clientGroup: string;
  openCount: number;
  doneWeekCount: number;
  eventsWeekCount: number;
}

export interface WeeklySummary {
  weekStart: string;
  weekEnd: string;
  completedCount: number;
  overdueCount: number;
  needsReviewCount: number;
  achievements: Achievement[];
  clientBreakdown: ClientBreakdown[];
  next14dNodes: NodeItem[];
  encouragement: string;
  markdown: string;
}

export interface ExportResult {
  path: string;
  format: string;
  bytes: number;
}

export interface ReportCustomBlock {
  id: string;
  title: string;
  body: string;
  placement?: string;
}

export interface MatterReportOverride {
  title?: string;
  stageSummary?: string;
  nextNote?: string;
}

export interface NodeReportOverride {
  title?: string;
  dateText?: string;
  status?: string;
  nextAction?: string;
  basis?: string;
}

export interface ProfessionalReportRequest {
  scope: "all" | "client" | "matter";
  clientGroup?: string;
  matterCode?: string;
  template?: "executive-ledger" | "pem-onepager";
  audience?: "client-safe" | "partner-full";
  referenceDate?: string;
  customTitle?: string;
  executiveNote?: string;
  matterCodes?: string[];
  nodeCodes?: string[];
  statuses?: string[];
  includeClosed?: boolean;
  dateFrom?: string;
  dateTo?: string;
  hiddenBlocks?: string[];
  blockOrder?: string[];
  blockTitles?: Record<string, string>;
  customBlocks?: ReportCustomBlock[];
  matterOverrides?: Record<string, MatterReportOverride>;
  nodeOverrides?: Record<string, NodeReportOverride>;
}

export interface PersonalBriefItem {
  code: string;
  matterCode: string;
  clientGroup: string;
  matterTitle: string;
  title: string;
  status: string;
  nodeKind: string;
  dateCertainty: string;
  dueDate: string;
  windowLabel: string;
  nextAction: string;
  daysRemaining?: number | null;
}

export interface PersonalBriefTodoItem {
  id: number;
  title: string;
  matterCode: string;
  clientGroup: string;
  dueDate: string;
  done: boolean;
  completedAt: string;
}

export interface PersonalBriefSection {
  key: string;
  title: string;
  subtitle: string;
  items: PersonalBriefItem[];
}

export interface PersonalBriefStat {
  label: string;
  value: string;
  note: string;
}

export interface PersonalBriefPayload {
  kind: "morning" | "evening" | "todo" | "weekly" | string;
  date: string;
  weekStart: string;
  weekEnd: string;
  headline: string;
  subtitle: string;
  stats: PersonalBriefStat[];
  journalNote: string;
  mood: string;
  achievements: Achievement[];
  sections: PersonalBriefSection[];
  todosOpen: PersonalBriefTodoItem[];
  todosDoneToday: PersonalBriefTodoItem[];
  tomorrowPreview: PersonalBriefItem[];
  completedToday: PersonalBriefItem[];
  reflectionQuote: string;
  markdown: string;
}

export interface ProfessionalReportPreview {
  title: string;
  html: string;
  matterCount: number;
  nodeCount: number;
  filteredInternalCount: number;
}

// ─── Rhythm / Emotional Engine v0.3 ───
export interface FocusSession {
  id: number;
  dateYmd: string;
  matterCode: string;
  nodeCode: string;
  title: string;
  minutes: number;
  completedAt: string;
}

export interface JournalNote {
  kind: string;
  dateKey: string;
  mood: string;
  noteText: string;
  updatedAt: string;
}

export interface DayEffortCell {
  date: string;
  nodesDone: number;
  focusMinutes: number;
  eventsCount: number;
  filesCount: number;
  scoreLevel: number;
}

export interface QuickTodo {
  id: number;
  title: string;
  matterCode: string;
  dueDate: string;
  done: boolean;
  createdAt: string;
  completedAt: string;
}

export interface TodayRhythm {
  dateYmd: string;
  pinnedNodeCodes: string[];
  focusMinutesToday: number;
  focusSessionsToday: FocusSession[];
  journal?: JournalNote | null;
  footprint28d: DayEffortCell[];
  quickTodos: QuickTodo[];
}

// ─── Dossier Library v0.3 ───
export interface DossierRoot {
  id: number;
  label: string;
  rootPath: string;
  kind: string;
  defaultMatterCode: string;
  enabled: boolean;
  online: boolean;
  lastScannedAt: string;
  entryCount?: number;
  syncKey?: string;
  cloudProvider?: string;
  lastSyncSummaryJson?: string;
}

export interface DossierEntry {
  id: number;
  sourceKind: string;
  pepinFileId?: number | null;
  rootId?: number | null;
  fullPath: string;
  parentRelDir: string;
  originalName: string;
  ext: string;
  sizeBytes: number;
  fileMtime: string;
  sha256: string;
  matterCode: string;
  secondaryMatters: string;
  stageFolder: string;
  partyRole: string;
  evidenceNo: string;
  evidenceSortNum: number;
  docReferenceNo: string;
  formTags: string;
  docDate: string;
  starred: boolean;
  notes: string;
  pathOnline: boolean;
  updatedAt: string;
  pinLabel: string;
  familyKey: string;
  versionLabel: string;
  familyDetached: boolean;
  langVariant: string;
  audienceScope: string;
  counterpartKey: string;
  translationStatus: string;
  counterpartEntryId?: number | null;
  counterpartName?: string | null;
  sharedCount: number;
  sharedMatters: string[];
  standardNameProposal: string;
  familyCount: number;
  familyExts: string[];
  familyMembers?: DossierEntry[];
}

export interface FolderCount {
  folder: string;
  count: number;
}

export interface PinCount {
  label: string;
  count: number;
}

export interface MatterDossierCount {
  matterCode: string;
  count: number;
}

export interface DossierCollectionSummary {
  id: number;
  name: string;
  kind: string;
  matterCode: string;
  note: string;
  itemCount: number;
  createdAt: string;
}

export interface DossierSavedView {
  id: number;
  name: string;
  queryJson: string;
  createdAt: string;
}

export interface SubfolderStat {
  relDir: string;
  name: string;
  count: number;
}

export interface DossierSummary {
  totalCount: number;
  unfiledCount: number;
  evidenceCount: number;
  starredCount: number;
  sharedHashCount: number;
  offlineCount: number;
  pinnedCount: number;
  familyCount: number;
  bilingualGapCount: number;
  enCount: number;
  folderCounts: FolderCount[];
  roots: DossierRoot[];
  pinCounts: PinCount[];
  matterCounts: MatterDossierCount[];
  collections: DossierCollectionSummary[];
  savedViews: DossierSavedView[];
}

export interface DossierQueryRequest {
  matterCode?: string;
  rootId?: number;
  relDirPrefix?: string;
  stageFolder?: string;
  partyRole?: string;
  pinLabel?: string;
  collectionId?: number;
  extFilter?: string;
  langFilter?: string;
  smartView?: string;
  search?: string;
  sortBy?: string;
  groupByFamily?: boolean;
  offset?: number;
  limit?: number;
}

export interface DossierPageResult {
  items: DossierEntry[];
  totalMatched: number;
  totalFamilies: number;
  hasMore: boolean;
  subfolders: SubfolderStat[];
}

export interface BatchUpdateDossierInput {
  entryIds: number[];
  matterCode?: string;
  stageFolder?: string;
  partyRole?: string;
  starred?: boolean;
  pinLabel?: string;
  langVariant?: string;
  audienceScope?: string;
  translationStatus?: string;
}

export interface ZipEntryInfo {
  name: string;
  sizeBytes: number;
  isDir: boolean;
}

export interface DossierInspectResult {
  exists: boolean;
  ext: string;
  sizeBytes: number;
  sha256: string;
  previewKind: "pdf" | "image" | "text" | "zip" | "binary" | "missing" | string;
  textPreview?: string | null;
  zipEntries: ZipEntryInfo[];
  standardNameProposal: string;
}

// ─── AI Agent Types ───
export interface AgentSessionMeta {
  id: string;
  title: string;
  model: string;
  createdAt: string;
  updatedAt: string;
  messageCount: number;
}

export interface ToolCallRecord {
  id: string;
  name: string;
  arguments: string;
  resultPreview?: string | null;
  approved?: boolean | null;
}

export interface SessionMessage {
  id: string;
  timestamp: string;
  role: "user" | "assistant" | "tool" | "system" | string;
  content: string;
  toolCalls: ToolCallRecord[];
  toolCallId?: string | null;
  toolName?: string | null;
  model?: string | null;
  reasoningContent?: string;
  interrupted?: boolean;
}

export interface AgentQueueItem {
  id: string;
  text: string;
  mode: "steer" | "queue" | string;
  matterContext?: string | null;
  createdAt: string;
}

export interface LoadedSession {
  meta: AgentSessionMeta;
  messages: SessionMessage[];
}

export interface ApprovalRequestEvent {
  sessionId: string;
  runId: string;
  approvalId: string;
  toolCallId: string;
  toolName: string;
  title: string;
  riskBadge: string;
  summary: string;
  beforeSnapshot?: Record<string, unknown> | null;
  args: Record<string, unknown>;
}

// ─── Dynamic Legal Workflow & Recommendation Types (v1.1) ───
export interface PlaybookStepTemplate {
  stepKey: string;
  titleTemplate: string;
  nodeKind: string;
  priority: string;
  anchorMode: string;
  offsetValue: number;
  statutoryRuleId?: string | null;
  foreignRuleId?: string | null;
  postalRuleId?: string | null;
  defaultStatus: string;
  ownerHint: string;
  sourceHint: string;
  notesTemplate: string;
  dedupKeywords: string[];
  selectedByDefault: boolean;
}

export interface LegalPlaybook {
  id: string;
  name: string;
  caseTypes: string[];
  partyRoles: string[];
  docKeywords: string[];
  stageFolders: string[];
  priority: number;
  summary: string;
  legalBasis: string;
  requiresServiceGate: boolean;
  allowForeignExtension: boolean;
  allowPostalGrace: boolean;
  crossTrackAlert: string;
  steps: PlaybookStepTemplate[];
}

export interface LegalPlaybookSummary {
  id: string;
  name: string;
  caseTypes: string[];
  summary: string;
  score: number;
}

export interface RecommendationRequest {
  mode: "dossier_entry" | "matter_flow" | "raw_text";
  dossierEntryId?: number | null;
  filePath?: string | null;
  matterCode?: string | null;
  rawText?: string | null;
  rawTitle?: string | null;
  playbookId?: string | null;
  anchorDate?: string | null;
  serviceMode?: "unconfirmed" | "electronic" | "postal_15d" | string | null;
  partyScope?: "domestic" | "foreign_no_domicile" | string | null;
  customAmount?: number | null;
  extractText?: boolean | null;
}

export interface SiblingCaseSuggestion {
  matterCode: string;
  title: string;
  caseType: string;
  reason: string;
  selectedByDefault: boolean;
}

export interface RecommendedNodeItem {
  stepKey: string;
  title: string;
  nodeKind: string;
  priority: string;
  suggestedDueDate: string;
  suggestedTimeHint: string;
  dateCertainty: string;
  reviewStatus: string;
  defaultStatus: string;
  ownerHint: string;
  sourceBasis: string;
  notes: string;
  statutoryRuleId?: string | null;
  postalGraceApplied: number;
  foreignExtensionApplied: boolean;
  holidayVerified: boolean;
  warning?: string | null;
  internalDraftStart: string;
  internalReviewDate: string;
  sendClientDate: string;
  alreadyExists: boolean;
  existingNodeCode?: string | null;
  existingNodeTitle?: string | null;
  existingDueDate?: string | null;
  selectedByDefault: boolean;
}

export interface RecommendationBundle {
  matchedMatterCode?: string | null;
  matchedMatterTitle?: string | null;
  matchedMatterCaseType?: string | null;
  siblingMatters: SiblingCaseSuggestion[];
  detectedDocKind: string;
  detectedPartyRole: string;
  detectedDocDate?: string | null;
  detectedDateSource: string;
  detectedHearingTime?: string | null;
  anchorDate: string;
  serviceMode: string;
  partyScope: string;
  requiresServiceGate: boolean;
  allowForeignExtension: boolean;
  allowPostalGrace: boolean;
  selectedPlaybook: LegalPlaybook;
  alternativePlaybooks: LegalPlaybookSummary[];
  coordinationWarnings: string[];
  extractedTextSnippet: string;
  items: RecommendedNodeItem[];
  aiUsed: boolean;
  aiSummary?: string | null;
}

export interface AdoptNodeItemInput {
  title: string;
  nodeKind: string;
  priority?: string;
  dueDate: string;
  dueTime?: string;
  dateCertainty: string;
  reviewStatus: string;
  status: string;
  owner?: string;
  sourceBasis: string;
  notes?: string;
  internalDraftStart?: string;
  internalReviewDate?: string;
  sendClientDate?: string;
}

export interface AdoptRecommendationInput {
  matterCode: string;
  siblingMatterCodes: string[];
  dossierEntryId?: number | null;
  documentTitle?: string | null;
  selectedPlaybookName: string;
  items: AdoptNodeItemInput[];
  logProcessEvent: boolean;
  updateMatterStage?: string | null;
}

export interface AdoptRecommendationResult {
  createdNodes: NodeItem[];
  eventLogged: boolean;
  assignedDossierMatter?: string | null;
}

// ─── Omni-Pocket ("万能大口袋") Types (v1.2) ───
export interface PocketRuleConfig {
  archiveRoot: string;
  folderTemplate: string;
  fileNameTemplate: string;
  defaultAction: "copy" | "move" | "index_only" | string;
}

export interface RetrievalHit {
  source: string;
  matchedClue: string;
  snippet: string;
  weight: number;
}

export interface PocketCandidateMatter {
  matterCode: string;
  matterTitle: string;
  clientGroup: string;
  stageSummary: string;
  score: number;
  confidence: "high" | "medium" | "low" | string;
  hits: RetrievalHit[];
}

export interface CompletableNodeHint {
  matterCode: string;
  nodeCode: string;
  title: string;
  dueDate: string;
  nodeKind: string;
  matchReason: string;
}

export interface DeadlineCalcInline {
  ruleId: string;
  ruleLabel: string;
  baseDate: string;
  rawDueDate: string;
  finalDueDate: string;
  basis: string;
  extendedReasons: string[];
  warning?: string | null;
  suggestedTitle: string;
  defaultNodeKind: string;
}

export interface QuickQueryAnswer {
  query: string;
  answer: string;
  relatedMatters: PocketCandidateMatter[];
  aiUsed: boolean;
}

export interface PocketItemPlan {
  originalPath: string;
  originalName: string;
  ext: string;
  sizeBytes: number;
  sha256: string;
  matterCode: string;
  matterTitle: string;
  clientGroup: string;
  stageFolder: string;
  partyRole: string;
  evidenceNo: string;
  canonicalTitle: string;
  docDate: string;
  evidenceQuote: string;
  caseClues: string[];
  aiUsed: boolean;
  actionMode: string;
  proposedFolder: string;
  proposedFileName: string;
  proposedFullPath: string;
  alreadyArchived: boolean;
  extractedTextSnippet: string;
  matchedPlaybookId?: string | null;
  matchedPlaybookName?: string | null;
  recommendedNodesCount: number;
  warnings: string[];
  confidence: "high" | "medium" | "low" | "unmatched" | string;
  resolutionReasoning: string;
  retrievalHits: RetrievalHit[];
  candidateMatters: PocketCandidateMatter[];
  completableNodes?: CompletableNodeHint[];
}

export interface UniversalInputPreview {
  intent:
    | "court_sms"
    | "todo"
    | "schedule_node"
    | "process_event"
    | "new_case"
    | "deadline_calc"
    | "ask_ai"
    | string;
  cleanTitle: string;
  detail: string;
  matterCode: string;
  matterTitle: string;
  confidence: "high" | "medium" | "low" | string;
  dueDate: string;
  dueTime: string;
  nodeKind: string;
  eventCategory: string;
  pinToday: boolean;
  syncStageSummary: boolean;
  retrievalHits: RetrievalHit[];
  candidateMatters: PocketCandidateMatter[];
  summaryBadge: string;
  deadlinePreview?: DeadlineCalcInline | null;
}

export interface UniversalSubmitInput {
  intent: string;
  title: string;
  detail?: string;
  matterCode?: string;
  siblingMatterCodes?: string[];
  dueDate?: string;
  dueTime?: string;
  nodeKind?: string;
  eventCategory?: string;
  pinToday?: boolean;
  syncStageSummary?: boolean;
}

export interface UniversalSubmitResult {
  kind: string;
  createdTodoId?: number | null;
  createdNodeCodes: string[];
  createdEventId?: number | null;
  matterCode: string;
  summary: string;
}

export interface ExtractedTaskDraft {
  title: string;
  matterCodes: string[];
  nodeKind: string;
  dateCertainty: string;
  startDate: string;
  dueDate: string;
  windowLabel: string;
  status: string;
  nextAction: string;
  sourceRef: string;
}

export interface PocketAnalyzeResult {
  rules: PocketRuleConfig;
  items: PocketItemPlan[];
}

export interface PocketCommitItem {
  originalPath: string;
  actionMode: string;
  matterCode: string;
  stageFolder: string;
  partyRole: string;
  evidenceNo: string;
  canonicalTitle: string;
  docDate: string;
  evidenceQuote: string;
  recordEvent?: boolean;
  eventNote?: string;
}

export interface PocketCommitResult {
  batchId: string;
  committedCount: number;
  movedCount: number;
  copiedCount: number;
  indexedCount: number;
  finalPaths: string[];
  primaryFinalPath?: string | null;
  primaryMatterCode?: string | null;
  errors: string[];
  completableNodes?: CompletableNodeHint[];
  createdEventIds?: number[];
}

// ─── 4-Track IP Procedure & Case Intake Types (v2.0) ───
export type ProcedureTrackId =
  | "civil_litigation"
  | "admin_ruling"
  | "patent_invalidation"
  | "admin_litigation"
  | "pre_lit_testing"
  | "patent_prosecution";

export interface ProcedureStageDef {
  key: string;
  label: string;
  shortLabel: string;
  hint: string;
}

export interface SubTrackOption {
  key: string;
  label: string;
}

export interface ProcedureTrackDef {
  track: ProcedureTrackId | string;
  label: string;
  badgeLabel: string;
  subtitle: string;
  validRoles: string[];
  subTracks: SubTrackOption[];
  instanceOptions: string[];
  stages: ProcedureStageDef[];
}

export interface MatterProfile {
  matterCode: string;
  procedureTrack: string;
  subTrack: string;
  instanceLevel: string;
  currentPhaseKey: string;
  ourRole: string;
  ourEntities: string;
  opponentEntities: string;
  thirdPartyEntities: string;
  isForeignRelated: boolean;
  hasForeignNoDomicile: boolean;
  poaStatus: string;
  patentType: string;
  patentTitle: string;
  priorityOrFilingDate: string;
  challengedClaims: string;
  accusedProduct: string;
  claimAmountWan: number;
  reasonableExpensesWan: number;
  decisionOrRulingNo: string;
  decisionOutcome: string;
  stayStatus: string;
  presidingJudge: string;
  panelMembers: string;
  clerkName: string;
  clerkContact: string;
  filingDate: string;
  statutoryTrialLimitDate: string;
  updatedAt: string;
}

export interface RelatedMatterLink {
  matterCode: string;
  title: string;
  procedureTrack: string;
  badgeLabel: string;
  ourRole: string;
  docketNo: string;
  currentPhaseLabel: string;
  relationType: string;
  relationReason: string;
  isExplicit: boolean;
}

export interface MatterProcedureBundle {
  matterCode: string;
  profile: MatterProfile;
  trackDef: ProcedureTrackDef;
  relatedMatters: RelatedMatterLink[];
}

export interface CaseIntakeDraft {
  matterCode: string;
  title: string;
  clientGroup: string;
  procedureTrack: string;
  subTrack: string;
  instanceLevel: string;
  currentPhaseKey: string;
  ourRole: string;
  ourEntities: string;
  opponentEntities: string;
  thirdPartyEntities: string;
  forum: string;
  docketNo: string;
  patentNo: string;
  patentTitle: string;
  patentType: string;
  challengedClaims: string;
  accusedProduct: string;
  claimAmountWan: number;
  reasonableExpensesWan: number;
  isForeignRelated: boolean;
  hasForeignNoDomicile: boolean;
  poaStatus: string;
  decisionOrRulingNo: string;
  presidingJudge: string;
  clerkName: string;
  clerkContact: string;
  filingDate: string;
  anchorDate: string;
  createStarterNodes: boolean;
  initArchiveFolders: boolean;
  relatedMatterCodes: string[];
  sourceFilePaths: string[];
  matchedRelatedHints: RelatedMatterLink[];
  warnings: string[];
  aiUsed: boolean;
  extractedSnippet: string;
}

export interface CreateCaseIntakeResult {
  matter: Matter;
  profile: MatterProfile;
  createdNodes: NodeItem[];
  linkedMatters: RelatedMatterLink[];
  archiveFolder?: string | null;
  archivedFilesCount: number;
}

export interface PocketUndoResult {
  batchId: string;
  restoredCount: number;
  warnings: string[];
}

export interface PocketOperationRecord {
  id: number;
  batchId: string;
  actionMode: string;
  originalPath: string;
  finalPath: string;
  matterCode: string;
  stageFolder: string;
  evidenceQuote: string;
  undone: boolean;
  createdAt: string;
}

// ─── Arrayo / Forel Organizer + Bilingual Dual-Track Sync Types ───
export interface FolderTidyItem {
  selected: boolean;
  entryId?: number | null;
  originalPath: string;
  originalName: string;
  ext: string;
  sizeBytes: number;
  sha256: string;
  matterCode: string;
  stageFolder: string;
  langVariant: string;
  audienceScope: string;
  pinLabel: string;
  docDate: string;
  dateSource: string;
  isMessyName: boolean;
  isDuplicate: boolean;
  actionMode: string;
  proposedName: string;
  proposedDir: string;
  proposedPath: string;
  matchedRuleName?: string | null;
  warnings: string[];
}

export interface FolderTidyPlan {
  folderPath: string;
  namingStyle: string;
  organizeMode: string;
  tidyScore: number;
  totalFiles: number;
  messyNameCount: number;
  missingDateCount: number;
  looseRootCount: number;
  duplicateShaCount: number;
  suggestedChangesCount: number;
  warnings: string[];
  items: FolderTidyItem[];
}

export interface OrganizerExecuteItem {
  entryId?: number | null;
  originalPath: string;
  proposedDir: string;
  proposedName: string;
  actionMode: string;
  matterCode: string;
  stageFolder: string;
  langVariant: string;
  audienceScope: string;
  pinLabel: string;
  docDate: string;
  matchedRuleName?: string | null;
}

export interface OrganizerBatchSummary {
  batchId: string;
  appliedCount: number;
  movedCount: number;
  copiedCount: number;
  renamedCount: number;
  taggedCount: number;
  errors: string[];
}

export interface OrganizerOperationRecord {
  id: number;
  batchId: string;
  opKind: string;
  ruleName: string;
  sourcePath: string;
  targetPath: string;
  backupPath: string;
  matterCode: string;
  undone: boolean;
  createdAt: string;
}

export interface OrganizerUndoResult {
  batchId: string;
  restoredCount: number;
  warnings: string[];
}

export interface OrganizerCondition {
  field: string;
  value: string;
}

export interface OrganizerActions {
  actionMode: string;
  stageFolder: string;
  namingStyle: string;
  pinLabel: string;
  langVariant: string;
  audienceScope: string;
  destRoot: string;
}

export interface OrganizerRule {
  id: number;
  name: string;
  watchedFolder: string;
  enabled: boolean;
  matchMode: string;
  conditions: OrganizerCondition[];
  actions: OrganizerActions;
  priority: number;
  createdAt: string;
  updatedAt: string;
}

export interface UpsertOrganizerRuleInput {
  id?: number | null;
  name: string;
  watchedFolder: string;
  enabled: boolean;
  matchMode: string;
  conditions: OrganizerCondition[];
  actions: OrganizerActions;
  priority: number;
}

export interface DossierSyncTarget {
  id: number;
  name: string;
  matterCode: string;
  targetRole: "firm_share" | "client_en_pack" | "custom" | string;
  sourceRootPath: string;
  targetRootPath: string;
  filterStage: string;
  filterPin: string;
  preserveStageSubdirs: boolean;
  enabled: boolean;
  targetOnline: boolean;
  lastSyncedAt: string;
  createdAt: string;
}

export interface UpsertSyncTargetInput {
  id?: number | null;
  name: string;
  matterCode: string;
  targetRole: string;
  sourceRootPath: string;
  targetRootPath: string;
  filterStage: string;
  filterPin: string;
  preserveStageSubdirs: boolean;
  enabled: boolean;
}

export interface SyncDiffItem {
  status: "missing_in_target" | "outdated_in_target" | "extra_in_target" | "synced" | string;
  entryId?: number | null;
  relPath: string;
  localPath: string;
  targetPath: string;
  sizeBytes: number;
  matterCode: string;
  stageFolder: string;
  langVariant: string;
  audienceScope: string;
}

export interface SyncPreviewResult {
  target: DossierSyncTarget;
  missingCount: number;
  outdatedCount: number;
  extraCount: number;
  syncedCount: number;
  warnings: string[];
  items: SyncDiffItem[];
}

export interface SyncExecuteResult {
  batchId: string;
  pushedCount: number;
  updatedCount: number;
  pulledCount: number;
  backupDir: string;
  errors: string[];
}

export interface FollowupTaskResult {
  kind: string;
  title: string;
  nodeCode?: string | null;
  todoId?: number | null;
}

export interface CalendarDayMark {
  date: string;
  kind: "holiday" | "makeup_workday" | "weekend" | string;
  label: string;
  isWorkday: boolean;
}

export interface WorkflowStepSpec {
  key: string;
  title: string;
  dateMode: "offset_workdays" | "offset_days" | "statutory_rule" | "before_step_workdays" | "waiting_notice" | string;
  offsetValue?: number | null;
  durationWorkdays?: number | null;
  refStepKey?: string | null;
  deadlineRuleId?: string | null;
  nodeKind?: string | null;
  dateCertainty?: string | null;
  defaultStatus?: string | null;
  nextAction?: string | null;
}

export interface WorkflowPreviewStep {
  key: string;
  title: string;
  nodeKind: string;
  dateCertainty: string;
  defaultStatus: string;
  startDate: string;
  dueDate: string;
  derivationNote: string;
  holidayVerified: boolean;
  nextAction: string;
}

export interface WorkflowPreviewResult {
  templateCode: string;
  templateName: string;
  parentTitle: string;
  anchorDate: string;
  steps: WorkflowPreviewStep[];
  hasUnverifiedYear: boolean;
}

export interface UpsertWorkflowInput {
  id?: number | null;
  code?: string | null;
  name: string;
  category: string;
  anchorLabel: string;
  defaultParentTitle: string;
  description: string;
  steps: WorkflowStepSpec[];
}

export interface ContactRecord {
  id: number;
  name: string;
  role: string;
  organization: string;
  contactInfo: string;
  notes: string;
  matterCodes: string[];
}

export interface UpsertContactInput {
  id?: number | null;
  name: string;
  role: string;
  organization: string;
  contactInfo: string;
  notes: string;
  matterCodes: string[];
}

export interface WorkspaceSavedView {
  id: number;
  scope: string;
  name: string;
  stateJson: string;
  pinned: boolean;
  createdAt: string;
}

export interface NodeDependency {
  fromNodeCode: string;
  toNodeCode: string;
  kind: string;
  createdAt: string;
}

export interface NodeDossierLinkItem {
  nodeCode: string;
  dossierEntryId: number;
  role: string;
  note: string;
  createdAt: string;
  originalName: string;
  fullPath: string;
  ext: string;
  matterCode: string;
  evidenceNo: string;
  stageFolder: string;
}

export interface EvidenceCollectionItem {
  collectionId: number;
  entryId: number;
  snapshotName: string;
  snapshotPath: string;
  snapshotSha256: string;
  partyRole: string;
  evidenceNo: string;
  evidenceContent: string;
  proofPurpose: string;
  sourceLabel: string;
  pageCount: number;
  pageRange: string;
  sortOrder: number;
  addedAt: string;
}

export interface UpdateCollectionItemInput {
  partyRole?: string;
  evidenceNo?: string;
  evidenceContent?: string;
  proofPurpose?: string;
  sourceLabel?: string;
  pageCount?: number;
  sortOrder?: number;
}

// ─── WebDAV Sync & Cloud Dossier Follower ───

export interface CloudRootManifestEntry {
  syncKey: string;
  label: string;
  cloudProvider: string;
  defaultMatterCode: string;
}

export interface WebDavSyncManifest {
  bundleVersion: number;
  appVersion: string;
  deviceLabel: string;
  pushedAt: string;
  mattersCount: number;
  nodesCount: number;
  dossierCount: number;
  pepinSha256: string;
  workbenchSha256: string;
  sessionsCount?: number;
  cloudRoots: CloudRootManifestEntry[];
}

export interface WebDavConfigStatus {
  configured: boolean;
  endpoint: string;
  username: string;
  hasPassword: boolean;
  remoteDir: string;
  deviceLabel: string;
  autoAuditCloudRoots: boolean;
  lastPushAt: string;
  lastPullAt: string;
  lastRemoteManifest?: WebDavSyncManifest | null;
  localRootMappings: Record<string, string>;
}

export interface SaveWebDavConfigInput {
  endpoint: string;
  username: string;
  password?: string;
  clearPassword?: boolean;
  remoteDir: string;
  deviceLabel?: string;
  autoAuditCloudRoots?: boolean;
  localRootMappings?: Record<string, string>;
}

export interface WebDavTestResult {
  ok: boolean;
  statusCode: number;
  remoteUrl: string;
  hasExistingBundle: boolean;
  remoteManifest?: WebDavSyncManifest | null;
  latencyMs: number;
  message: string;
}

export interface CloudAuditSummary {
  auditedRoots: number;
  addedCount: number;
  modifiedCount: number;
  pendingCloudCount: number;
  missingLocalCount: number;
  unacknowledgedTotal: number;
  auditedAt: string;
}

export interface WebDavSyncResult {
  direction: "push" | "pull" | string;
  syncedAt: string;
  bytes: number;
  backupDir: string;
  rebasedRoots: number;
  manifest: WebDavSyncManifest;
  cloudAudit?: CloudAuditSummary | null;
}

export interface DossierSyncChange {
  id: number;
  rootId: number;
  rootLabel: string;
  syncKey: string;
  relPath: string;
  fileName: string;
  changeKind: "added" | "modified" | "pending_cloud" | "missing_local" | string;
  matterCode: string;
  sizeBytes: number;
  oldSha256: string;
  newSha256: string;
  detail: string;
  acknowledged: boolean;
  detectedAt: string;
}

export interface DadaLegacyExportInput {
  path: string;
  caseNumber?: string | null;
}

export interface DadaDuckIngestResult {
  matterCode: string;
  createdNewMatter: boolean;
  registeredCount: number;
  eventLogged: boolean;
  inferredServiceMode: string;
  primaryFilePath?: string | null;
  allFilePaths: string[];
  caseNumber?: string | null;
  courtName?: string | null;
}

// ─── In-App Auto-Updater Types ───
export interface UpdaterConfig {
  autoCheck: boolean;
  githubRepo: string;
  mirrorPrefix: string;
  skippedVersion: string;
  lastCheckedAt: string;
}

export interface SaveUpdaterConfigInput {
  autoCheck?: boolean;
  mirrorPrefix?: string;
  skippedVersion?: string;
}

export interface AppUpdateStatus {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  canAutoInstall: boolean;
  installMode: "macos_app_bundle" | "windows_nsis" | "linux_appimage" | "manual_download" | string;
  targetPath: string;
  releaseName: string;
  releaseNotes: string;
  releaseUrl: string;
  publishedAt: string;
  assetName: string;
  assetUrl: string;
  assetSize: number;
  assetSha256: string;
  autoCheck: boolean;
  mirrorPrefix: string;
  skippedVersion: string;
  lastCheckedAt: string;
}

export interface UpdateProgressEvent {
  stage: "checking" | "downloading" | "verifying" | "installing" | "relaunching" | "done" | "error" | string;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
  message: string;
}

export interface AppUpdateInstallResult {
  installedVersion: string;
  targetPath: string;
  willRelaunch: boolean;
  message: string;
}
