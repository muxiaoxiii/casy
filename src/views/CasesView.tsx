import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowLeft,
  ArrowUpRight,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Edit3,
  FileText,
  FolderOpenDot,
  GitBranch,
  Inbox,
  Kanban,
  LayoutGrid,
  List,
  ListChecks,
  Maximize2,
  Plus,
  Search,
  Sparkles,
  Users,
} from "lucide-react";
import { AiPreviewFillCard } from "../components/AiPreviewFillCard";
import { NodeRecommendationPanel } from "../components/NodeRecommendationPanel";
import type { TaskCreatePreset } from "../components/TaskCreateModal";
import { WorkflowStudioModal } from "../components/WorkflowStudioModal";
import { buildFallbackStageSummaryPreview } from "../lib/aiPreviewFallback";
import { formatCompanionSummaryLabel, shouldAutoCollapseCompanionPool } from "../lib/companionPool";
import { beginPointerDrag } from "../lib/dragState";
import { useWheelZoom } from "../lib/useWheelZoom";
import { CaseContactsPanel } from "./cases/CaseContactsPanel";
import { CaseEventsTimeline } from "./cases/CaseEventsTimeline";
import { useViewMemory } from "../lib/viewMemory";
import {
  CustomSelect,
  DataState,
  DeadlineChip,
  LinearPriorityBars,
  LinearStatusGlyph,
  NodeNatureBadge,
  ProjectProgressRing,
  SegmentedTabs,
} from "../components/ui/Primitives";
import { api, localTodayYmd } from "../lib/ipc";
import { hasOpenOverlay, isImeComposing } from "../lib/keyboard";
import {
  buildMatterWbsTree,
  findSiblingMatters,
  formatSmartNodeDate,
  isNodeClosed,
} from "../lib/nodeSemantics";
import type {
  DossierEntry,
  Matter,
  MatterDetail,
  MatterDetailTab,
  MatterProcedureBundle,
  MatterProfile,
  NodeItem,
  NodeOptimisticPatch,
  ProcedureTrackDef,
  ProcessEvent,
  QuickTodo,
  StageSummaryAiPreview,
  WorkflowPreviewResult,
  WorkflowTemplate,
} from "../lib/types";

interface Props {
  matters: Matter[];
  nodes?: NodeItem[];
  quickTodos?: QuickTodo[];
  dossierEntries: DossierEntry[];
  procedureBundles?: Record<string, MatterProcedureBundle>;
  initialMatterCode?: string | null;
  initialTab?: MatterDetailTab;
  onRefresh: () => void;
  onMutated: () => void;
  onUpdateNodeOptimistic?: (nodeCode: string, patch: NodeOptimisticPatch) => Promise<NodeItem | void>;
  onToggleQuickTodo?: (id: number, done: boolean) => Promise<QuickTodo | void>;
  onCreateQuickTodo?: (title: string, matterCode?: string, dueDate?: string) => Promise<QuickTodo | void>;
  onPromoteTodoToNode?: (
    todo: QuickTodo,
    patch?: { status?: string; dueDate?: string; nodeKind?: string }
  ) => Promise<NodeItem | void>;
  onPromoteEventToNode?: (
    ev: ProcessEvent,
    dueDate?: string,
    nodeKind?: string
  ) => Promise<NodeItem | void>;
  onJumpToDossier: (matterCode: string, entryId?: number) => void;
  onInspectNode: (nodeCode: string) => void;
  onCompleteNode: (node: NodeItem, note?: string) => void;
  onOpenQuickCapture: (matterCode?: string) => void;
  onOpenCaseIntake?: (seedText?: string) => void;
  onOpenTaskCreate?: (preset?: TaskCreatePreset) => void;
  onOpenPocket?: (paths?: string[], matterCode?: string, note?: string) => void;
  onOpenEventModal?: (opts: { event?: ProcessEvent | null; matterCode?: string; eventDate?: string }) => void;
  onAskAi: (prompt: string, matterCode?: string) => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
}

const MATRIX_TRACKS: Array<{ key: string; label: string; shortLabel: string }> = [
  { key: "civil_litigation", label: "民事诉讼", shortLabel: "民诉" },
  { key: "admin_ruling", label: "行政裁决", shortLabel: "裁决" },
  { key: "patent_invalidation", label: "专利无效", shortLabel: "无效" },
  { key: "admin_litigation", label: "行政诉讼", shortLabel: "行诉" },
];

const HEALTH_OPTIONS = [
  "🟢 正常推进",
  "🟡 需关注或待确认",
  "🔴 临期或受阻",
  "⚪ 待通知",
];

const TRACK_FILTERS: Array<{ id: string; label: string }> = [
  { id: "all", label: "全部" },
  { id: "civil_litigation", label: "民诉" },
  { id: "admin_ruling", label: "裁决" },
  { id: "patent_invalidation", label: "无效" },
  { id: "admin_litigation", label: "行诉" },
  { id: "other", label: "其他" },
];

export const CasesView: React.FC<Props> = ({
  matters,
  nodes = [],
  quickTodos,
  dossierEntries,
  procedureBundles,
  initialMatterCode,
  initialTab,
  onMutated,
  onUpdateNodeOptimistic,
  onToggleQuickTodo,
  onCreateQuickTodo,
  onPromoteTodoToNode,
  onPromoteEventToNode,
  onJumpToDossier,
  onInspectNode,
  onCompleteNode,
  onOpenQuickCapture,
  onOpenCaseIntake,
  onOpenTaskCreate,
  onOpenPocket,
  onOpenEventModal,
  onAskAi,
  onTriggerSeal,
}) => {
  const [clientFilter, setClientFilter] = useState("全部");
  const [trackFilter, setTrackFilter] = useState("all");
  const [healthFilter, setHealthFilter] = useState("全部");
  const [urgencyFilter, setUrgencyFilter] = useState<"all" | "near7" | "overdue" | "client_gate" | "quiet">("all");
  const [ownerFilter, setOwnerFilter] = useState("全部");
  const [search, setSearch] = useState("");
  const [selectedCode, setSelectedCode] = useState<string>(
    initialMatterCode || matters[0]?.matterCode || ""
  );
  const [detail, setDetail] = useState<MatterDetail | null>(null);
  const [bundle, setBundle] = useState<MatterProcedureBundle | null>(null);
  const [tracks, setTracks] = useState<ProcedureTrackDef[]>([]);
  const [detailTab, setDetailTab] = useState<"plan" | "dossier" | "contacts" | "profile">(initialTab || "plan");
  const [loading, setLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [pendingMatterSwitch, setPendingMatterSwitch] = useState<string | null>(null);

  // Recommend & link popovers
  const [showRecommender, setShowRecommender] = useState(false);
  const [showLinkPicker, setShowLinkPicker] = useState(false);
  const [linkTargetCode, setLinkTargetCode] = useState("");

  // Inline stage summary + AI preview + structured profile editing
  const [stageEdit, setStageEdit] = useState("");
  const [stageShortNote, setStageShortNote] = useState("");
  const [stageAiLoading, setStageAiLoading] = useState(false);
  const [stageAiPreview, setStageAiPreview] = useState<StageSummaryAiPreview | null>(null);
  const [healthEdit, setHealthEdit] = useState("🟢 正常推进");
  const [docketEdit, setDocketEdit] = useState("");
  const [patentEdit, setPatentEdit] = useState("");
  const [forumEdit, setForumEdit] = useState("");
  const [partiesEdit, setPartiesEdit] = useState("");
  const [ownersEdit, setOwnersEdit] = useState("");
  const [profileDraft, setProfileDraft] = useState<MatterProfile | null>(null);
  const [savingProfile, setSavingProfile] = useState(false);

  // Scoped QuickTodo companion pool state
  const [fallbackQuickTodos, setFallbackQuickTodos] = useState<QuickTodo[]>([]);
  const [manualTodoPoolOpen, setManualTodoPoolOpen] = useState<boolean | null>(null);
  const [todoDraftTitle, setTodoDraftTitle] = useState("");
  const [todoCreating, setTodoCreating] = useState(false);
  const [todoDrag, setTodoDrag] = useState<{
    todo: QuickTodo;
    x: number;
    y: number;
    hoverTarget: string | null;
  } | null>(null);

  // WBS collapse state
  const [collapsedPhases, setCollapsedPhases] = useState<Record<string, boolean>>({});
  const [hideClosedNodes, setHideClosedNodes] = useState(false);

  // Matter-scoped dossier (avoids global 250-entry truncation) & WBS workflow templates
  const [caseDossier, setCaseDossier] = useState<DossierEntry[] | null>(null);
  const [workflows, setWorkflows] = useState<WorkflowTemplate[]>([]);
  const [selectedWfCode, setSelectedWfCode] = useState("");
  const [wfAnchorDate, setWfAnchorDate] = useState(localTodayYmd());
  const [applyingWf, setApplyingWf] = useState(false);
  const [wfPreview, setWfPreview] = useState<WorkflowPreviewResult | null>(null);
  const [showInlineWfPreview, setShowInlineWfPreview] = useState(false);
  const [workflowStudioOpen, setWorkflowStudioOpen] = useState(false);

  // 3-scale semantic view modes: Client x 4-Track Matrix <-> Split Ledger <-> Single-Case Detail
  const workspaceRef = useRef<HTMLDivElement | null>(null);
  const [rawCaseViewMode, setRawCaseViewMode] = useViewMemory<"matrix" | "split" | "fullPage" | "overview">(
    "cases.viewMode",
    "split"
  );
  const caseViewMode: "matrix" | "split" | "fullPage" =
    rawCaseViewMode === "overview" ? "matrix" : rawCaseViewMode;
  const setCaseViewMode = (next: "matrix" | "split" | "fullPage") => setRawCaseViewMode(next);
  const [overviewLayout, setOverviewLayout] = useState<"matrix" | "board" | "table">("matrix");
  const [planSubMode, setPlanSubMode] = useState<"wbs" | "board">("wbs");
  const [subtaskDrafts, setSubtaskDrafts] = useState<Record<string, string>>({});
  const [caseDragCode, setCaseDragCode] = useState<string | null>(null);
  const [caseDragPos, setCaseDragPos] = useState<{ x: number; y: number; title: string; hoverTarget: string | null } | null>(null);

  useWheelZoom<"matrix" | "split" | "fullPage">({
    containerRef: workspaceRef,
    levels: ["matrix", "split", "fullPage"] as const,
    current: caseViewMode,
    onChange: setCaseViewMode,
  });

  useEffect(() => {
    if (quickTodos !== undefined) return;
    let active = true;
    api
      .quickTodoList(true)
      .then((list) => {
        if (active) setFallbackQuickTodos(list);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [quickTodos]);

  useEffect(() => {
    setStageAiPreview(null);
    setStageShortNote("");
  }, [selectedCode]);

  useEffect(() => {
    api.listProcedureTracks().then(setTracks).catch(() => {});
    api
      .listWorkflows()
      .then((list) => {
        setWorkflows(list);
        if (list[0]) setSelectedWfCode(list[0].code);
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (initialMatterCode) {
      setSelectedCode(initialMatterCode);
      setPendingMatterSwitch(null);
    }
  }, [initialMatterCode]);

  useEffect(() => {
    if (initialTab) setDetailTab(initialTab);
  }, [initialTab]);

  useEffect(() => {
    if (!showInlineWfPreview || !selectedWfCode || !wfAnchorDate) {
      if (!showInlineWfPreview) setWfPreview(null);
      return;
    }
    let active = true;
    api
      .previewWorkflow(selectedWfCode, wfAnchorDate)
      .then((res) => {
        if (active) setWfPreview(res);
      })
      .catch(() => {
        if (active) setWfPreview(null);
      });
    return () => {
      active = false;
    };
  }, [showInlineWfPreview, selectedWfCode, wfAnchorDate]);

  const clientGroups = useMemo(
    () => ["全部", ...Array.from(new Set(matters.map((m) => m.clientGroup)))],
    [matters]
  );

  const ownerOptions = useMemo(
    () => [
      "全部",
      ...Array.from(
        new Set(
          matters
            .flatMap((m) => m.leadOwners.split(/[,，、/]/))
            .map((s) => s.trim())
            .filter(Boolean)
        )
      ),
    ],
    [matters]
  );

  const filteredMatters = useMemo(() => {
    const q = search.trim().toLowerCase();
    return matters.filter((m) => {
      if (clientFilter !== "全部" && m.clientGroup !== clientFilter) return false;
      if (healthFilter !== "全部" && m.healthStatus !== healthFilter) return false;
      if (ownerFilter !== "全部" && !m.leadOwners.includes(ownerFilter)) return false;
      if (urgencyFilter === "near7") {
        if (m.isQuietWaiting || m.nearestDaysRemaining === null || m.nearestDaysRemaining === undefined || m.nearestDaysRemaining > 7) {
          return false;
        }
      } else if (urgencyFilter === "overdue") {
        if (m.isQuietWaiting || m.nearestDaysRemaining === null || m.nearestDaysRemaining === undefined || m.nearestDaysRemaining >= 0) {
          return false;
        }
      } else if (urgencyFilter === "client_gate") {
        const hasGate = nodes.some(
          (n) =>
            n.matterCode === m.matterCode &&
            !isNodeClosed(n.status) &&
            (n.status === "待客户确认" || n.nodeKind === "待客户决策" || n.nodeKind === "待澄清事项")
        );
        if (!hasGate) return false;
      } else if (urgencyFilter === "quiet") {
        if (!m.isQuietWaiting) return false;
      }
      if (trackFilter !== "all") {
        const tr = procedureBundles?.[m.matterCode]?.profile.procedureTrack || "";
        if (trackFilter === "other") {
          if (
            [
              "civil_litigation",
              "admin_ruling",
              "patent_invalidation",
              "admin_litigation",
            ].includes(tr)
          ) {
            return false;
          }
        } else if (tr !== trackFilter) {
          return false;
        }
      }
      if (q) {
        const hay = `${m.matterCode} ${m.title} ${m.clientGroup} ${m.docketNo} ${m.patentNo} ${m.stageSummary} ${m.leadOwners}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [matters, nodes, clientFilter, healthFilter, ownerFilter, urgencyFilter, trackFilter, search, procedureBundles]);

  const activeFilterCount =
    (clientFilter !== "全部" ? 1 : 0) +
    (trackFilter !== "all" ? 1 : 0) +
    (healthFilter !== "全部" ? 1 : 0) +
    (urgencyFilter !== "all" ? 1 : 0) +
    (ownerFilter !== "全部" ? 1 : 0) +
    (search.trim() ? 1 : 0);

  const resetCaseFilters = () => {
    setClientFilter("全部");
    setTrackFilter("all");
    setHealthFilter("全部");
    setUrgencyFilter("all");
    setOwnerFilter("全部");
    setSearch("");
  };

  useEffect(() => {
    if (!selectedCode && filteredMatters.length > 0) {
      setSelectedCode(filteredMatters[0].matterCode);
    }
  }, [filteredMatters, selectedCode]);

  const loadDetail = async (code: string) => {
    if (!code) return;
    setLoading(true);
    setDetailError(null);
    try {
      const [d, b] = await Promise.all([
        api.getMatterDetail(code),
        api.getMatterProcedureBundle(code).catch(() => null),
      ]);
      setDetail(d);
      setBundle(b);
      setProfileDraft(b ? { ...b.profile } : null);
      setStageEdit(d.matter.stageSummary);
      setHealthEdit(d.matter.healthStatus);
      setDocketEdit(d.matter.docketNo);
      setPatentEdit(d.matter.patentNo);
      setForumEdit(d.matter.forum);
      setPartiesEdit(d.matter.parties);
      setOwnersEdit(d.matter.leadOwners);
    } catch (e) {
      setDetailError(String(e));
    } finally {
      setLoading(false);
    }
  };

  const loadedMatterCodeRef = useRef<string>("");
  const hasUnsavedRef = useRef<boolean>(false);

  const stageDirty = useMemo(() => {
    if (!detail) return false;
    return stageEdit !== detail.matter.stageSummary || healthEdit !== detail.matter.healthStatus;
  }, [detail, stageEdit, healthEdit]);

  const profileDirty = useMemo(() => {
    if (!detail || !profileDraft || !bundle) return false;
    if (
      stageDirty ||
      docketEdit !== detail.matter.docketNo ||
      patentEdit !== detail.matter.patentNo ||
      forumEdit !== detail.matter.forum ||
      partiesEdit !== detail.matter.parties ||
      ownersEdit !== detail.matter.leadOwners
    ) {
      return true;
    }
    const keys: Array<keyof MatterProfile> = [
      "procedureTrack",
      "subTrack",
      "ourRole",
      "ourEntities",
      "opponentEntities",
      "thirdPartyEntities",
      "patentTitle",
      "accusedProduct",
      "presidingJudge",
      "clerkName",
      "clerkContact",
      "filingDate",
      "statutoryTrialLimitDate",
      "hasForeignNoDomicile",
      "isForeignRelated",
    ];
    return keys.some((k) => profileDraft[k] !== bundle.profile[k]);
  }, [detail, profileDraft, bundle, stageDirty, docketEdit, patentEdit, forumEdit, partiesEdit, ownersEdit]);

  const hasUnsavedChanges = stageDirty || profileDirty;
  hasUnsavedRef.current = hasUnsavedChanges;

  useEffect(() => {
    if (!selectedCode) return;
    if (loadedMatterCodeRef.current !== selectedCode) {
      loadedMatterCodeRef.current = selectedCode;
      void loadDetail(selectedCode);
      return;
    }
    if (!hasUnsavedRef.current) {
      void loadDetail(selectedCode);
    }
  }, [selectedCode, matters]);

  const selectMatterSafely = (nextCode: string, nextViewMode?: "matrix" | "split" | "fullPage") => {
    if (!nextCode) return;
    if (nextCode === selectedCode) {
      if (nextViewMode) setCaseViewMode(nextViewMode);
      return;
    }
    if (hasUnsavedChanges) {
      setPendingMatterSwitch(nextCode);
      if (nextViewMode) setCaseViewMode(nextViewMode);
      return;
    }
    setPendingMatterSwitch(null);
    setSelectedCode(nextCode);
    if (nextViewMode) setCaseViewMode(nextViewMode);
  };

  const resolvedQuickTodos = quickTodos ?? fallbackQuickTodos;

  const matterTodos = useMemo(() => {
    if (!selectedCode) return [];
    return resolvedQuickTodos.filter((t) => t.matterCode === selectedCode);
  }, [resolvedQuickTodos, selectedCode]);

  const openMatterTodos = useMemo(() => matterTodos.filter((t) => !t.done), [matterTodos]);
  const doneMatterTodos = useMemo(() => matterTodos.filter((t) => t.done), [matterTodos]);

  const refreshLocalQuickTodos = async () => {
    if (quickTodos !== undefined) return;
    try {
      const list = await api.quickTodoList(true);
      setFallbackQuickTodos(list);
    } catch {
      // ignore
    }
  };

  const handleToggleCaseTodo = async (todo: QuickTodo) => {
    const nextDone = !todo.done;
    try {
      if (onToggleQuickTodo) {
        await onToggleQuickTodo(todo.id, nextDone);
      } else {
        const updated = await api.quickTodoToggle(todo.id, nextDone);
        setFallbackQuickTodos((prev) => prev.map((t) => (t.id === todo.id ? updated : t)));
        onMutated();
      }
    } catch (err) {
      onTriggerSeal("更新轻待办状态失败", String(err), "oxblood");
    }
  };

  const handleCreateCaseTodo = async () => {
    const clean = todoDraftTitle.trim();
    if (!clean || !detail || todoCreating) return;
    setTodoCreating(true);
    try {
      if (onCreateQuickTodo) {
        await onCreateQuickTodo(clean, detail.matter.matterCode);
      } else {
        const created = await api.quickTodoCreate(clean, detail.matter.matterCode);
        setFallbackQuickTodos((prev) => [created, ...prev]);
        onMutated();
      }
      setTodoDraftTitle("");
      onTriggerSeal("已记入本案轻待办", clean, "gold");
    } catch (err) {
      onTriggerSeal("新建轻待办失败", String(err), "oxblood");
    } finally {
      setTodoCreating(false);
    }
  };

  const handlePromoteCaseTodoToNode = async (
    todo: QuickTodo,
    targetStatus = "未开始"
  ) => {
    if (!detail) return;
    try {
      if (onPromoteTodoToNode) {
        await onPromoteTodoToNode(todo, {
          status: targetStatus,
          dueDate: todo.dueDate || undefined,
          nodeKind: "内部任务",
        });
      } else {
        const created = await api.createNode({
          matterCode: detail.matter.matterCode,
          title: todo.title,
          nodeKind: "内部任务",
          dateCertainty: todo.dueDate ? "内部目标" : "预计窗口",
          dueDate: todo.dueDate || undefined,
          status: targetStatus,
          sourceRef: `轻量待办 #${todo.id}`,
        });
        const updated = await api.quickTodoToggle(todo.id, true);
        setFallbackQuickTodos((prev) => prev.map((t) => (t.id === todo.id ? updated : t)));
        onMutated();
        onTriggerSeal("已转为正式排期节点", `${created.nodeCode} · ${created.title}`, "gold");
      }
      await loadDetail(detail.matter.matterCode);
      await refreshLocalQuickTodos();
    } catch (err) {
      onTriggerSeal("转为正式节点失败", String(err), "oxblood");
    }
  };

  const handleGenerateStageSummaryAi = async () => {
    if (!detail || stageAiLoading) return;
    setStageAiLoading(true);
    try {
      const pv = await api.enrichStageSummaryAi({
        matterCode: detail.matter.matterCode,
        shortNote: stageShortNote.trim() || undefined,
        currentStage: stageEdit,
      });
      setStageAiPreview(pv);
    } catch {
      const fallback = buildFallbackStageSummaryPreview({
        matterCode: detail.matter.matterCode,
        shortNote: stageShortNote.trim() || undefined,
        currentStage: stageEdit,
        matter: detail.matter,
        openNodes: detail.nodes,
        recentEvents: detail.events,
      });
      setStageAiPreview(fallback);
    } finally {
      setStageAiLoading(false);
    }
  };

  const handleWorkspaceContextMenu = (e: React.MouseEvent) => {
    const target = e.target as HTMLElement | null;
    if (
      target &&
      (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)
    ) {
      return;
    }
    e.preventDefault();
    if (caseViewMode === "fullPage") {
      setCaseViewMode("split");
    } else if (caseViewMode === "split") {
      setCaseViewMode("matrix");
    } else if (activeFilterCount > 0) {
      resetCaseFilters();
    }
  };

  // j / k keyboard list navigation
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (hasOpenOverlay() || isImeComposing(e)) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (filteredMatters.length === 0) return;
      const idx = filteredMatters.findIndex((m) => m.matterCode === selectedCode);
      if (e.key === "j") {
        const next = filteredMatters[Math.min(filteredMatters.length - 1, Math.max(0, idx + 1))];
        if (next) selectMatterSafely(next.matterCode);
      } else if (e.key === "k") {
        const prev = filteredMatters[Math.max(0, idx - 1)];
        if (prev) selectMatterSafely(prev.matterCode);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [filteredMatters, selectedCode, hasUnsavedChanges]);

  useEffect(() => {
    if (!selectedCode) {
      setCaseDossier(null);
      return;
    }
    let cancelled = false;
    api
      .dossierList({ matterCode: selectedCode, sortBy: "evidence", limit: 500 })
      .then((rows) => {
        if (!cancelled) setCaseDossier(rows);
      })
      .catch(() => {
        if (!cancelled) setCaseDossier(null);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedCode, dossierEntries]);

  const matterDossier = useMemo(() => {
    if (caseDossier) return caseDossier;
    return dossierEntries.filter(
      (d) =>
        d.matterCode === selectedCode ||
        d.secondaryMatters.includes(selectedCode) ||
        d.sharedMatters.includes(selectedCode)
    );
  }, [caseDossier, dossierEntries, selectedCode]);

  // Merge procedural cross-track links + keyword sibling suggestions without duplicates
  const parallelLinks = useMemo(() => {
    const map = new Map<
      string,
      {
        matterCode: string;
        badgeLabel: string;
        title: string;
        phaseLabel: string;
        isExplicit: boolean;
      }
    >();
    for (const rel of bundle?.relatedMatters ?? []) {
      map.set(rel.matterCode, {
        matterCode: rel.matterCode,
        badgeLabel: rel.badgeLabel,
        title: rel.title,
        phaseLabel: rel.currentPhaseLabel,
        isExplicit: rel.isExplicit,
      });
    }
    for (const s of findSiblingMatters(detail?.matter, matters)) {
      if (!map.has(s.matterCode)) {
        const b = procedureBundles?.[s.matterCode];
        map.set(s.matterCode, {
          matterCode: s.matterCode,
          badgeLabel: b?.trackDef.badgeLabel || s.caseType,
          title: s.title,
          phaseLabel: "",
          isExplicit: false,
        });
      }
    }
    return Array.from(map.values());
  }, [bundle, detail?.matter, matters, procedureBundles]);

  const projectStatsByCode = useMemo(() => {
    const map = new Map<
      string,
      { total: number; done: number; pct: number; overdue: number; nextMilestone?: NodeItem }
    >();
    const grouped = new Map<string, NodeItem[]>();
    for (const n of nodes) {
      const arr = grouped.get(n.matterCode) ?? [];
      arr.push(n);
      grouped.set(n.matterCode, arr);
    }
    for (const m of matters) {
      const list = grouped.get(m.matterCode) ?? [];
      const total = list.length;
      const done = list.filter((n) => isNodeClosed(n.status)).length;
      const pct = total > 0 ? Math.round((done / total) * 100) : m.realOpenNodesCount === 0 && !m.isQuietWaiting ? 100 : 0;
      const overdue = list.filter((n) => !isNodeClosed(n.status) && n.status !== "待通知" && n.isOverdue).length;
      const nextMilestone = list
        .filter((n) => !isNodeClosed(n.status) && n.status !== "待通知")
        .sort((a, b) => (a.daysRemaining ?? 9999) - (b.daysRemaining ?? 9999))[0];
      map.set(m.matterCode, { total, done, pct, overdue, nextMilestone });
    }
    return map;
  }, [matters, nodes]);

  const matrixClientRows = useMemo(() => {
    const map = new Map<
      string,
      {
        clientGroup: string;
        matters: Matter[];
        byTrack: Record<string, Matter[]>;
        otherMatters: Matter[];
        openNodesCount: number;
        nearestDueDate: string | null;
      }
    >();
    const canonicalKeys = new Set(MATRIX_TRACKS.map((t) => t.key));

    for (const m of filteredMatters) {
      const cg = m.clientGroup || "未归属客户";
      let row = map.get(cg);
      if (!row) {
        row = {
          clientGroup: cg,
          matters: [],
          byTrack: {
            civil_litigation: [],
            admin_ruling: [],
            patent_invalidation: [],
            admin_litigation: [],
          },
          otherMatters: [],
          openNodesCount: 0,
          nearestDueDate: null,
        };
        map.set(cg, row);
      }
      row.matters.push(m);
      row.openNodesCount += m.realOpenNodesCount;
      if (m.nearestDueDate && (!row.nearestDueDate || m.nearestDueDate < row.nearestDueDate)) {
        row.nearestDueDate = m.nearestDueDate;
      }
      const tr = procedureBundles?.[m.matterCode]?.profile.procedureTrack || "";
      if (canonicalKeys.has(tr)) {
        row.byTrack[tr].push(m);
      } else {
        row.otherMatters.push(m);
      }
    }

    return Array.from(map.values()).sort((a, b) => {
      const da = a.nearestDueDate || "9999-12-31";
      const db = b.nearestDueDate || "9999-12-31";
      if (da !== db) return da.localeCompare(db);
      return b.matters.length - a.matters.length;
    });
  }, [filteredMatters, procedureBundles]);

  const selectedMatterSummary = useMemo(
    () => filteredMatters.find((m) => m.matterCode === selectedCode) ?? matters.find((m) => m.matterCode === selectedCode) ?? null,
    [filteredMatters, matters, selectedCode]
  );

  const visibleMatterNodes = useMemo(() => {
    if (!detail) return [];
    return hideClosedNodes ? detail.nodes.filter((n) => !isNodeClosed(n.status)) : detail.nodes;
  }, [detail, hideClosedNodes]);

  const wbsTree = useMemo(() => buildMatterWbsTree(visibleMatterNodes), [visibleMatterNodes]);

  const handleStepClick = async (stageKey: string) => {
    if (!detail || !bundle) return;
    try {
      const updatedProfile: MatterProfile = { ...bundle.profile, currentPhaseKey: stageKey };
      const updated = await api.updateMatterProcedureProfile(detail.matter.matterCode, updatedProfile);
      setBundle(updated);
      setProfileDraft({ ...updated.profile });
      onMutated();
      const st = updated.trackDef.stages.find((s) => s.key === stageKey);
      onTriggerSeal("程序阶段已切换", `${detail.matter.matterCode} → ${st?.label || stageKey}`, "gold");
    } catch (e) {
      onTriggerSeal("切换程序阶段失败", String(e), "oxblood");
    }
  };

  const handleSaveStageSummary = async () => {
    if (!detail) return;
    try {
      await api.updateMatter(detail.matter.matterCode, {
        stageSummary: stageEdit,
        healthStatus: healthEdit,
      });
      onMutated();
      await loadDetail(detail.matter.matterCode);
      onTriggerSeal("阶段进展综述已更新", detail.matter.matterCode, "gold");
    } catch (e) {
      onTriggerSeal("保存阶段综述失败", String(e), "oxblood");
    }
  };

  const handleSaveFullProfile = async (): Promise<boolean> => {
    if (!detail) return false;
    setSavingProfile(true);
    try {
      await api.updateMatter(detail.matter.matterCode, {
        stageSummary: stageEdit,
        healthStatus: healthEdit,
        docketNo: docketEdit,
        patentNo: patentEdit,
        forum: forumEdit,
        parties: partiesEdit,
        leadOwners: ownersEdit,
      });
      if (profileDraft) {
        const updated = await api.updateMatterProcedureProfile(
          detail.matter.matterCode,
          profileDraft
        );
        setBundle(updated);
        setProfileDraft({ ...updated.profile });
      }
      onMutated();
      await loadDetail(detail.matter.matterCode);
      onTriggerSeal(
        profileDraft ? "完整档案与程序属性已保存" : "案件基础档案与阶段综述已保存",
        detail.matter.matterCode,
        "oxblood"
      );
      return true;
    } catch (e) {
      onTriggerSeal("保存完整档案失败", String(e), "oxblood");
      return false;
    } finally {
      setSavingProfile(false);
    }
  };

  const renderNodeRow = (n: NodeItem, indent = false) => {
    const closed = isNodeClosed(n.status);
    const smart = formatSmartNodeDate(n);
    const stages = [
      n.internalDraftStart && `初稿 ${n.internalDraftStart.slice(5)}`,
      n.internalReviewDate && `复核 ${n.internalReviewDate.slice(5)}`,
      n.sendClientDate && `发客户 ${n.sendClientDate.slice(5)}`,
    ].filter(Boolean);

    return (
      <div
        key={n.id}
        className="ui-hairline-row"
        style={{
          opacity: closed ? 0.6 : 1,
          paddingLeft: indent ? 28 : 14,
        }}
      >
        <div
          style={{ minWidth: 0, flex: 1, cursor: "pointer" }}
          onClick={() => onInspectNode(n.nodeCode)}
          title="点击展开节点详情抽屉并编辑全字段"
        >
          <div style={{ display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
            <span className="font-mono-code" style={{ fontSize: 12, fontWeight: 700, color: "var(--c-primary)" }}>
              {indent ? `↳ ${n.nodeCode}` : n.nodeCode}
            </span>
            <NodeNatureBadge node={n} />
            <DeadlineChip
              daysRemaining={n.daysRemaining}
              status={n.status}
              needsReview={n.needsReview}
              dateCertainty={n.dateCertainty}
              dueDate={n.dueDate}
              windowLabel={n.windowLabel}
            />
            <span className="font-mono-code" style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
              {smart.primaryLabel}
            </span>
            {!n.clientVisible && (
              <span className="dl-chip" style={{ fontSize: 10.5 }}>仅内部</span>
            )}
          </div>
          <div style={{ fontSize: 13.5, fontWeight: 600, marginTop: 4 }}>{n.title}</div>
          <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
            {[n.windowLabel, n.sourceRef, n.nextAction ? `下一步：${n.nextAction}` : ""].filter(Boolean).join(" · ") || n.dateCertainty}
          </div>
          {stages.length > 0 && (
            <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-primary)", marginTop: 3 }}>
              内控倒排：{stages.join(" → ")}
            </div>
          )}
        </div>
        <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
          <button type="button" className="btn-ghost" style={{ fontSize: 12 }} onClick={() => onInspectNode(n.nodeCode)}>
            <Edit3 size={12} /> 编辑
          </button>
          {!closed && (
            <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={() => onCompleteNode(n, "案件详情标记完成")}>
              <CheckCircle2 size={13} style={{ color: "var(--c-success)" }} /> 标记完成
            </button>
          )}
        </div>
      </div>
    );
  };

  const selectedTrackDefForEdit = useMemo(() => {
    if (!profileDraft) return bundle?.trackDef ?? null;
    return tracks.find((t) => t.track === profileDraft.procedureTrack) ?? bundle?.trackDef ?? null;
  }, [tracks, profileDraft, bundle]);

  return (
    <div
      ref={workspaceRef}
      onContextMenu={handleWorkspaceContextMenu}
      style={{ display: "flex", flexDirection: "column", gap: 10 }}
    >
      {/* Top 3-Scale Zoom Switcher: 全景矩阵 ↔ 分栏台账 ↔ 单案详情 */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <div className="seg-tabs" role="tablist" aria-label="案件视图缩放层级">
            <button
              type="button"
              className={`seg-tab ${caseViewMode === "matrix" ? "is-active" : ""}`}
              onClick={() => setCaseViewMode("matrix")}
              title="客户×四轨全景矩阵（⌘/Ctrl+滚轮缩放）"
            >
              <LayoutGrid size={12} /> 全景矩阵 ({filteredMatters.length})
            </button>
            <button
              type="button"
              className={`seg-tab ${caseViewMode === "split" ? "is-active" : ""}`}
              onClick={() => setCaseViewMode("split")}
              title="左侧目录 + 右侧案件详情分栏"
            >
              <List size={12} /> 分栏台账
            </button>
            <button
              type="button"
              className={`seg-tab ${caseViewMode === "fullPage" ? "is-active" : ""}`}
              onClick={() => setCaseViewMode("fullPage")}
              title="单案详情"
            >
              <Maximize2 size={12} /> 单案详情
            </button>
          </div>
          <span style={{ fontSize: 11, color: "var(--c-text-muted)" }}>
            单击预览 · 双击单案详情 · 右键返回
          </span>
        </div>

        {caseViewMode === "matrix" && (
          <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
            <CustomSelect
              compact
              value={clientFilter}
              onChange={setClientFilter}
              options={clientGroups.map((cg) => ({ value: cg, label: cg === "全部" ? `全部客户 (${matters.length})` : cg }))}
            />
            <div className="seg-tabs">
              <button type="button" className={`seg-tab ${overviewLayout === "matrix" ? "is-active" : ""}`} onClick={() => setOverviewLayout("matrix")}>
                客户×四轨全景
              </button>
              <button type="button" className={`seg-tab ${overviewLayout === "board" ? "is-active" : ""}`} onClick={() => setOverviewLayout("board")}>
                健康度分组
              </button>
              <button type="button" className={`seg-tab ${overviewLayout === "table" ? "is-active" : ""}`} onClick={() => setOverviewLayout("table")}>
                台账总表
              </button>
            </div>
          </div>
        )}
      </div>

      {caseViewMode === "matrix" ? (
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          {selectedMatterSummary && (
            <div
              className="ui-panel-subtle"
              style={{
                padding: "8px 12px",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 10,
                flexWrap: "wrap",
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0, flex: 1, flexWrap: "wrap" }}>
                <span className="font-mono-code" style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-primary)" }}>
                  {selectedMatterSummary.matterCode}
                </span>
                <strong style={{ fontSize: 12.5, color: "var(--c-text-heading)" }}>
                  {selectedMatterSummary.title}
                </strong>
                <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                  {selectedMatterSummary.clientGroup} · {selectedMatterSummary.stageSummary || selectedMatterSummary.healthStatus}
                </span>
              </div>
              <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5, padding: "3px 9px" }}
                  onClick={() => setCaseViewMode("split")}
                >
                  分栏查看
                </button>
                <button
                  type="button"
                  className="btn-primary"
                  style={{ fontSize: 11.5, padding: "3px 9px" }}
                  onClick={() => setCaseViewMode("fullPage")}
                >
                  进入单案详情
                </button>
              </div>
            </div>
          )}

          {overviewLayout === "matrix" ? (
            <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
              {/* Matrix Header Row */}
              <div
                className="cases-matrix-track"
                style={{
                  gridTemplateColumns: "180px repeat(4, minmax(0, 1fr))",
                  gap: 8,
                  padding: "6px 10px",
                  borderRadius: 8,
                  background: "var(--c-bg-subtle)",
                  border: "1px solid var(--c-border-light)",
                  fontSize: 11.5,
                  fontWeight: 700,
                  color: "var(--c-text-secondary)",
                }}
              >
                <div>客户群</div>
                {MATRIX_TRACKS.map((tr) => (
                  <div key={tr.key} style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span>{tr.label}</span>
                    <span className="tabular-nums" style={{ fontSize: 11, color: "var(--c-text-muted)" }}>
                      {filteredMatters.filter((m) => procedureBundles?.[m.matterCode]?.profile.procedureTrack === tr.key).length}
                    </span>
                  </div>
                ))}
              </div>

              {matrixClientRows.length === 0 ? (
                <div className="ui-panel-subtle" style={{ padding: 24, textAlign: "center", fontSize: 12.5, color: "var(--c-text-secondary)" }}>
                  暂无匹配的案件记录
                </div>
              ) : (
                matrixClientRows.map((row) => (
                  <div
                    key={row.clientGroup}
                    className="ui-card"
                    style={{ padding: 10, display: "flex", flexDirection: "column", gap: 8 }}
                  >
                    <div
                      className="cases-matrix-track"
                      style={{
                        gridTemplateColumns: "180px repeat(4, minmax(0, 1fr))",
                        gap: 8,
                        alignItems: "start",
                      }}
                    >
                      {/* Client Summary Column */}
                      <div style={{ display: "flex", flexDirection: "column", gap: 5, paddingRight: 6 }}>
                        <strong style={{ fontSize: 13, color: "var(--c-text-heading)" }}>{row.clientGroup}</strong>
                        <div style={{ display: "flex", gap: 5, flexWrap: "wrap" }}>
                          <span className="dl-chip" style={{ fontSize: 10.5 }}>{row.matters.length} 案</span>
                          <span className="dl-chip" style={{ fontSize: 10.5 }}>{row.openNodesCount} 待办</span>
                        </div>
                        {row.nearestDueDate && (
                          <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-warning)" }}>
                            最近截止 {row.nearestDueDate}
                          </span>
                        )}
                      </div>

                      {/* 4 Procedural Tracks */}
                      {MATRIX_TRACKS.map((tr) => {
                        const cellMatters = row.byTrack[tr.key] ?? [];
                        return (
                          <div
                            key={tr.key}
                            style={{
                              minHeight: 72,
                              padding: 6,
                              borderRadius: 8,
                              background: "var(--c-bg-subtle)",
                              border: "1px solid var(--c-border-light)",
                              display: "flex",
                              flexDirection: "column",
                              gap: 6,
                            }}
                          >
                            {cellMatters.length === 0 ? (
                              <span style={{ fontSize: 11, color: "var(--c-text-muted)", padding: "4px 2px" }}>—</span>
                            ) : (
                              cellMatters.map((m) => {
                                const st = projectStatsByCode.get(m.matterCode);
                                const pct = st?.pct ?? 0;
                                const isSelected = m.matterCode === selectedCode;
                                return (
                                  <button
                                    key={m.id}
                                    type="button"
                                    className={`cases-matrix-cell ${isSelected ? "is-selected" : ""}`}
                                    onClick={() => selectMatterSafely(m.matterCode)}
                                    onDoubleClick={() => selectMatterSafely(m.matterCode, "fullPage")}
                                    title="单击选中预览 · 双击进入单案详情"
                                    style={{ padding: "8px 9px", textAlign: "left", gap: 4 }}
                                  >
                                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4 }}>
                                      <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                                        <ProjectProgressRing pct={pct} size={13} />
                                        <span className="font-mono-code" style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-primary)" }}>
                                          {m.matterCode}
                                        </span>
                                      </span>
                                      <span className="tabular-nums" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                                        {st ? `${st.done}/${st.total}` : `${m.realOpenNodesCount}项`}
                                      </span>
                                    </div>
                                    <div style={{ fontSize: 12, fontWeight: 600, color: "var(--c-text-heading)", lineHeight: 1.3 }}>
                                      {m.title}
                                    </div>
                                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 10.5, color: "var(--c-text-secondary)", gap: 4 }}>
                                      <span>{m.healthStatus.split(" ")[0]}</span>
                                      <span className="font-mono-code" style={{ color: st?.overdue ? "var(--c-danger)" : "var(--c-text-secondary)" }}>
                                        {m.nearestDueDate || (m.isQuietWaiting ? "待排期" : "—")}
                                      </span>
                                    </div>
                                  </button>
                                );
                              })
                            )}
                          </div>
                        );
                      })}
                    </div>

                    {row.otherMatters.length > 0 && (
                      <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", paddingTop: 4, borderTop: "1px dashed var(--c-border-light)" }}>
                        <span style={{ fontSize: 11, color: "var(--c-text-secondary)", fontWeight: 600 }}>其他程序：</span>
                        {row.otherMatters.map((m) => {
                          const isSelected = m.matterCode === selectedCode;
                          return (
                            <button
                              key={m.id}
                              type="button"
                              className={`pill-btn ${isSelected ? "is-active" : ""}`}
                              style={{ fontSize: 11, padding: "2px 8px" }}
                              onClick={() => selectMatterSafely(m.matterCode)}
                              onDoubleClick={() => selectMatterSafely(m.matterCode, "fullPage")}
                              title="单击选中预览 · 双击进入单案详情"
                            >
                              <span className="font-mono-code">{m.matterCode}</span> {m.title}
                              {m.nearestDueDate ? ` · ${m.nearestDueDate.slice(5)}` : ""}
                            </button>
                          );
                        })}
                      </div>
                    )}
                  </div>
                ))
              )}
            </div>
          ) : overviewLayout === "board" ? (
            <div style={{ display: "grid", gridTemplateColumns: "repeat(4, minmax(220px, 1fr))", gap: 12, overflowX: "auto", alignItems: "start" }}>
              {HEALTH_OPTIONS.map((hs) => {
                const colMatters = filteredMatters.filter((m) => m.healthStatus === hs);
                return (
                  <div key={hs} className="ui-card" style={{ padding: 10, background: "var(--c-bg-subtle)", display: "flex", flexDirection: "column", gap: 8 }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 12.5, fontWeight: 700 }}>
                      <span>{hs}</span>
                      <span className="dl-chip">{colMatters.length}</span>
                    </div>
                    {colMatters.map((m) => {
                      const st = projectStatsByCode.get(m.matterCode);
                      const pct = st?.pct ?? 0;
                      const mb = procedureBundles?.[m.matterCode];
                      const isSelected = m.matterCode === selectedCode;
                      return (
                        <button
                          key={m.id}
                          type="button"
                          className={`cases-matrix-cell ${isSelected ? "is-selected" : ""}`}
                          onClick={() => selectMatterSafely(m.matterCode)}
                          onDoubleClick={() => selectMatterSafely(m.matterCode, "fullPage")}
                          title="单击选中预览 · 双击进入单案详情"
                          style={{ padding: 10, textAlign: "left", background: "var(--c-bg-elevated)", gap: 6 }}
                        >
                          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                            <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                              <ProjectProgressRing pct={pct} size={15} />
                              <span className="font-mono-code" style={{ fontSize: 12, fontWeight: 700, color: "var(--c-primary)" }}>{m.matterCode}</span>
                            </span>
                            {mb && <span className="dl-chip dl-chip--r2" style={{ fontSize: 10 }}>{mb.trackDef.badgeLabel}</span>}
                          </div>
                          <div style={{ fontSize: 13, fontWeight: 600, color: "var(--c-text-heading)", lineHeight: 1.35 }}>{m.title}</div>
                          {st && st.total > 0 && (
                            <div style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 11, color: "var(--c-text-secondary)" }}>
                              <div style={{ flex: 1, height: 4, borderRadius: 99, background: "var(--c-border)" }}>
                                <div style={{ width: `${pct}%`, height: "100%", borderRadius: 99, background: pct >= 100 ? "var(--c-success)" : "var(--c-primary)" }} />
                              </div>
                              <span className="tabular-nums">{st.done}/{st.total}</span>
                            </div>
                          )}
                          {st?.nextMilestone && (
                            <div style={{ fontSize: 11, color: "var(--c-warning)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              ◆ {st.nextMilestone.title} ({st.nextMilestone.dueDate || "待定"})
                            </div>
                          )}
                          <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11, color: "var(--c-text-muted)" }}>
                            <span>{m.clientGroup}</span>
                            <span>{m.leadOwners || "单人承办"}</span>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="ui-card" style={{ overflowX: "auto" }}>
              <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 12.5 }}>
                <thead>
                  <tr style={{ background: "var(--c-bg-subtle)", textAlign: "left", borderBottom: "1px solid var(--c-border)" }}>
                    <th style={{ padding: "9px 12px" }}>案件</th>
                    <th style={{ padding: "9px 10px" }}>程序健康度</th>
                    <th style={{ padding: "9px 10px" }}>节点进度</th>
                    <th style={{ padding: "9px 10px" }}>近期节点</th>
                    <th style={{ padding: "9px 10px" }}>主办</th>
                  </tr>
                </thead>
                <tbody>
                  {filteredMatters.map((m) => {
                    const st = projectStatsByCode.get(m.matterCode);
                    const pct = st?.pct ?? 0;
                    const isSelected = m.matterCode === selectedCode;
                    return (
                      <tr
                        key={m.id}
                        style={{
                          borderBottom: "1px solid var(--c-border-light)",
                          cursor: "pointer",
                          background: isSelected ? "var(--c-bg-selected)" : undefined,
                        }}
                        onClick={() => selectMatterSafely(m.matterCode)}
                        onDoubleClick={() => selectMatterSafely(m.matterCode, "fullPage")}
                        title="单击选中预览 · 双击进入单案详情"
                      >
                        <td style={{ padding: "9px 12px" }}>
                          <div style={{ fontWeight: 600 }}>
                            <span className="font-mono-code" style={{ color: "var(--c-primary)", marginRight: 6 }}>{m.matterCode}</span>
                            {m.title}
                          </div>
                          <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>{m.clientGroup} · {m.docketNo || m.patentNo}</div>
                        </td>
                        <td style={{ padding: "9px 10px" }}>{m.healthStatus}</td>
                        <td style={{ padding: "9px 10px" }}>
                          <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                            <ProjectProgressRing pct={pct} size={15} />
                            <span className="tabular-nums">{st ? `${st.done}/${st.total} (${pct}%)` : "0/0"}</span>
                          </div>
                        </td>
                        <td style={{ padding: "9px 10px", fontSize: 12 }}>
                          {st?.nextMilestone ? (
                            <span style={{ color: "var(--c-warning)" }}>
                              ◆ {st.nextMilestone.title} · {st.nextMilestone.dueDate || "待定"}
                            </span>
                          ) : (
                            <span style={{ color: "var(--c-text-muted)" }}>{m.isQuietWaiting ? "待官方通知" : "暂无近期节点"}</span>
                          )}
                        </td>
                        <td style={{ padding: "9px 10px", fontSize: 12 }}>{m.leadOwners || "—"}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      ) : (
      <div
        className="casy-cases-grid"
        style={{
          height: "calc(100vh - 152px)",
          gridTemplateColumns: caseViewMode === "fullPage" ? "minmax(0, 1fr)" : undefined,
        }}
      >
      {/* Left Master Index */}
      {caseViewMode !== "fullPage" && (
      <div className="ui-card" style={{ display: "flex", flexDirection: "column", overflow: "hidden" }}>
        <div style={{ padding: 12, borderBottom: "1px solid var(--c-border-light)", display: "flex", flexDirection: "column", gap: 8 }}>
          <div style={{ display: "flex", gap: 6 }}>
            <div style={{ position: "relative", flex: 1 }}>
              <Search size={13} style={{ position: "absolute", left: 10, top: 9, color: "var(--c-text-secondary)" }} />
              <input
                className="input-token"
                style={{ width: "100%", paddingLeft: 30, fontSize: 12.5 }}
                placeholder="搜案号、专利号 (j/k)..."
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </div>
            {onOpenCaseIntake && (
              <button
                type="button"
                className="btn-primary"
                style={{ fontSize: 12, padding: "5px 10px", flexShrink: 0 }}
                onClick={() => onOpenCaseIntake()}
                title="新建案件"
              >
                <Plus size={13} /> 立案
              </button>
            )}
          </div>

          <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
            {TRACK_FILTERS.map((tf) => (
              <button
                key={tf.id}
                type="button"
                onClick={() => setTrackFilter(tf.id)}
                className={trackFilter === tf.id ? "pill-btn is-active" : "pill-btn"}
                style={{ fontSize: 11, padding: "2px 7px" }}
              >
                {tf.label}
              </button>
            ))}
          </div>

          <CustomSelect
            compact
            width="100%"
            value={clientFilter}
            onChange={setClientFilter}
            options={clientGroups.map((cg) => ({ value: cg, label: cg === "全部" ? `全部客户 (${matters.length})` : cg }))}
          />
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
            <CustomSelect
              compact
              width="100%"
              value={healthFilter}
              onChange={setHealthFilter}
              options={[
                { value: "全部", label: "全部健康度" },
                ...HEALTH_OPTIONS.map((h) => ({ value: h, label: h })),
              ]}
            />
            <CustomSelect
              compact
              width="100%"
              value={urgencyFilter}
              onChange={(v) => setUrgencyFilter(v as typeof urgencyFilter)}
              options={[
                { value: "all", label: "全部时间窗口" },
                { value: "near7", label: "⚡ 7日内紧迫" },
                { value: "overdue", label: "🔥 已逾期" },
                { value: "client_gate", label: "💬 含待客户确认" },
                { value: "quiet", label: "⏳ 静默待通知" },
              ]}
            />
          </div>
          {ownerOptions.length > 2 && (
            <CustomSelect
              compact
              width="100%"
              value={ownerFilter}
              onChange={setOwnerFilter}
              options={ownerOptions.map((o) => ({ value: o, label: o === "全部" ? "全部主办人" : o }))}
            />
          )}
          {activeFilterCount > 0 && (
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 11, padding: "2px 6px", color: "var(--c-primary)", alignSelf: "flex-end" }}
              onClick={resetCaseFilters}
            >
              重置 {activeFilterCount} 项筛选
            </button>
          )}
        </div>

        <div style={{ flex: 1, overflowY: "auto" }} className="ui-hairline-list">
          {filteredMatters.map((m) => {
            const active = m.matterCode === selectedCode;
            const mb = procedureBundles?.[m.matterCode];
            const st = mb?.trackDef.stages.find((s) => s.key === mb.profile.currentPhaseKey);
            return (
              <button
                key={m.id}
                type="button"
                onClick={() => selectMatterSafely(m.matterCode)}
                onDoubleClick={() => selectMatterSafely(m.matterCode, "fullPage")}
                title="单击选中 · 双击进入单案详情"
                className={`ui-hairline-row ${active ? "is-selected" : ""}`}
                style={{
                  border: 0,
                  borderBottom: "1px solid var(--c-border-light)",
                  background: active ? "var(--c-bg-selected)" : "transparent",
                  borderLeft: active ? "3px solid var(--c-primary)" : "3px solid transparent",
                  paddingLeft: 11,
                  width: "100%",
                  textAlign: "left",
                  cursor: "pointer",
                  flexDirection: "column",
                  alignItems: "stretch",
                  gap: 4,
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 5 }}>
                    <ProjectProgressRing pct={projectStatsByCode.get(m.matterCode)?.pct ?? 0} size={14} />
                    <span className="font-mono-code" style={{ fontSize: 12, fontWeight: 700, color: "var(--c-primary)" }}>
                      {m.matterCode} {m.healthStatus.split(" ")[0]}
                    </span>
                    {mb && (
                      <span className="dl-chip dl-chip--r2" style={{ fontSize: 10, padding: "0 5px" }}>
                        {mb.trackDef.badgeLabel}
                      </span>
                    )}
                  </div>
                  <span className="tabular-nums" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                    {m.isQuietWaiting
                      ? "等排期"
                      : `${projectStatsByCode.get(m.matterCode)?.done ?? 0}/${projectStatsByCode.get(m.matterCode)?.total ?? m.realOpenNodesCount}`}
                  </span>
                </div>
                <div style={{ fontSize: 13, fontWeight: 600, color: "var(--c-text-heading)", lineHeight: 1.35 }}>
                  {m.title}
                </div>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 11, color: "var(--c-text-secondary)" }}>
                  <span>{st ? `${st.shortLabel} · ${m.clientGroup}` : m.clientGroup}</span>
                  <span className="font-mono-code">
                    {m.isQuietWaiting ? "待排期" : m.nearestDueDate || "—"}
                  </span>
                </div>
              </button>
            );
          })}
        </div>
      </div>
      )}

      {/* Right Detail Workspace */}
      <div className="ui-card" style={{ display: "flex", flexDirection: "column", overflow: "hidden" }}>
        {caseViewMode === "fullPage" && (
          <div
            style={{
              padding: "8px 20px",
              borderBottom: "1px solid var(--c-border-light)",
              background: "var(--c-bg-subtle)",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: 10,
              flexWrap: "wrap",
            }}
          >
            <button
              type="button"
              className="btn-secondary"
              style={{ fontSize: 12, padding: "4px 10px" }}
              onClick={() => setCaseViewMode("split")}
            >
              <ArrowLeft size={12} /> 返回分栏台账
            </button>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>快速切换案件：</span>
              <CustomSelect
                compact
                width={290}
                value={selectedCode}
                onChange={(code) => selectMatterSafely(code)}
                options={matters.map((m) => ({
                  value: m.matterCode,
                  label: `${m.matterCode} · ${m.title}`,
                }))}
              />
            </div>
          </div>
        )}
        {pendingMatterSwitch && (
          <div
            style={{
              padding: "8px 18px",
              background: "var(--c-warning-light)",
              borderBottom: "1px solid var(--c-warning)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
              flexWrap: "wrap",
              fontSize: 12,
            }}
          >
            <span style={{ display: "inline-flex", alignItems: "center", gap: 6, color: "var(--c-warning)", fontWeight: 600 }}>
              <AlertTriangle size={14} /> 当前案件「{selectedCode}」有未保存修改，切换至「{pendingMatterSwitch}」前是否先保存？
            </span>
            <div style={{ display: "flex", gap: 6 }}>
              <button
                type="button"
                className="btn-primary"
                style={{ fontSize: 11.5, padding: "3px 9px" }}
                disabled={savingProfile}
                onClick={async () => {
                  const ok = await handleSaveFullProfile();
                  if (ok) {
                    const target = pendingMatterSwitch;
                    setPendingMatterSwitch(null);
                    setSelectedCode(target);
                  }
                }}
              >
                保存并切换
              </button>
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "3px 9px" }}
                onClick={() => {
                  const target = pendingMatterSwitch;
                  setPendingMatterSwitch(null);
                  setSelectedCode(target);
                }}
              >
                放弃修改并切换
              </button>
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 11.5, padding: "3px 7px" }}
                onClick={() => setPendingMatterSwitch(null)}
              >
                留在当前案
              </button>
            </div>
          </div>
        )}
        {detailError && detail && (
          <div
            style={{
              padding: "8px 18px",
              background: "var(--c-danger-light)",
              borderBottom: "1px solid var(--c-danger)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
              fontSize: 12,
              color: "var(--c-danger)",
            }}
          >
            <span>刷新案件详情失败：{detailError}</span>
            <button type="button" className="btn-secondary" style={{ fontSize: 11.5, padding: "2px 8px" }} onClick={() => void loadDetail(selectedCode)}>
              重试
            </button>
          </div>
        )}
        {!detail ? (
          <DataState
            loading={loading}
            error={detailError}
            empty={!loading && !detailError}
            emptyTitle="请选择左侧案件"
            onRetry={() => void loadDetail(selectedCode)}
            children={null}
          />
        ) : (
          <>
            {/* Matter Header + Track & Cross-Procedure Links + Stage Stepper */}
            <div style={{ padding: "14px 20px 10px", borderBottom: "1px solid var(--c-border-light)", display: "flex", flexDirection: "column", gap: 10 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 12, flexWrap: "wrap" }}>
                <div style={{ minWidth: 0, flex: 1 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
                    <span className="font-mono-code" style={{ fontSize: 12, fontWeight: 700, padding: "2px 8px", borderRadius: 6, background: "var(--c-primary-light)", color: "var(--c-primary)" }}>
                      {detail.matter.matterCode}
                    </span>
                    {bundle && (
                      <span className="dl-chip dl-chip--r3" style={{ fontSize: 11 }}>
                        {bundle.trackDef.label}
                        {bundle.profile.instanceLevel ? ` · ${bundle.profile.instanceLevel}` : ""}
                        {bundle.profile.ourRole ? ` · 我方:${bundle.profile.ourRole}` : ""}
                      </span>
                    )}
                    <span style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
                      {detail.matter.clientGroup} · {detail.matter.healthStatus}
                    </span>
                    {bundle?.profile.hasForeignNoDomicile && (
                      <span className="dl-chip dl-chip--r2" style={{ fontSize: 10.5 }}>
                        涉外无住所 (30日期间)
                      </span>
                    )}
                  </div>
                  <h2 className="font-serif-sc" style={{ margin: "6px 0 6px", fontSize: 20, fontWeight: 600, color: "var(--c-text-heading)" }}>
                    {detail.matter.title}
                  </h2>

                  {/* Parallel Cross-Track Links Bar */}
                  <div style={{ display: "flex", alignItems: "center", gap: 5, flexWrap: "wrap" }}>
                    <span style={{ fontSize: 11, color: "var(--c-text-secondary)", display: "inline-flex", alignItems: "center", gap: 3 }}>
                      <GitBranch size={11} /> 关联并行程序：
                    </span>
                    {parallelLinks.map((lnk) => (
                      <span
                        key={lnk.matterCode}
                        className="pill-btn"
                        style={{ padding: "1px 7px", fontSize: 11, display: "inline-flex", alignItems: "center", gap: 4 }}
                      >
                        <button
                          type="button"
                          style={{ border: 0, background: "transparent", cursor: "pointer", color: "inherit", padding: 0, fontSize: 11 }}
                          onClick={() => selectMatterSafely(lnk.matterCode)}
                          title={`${lnk.title}${lnk.phaseLabel ? ` (${lnk.phaseLabel})` : ""}`}
                        >
                          [{lnk.badgeLabel}] <strong>{lnk.matterCode}</strong>
                          {lnk.phaseLabel ? ` · ${lnk.phaseLabel}` : ""}
                        </button>
                        {lnk.isExplicit && (
                          <button
                            type="button"
                            style={{ border: 0, background: "transparent", cursor: "pointer", padding: 0, opacity: 0.65, color: "inherit" }}
                            title="取消手动关联"
                            onClick={async () => {
                              try {
                                await api.removeMatterRelation(detail.matter.matterCode, lnk.matterCode);
                                await loadDetail(detail.matter.matterCode);
                                onTriggerSeal("已取消程序关联", `${detail.matter.matterCode} ↔ ${lnk.matterCode}`, "gold");
                              } catch (e) {
                                onTriggerSeal("取消关联失败", String(e), "oxblood");
                              }
                            }}
                          >
                            ×
                          </button>
                        )}
                      </span>
                    ))}
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11, padding: "1px 6px" }}
                      onClick={() => setShowLinkPicker((v) => !v)}
                    >
                      + 关联
                    </button>
                    {showLinkPicker && (
                      <div style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                        <CustomSelect
                          compact
                          width={196}
                          value={linkTargetCode}
                          onChange={setLinkTargetCode}
                          placeholder="选定关联案件…"
                          options={[
                            { value: "", label: "选定关联案件…" },
                            ...matters
                              .filter(
                                (m) =>
                                  m.matterCode !== detail.matter.matterCode &&
                                  !parallelLinks.some((p) => p.matterCode === m.matterCode)
                              )
                              .map((m) => ({
                                value: m.matterCode,
                                label: `${m.matterCode} · ${m.title.slice(0, 18)}`,
                              })),
                          ]}
                        />
                        <button
                          type="button"
                          className="btn-primary"
                          style={{ fontSize: 11, padding: "2px 8px" }}
                          disabled={!linkTargetCode}
                          onClick={async () => {
                            try {
                              await api.addMatterRelation(detail.matter.matterCode, linkTargetCode);
                              setLinkTargetCode("");
                              setShowLinkPicker(false);
                              await loadDetail(detail.matter.matterCode);
                              onTriggerSeal("已建立跨程序关联", detail.matter.matterCode, "gold");
                            } catch (e) {
                              onTriggerSeal("建立关联失败", String(e), "oxblood");
                            }
                          }}
                        >
                          确定
                        </button>
                      </div>
                    )}
                  </div>
                </div>

                <div style={{ display: "flex", gap: 7, flexWrap: "wrap" }}>
                  {caseViewMode === "split" && (
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 12 }}
                      onClick={() => setCaseViewMode("fullPage")}
                      title="进入单案详情"
                    >
                      <Maximize2 size={13} /> 单案详情
                    </button>
                  )}
                  <button type="button" className="btn-secondary" onClick={() => onOpenQuickCapture(detail.matter.matterCode)}>
                    <Plus size={13} /> 加节点
                  </button>
                  {onOpenPocket && (
                    <button type="button" className="btn-secondary" onClick={() => onOpenPocket([], detail.matter.matterCode)}>
                      <Inbox size={13} /> 归档文件
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn-primary"
                    onClick={() =>
                      onAskAi(
                        `请对案件 ${detail.matter.matterCode}（${detail.matter.title}）进行全面进度与风险研判，结合它的未完成节点与卷宗材料给出下一步建议。`,
                        detail.matter.matterCode
                      )
                    }
                  >
                    <Sparkles size={14} /> AI 研判
                  </button>
                </div>
              </div>

              {/* Interactive Horizontal Procedure Stage Stepper */}
              {bundle && bundle.trackDef.stages.length > 0 && (
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 4,
                    overflowX: "auto",
                    paddingBottom: 2,
                  }}
                >
                  {bundle.trackDef.stages.map((st, idx) => {
                    const currentIdx = bundle.trackDef.stages.findIndex(
                      (x) => x.key === bundle.profile.currentPhaseKey
                    );
                    const isCur = st.key === bundle.profile.currentPhaseKey;
                    const isPast = currentIdx >= 0 && idx < currentIdx;
                    return (
                      <React.Fragment key={st.key}>
                        {idx > 0 && (
                          <span style={{ color: "var(--c-border-strong)", fontSize: 11, userSelect: "none" }}>
                            →
                          </span>
                        )}
                        <button
                          type="button"
                          onClick={() => void handleStepClick(st.key)}
                          title={st.hint}
                          style={{
                            border: `1px solid ${isCur ? "var(--c-primary)" : "var(--c-border)"}`,
                            background: isCur
                              ? "var(--c-primary)"
                              : isPast
                              ? "var(--c-primary-light)"
                              : "var(--c-bg-subtle)",
                            color: isCur
                              ? "var(--c-primary-contrast)"
                              : isPast
                              ? "var(--c-primary)"
                              : "var(--c-text-secondary)",
                            borderRadius: 99,
                            padding: "3px 10px",
                            fontSize: 11.5,
                            fontWeight: isCur ? 700 : 500,
                            whiteSpace: "nowrap",
                            cursor: "pointer",
                          }}
                        >
                          {idx + 1}. {st.shortLabel}
                        </button>
                      </React.Fragment>
                    );
                  })}
                </div>
              )}

              {/* 3 Clean Intuitive Tabs */}
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <SegmentedTabs
                  value={detailTab}
                  onChange={setDetailTab}
                  items={[
                    {
                      id: "plan",
                      label: "排期与推进",
                      count: detail.nodes.filter((n) => !isNodeClosed(n.status)).length,
                    },
                    { id: "dossier", label: "案卷材料", count: matterDossier.length },
                    { id: "contacts", label: "案件干系人" },
                    { id: "profile", label: profileDirty ? "程序档案与审理信息 · 未保存" : "程序档案与审理信息" },
                  ]}
                />
                {hasUnsavedChanges && (
                  <span className="dl-chip dl-chip--review" style={{ fontSize: 11 }}>
                    有未保存修改
                  </span>
                )}
              </div>
            </div>

            {/* Tab Content */}
            <div style={{ flex: 1, overflowY: "auto", padding: 18 }}>
              {/* TAB 1: SCHEDULE, RECOMMENDER & EVENTS */}
              {detailTab === "plan" && (
                <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                  {/* Stage Summary + AI Preview Comparison */}
                  <div className="ui-panel-subtle" style={{ padding: "10px 12px", display: "flex", flexDirection: "column", gap: 8 }}>
                    <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                      <span style={{ fontSize: 12, fontWeight: 700, color: "var(--c-primary)" }}>阶段综述：</span>
                      <input
                        className="input-token"
                        style={{ flex: "1 1 260px", fontSize: 12.5 }}
                        value={stageEdit}
                        onChange={(e) => setStageEdit(e.target.value)}
                        onKeyDown={(e) => {
                          if (isImeComposing(e)) return;
                        }}
                        placeholder="输入当前阶段进展…"
                      />
                      <CustomSelect
                        compact
                        width={136}
                        value={healthEdit}
                        onChange={setHealthEdit}
                        options={HEALTH_OPTIONS.map((v) => ({ value: v, label: v }))}
                      />
                      {stageDirty && (
                        <span className="dl-chip dl-chip--review" style={{ fontSize: 10.5 }}>
                          有未保存修改
                        </span>
                      )}
                      <button
                        type="button"
                        className={stageDirty ? "btn-primary" : "btn-secondary"}
                        style={{ fontSize: 12 }}
                        onClick={() => void handleSaveStageSummary()}
                      >
                        <Check size={12} /> 保存综述
                      </button>
                    </div>
                    <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                      <input
                        className="input-token"
                        style={{ flex: "1 1 220px", fontSize: 12 }}
                        value={stageShortNote}
                        onChange={(e) => setStageShortNote(e.target.value)}
                        onKeyDown={(e) => {
                          if (isImeComposing(e)) return;
                          if (e.key === "Enter") {
                            e.preventDefault();
                            void handleGenerateStageSummaryAi();
                          }
                        }}
                        placeholder="补充一句最新动态（可选），结合近期节点与进展记录归纳…"
                      />
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 12, color: "var(--c-primary)" }}
                        disabled={stageAiLoading}
                        onClick={() => void handleGenerateStageSummaryAi()}
                      >
                        <Sparkles size={12} /> {stageAiLoading ? "归纳中…" : "AI 归纳进展"}
                      </button>
                    </div>
                    {stageAiPreview && (
                      <AiPreviewFillCard
                        title="阶段进展摘要对比"
                        aiUsed={stageAiPreview.aiUsed}
                        chips={[
                          { label: `参考 ${stageAiPreview.referencedCount} 条节点与记录` },
                        ]}
                        beforeText={stageEdit}
                        afterText={stageAiPreview.stageSummary}
                        beforeLabel="原文"
                        afterLabel="建议摘要"
                        fields={
                          stageAiPreview.suggestedNextStep
                            ? [{ label: "建议下步", value: stageAiPreview.suggestedNextStep }]
                            : []
                        }
                        adoptLabel="采纳填入"
                        loading={stageAiLoading}
                        onAdopt={() => {
                          setStageEdit(stageAiPreview.stageSummary);
                          setStageAiPreview(null);
                        }}
                        onRegenerate={() => void handleGenerateStageSummaryAi()}
                        onDismiss={() => setStageAiPreview(null)}
                      />
                    )}
                  </div>

                  {/* Toolbar: Hide Closed + WBS/Board Switch + Recommender */}
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
                      <div className="seg-tabs" style={{ padding: 2 }}>
                        <button
                          type="button"
                          className={`seg-tab ${planSubMode === "wbs" ? "is-active" : ""}`}
                          style={{ fontSize: 11.5, padding: "2px 8px" }}
                          onClick={() => setPlanSubMode("wbs")}
                        >
                          <List size={11} /> WBS 阶段树
                        </button>
                        <button
                          type="button"
                          className={`seg-tab ${planSubMode === "board" ? "is-active" : ""}`}
                          style={{ fontSize: 11.5, padding: "2px 8px" }}
                          onClick={() => setPlanSubMode("board")}
                        >
                          <Kanban size={11} /> 本案看板
                        </button>
                      </div>
                      <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 12, cursor: "pointer" }}>
                        <input type="checkbox" checked={hideClosedNodes} onChange={(e) => setHideClosedNodes(e.target.checked)} />
                        隐藏已完成
                      </label>
                    </div>
                    <div style={{ display: "flex", gap: 6 }}>
                      <button
                        type="button"
                        className={showRecommender ? "btn-primary" : "btn-secondary"}
                        style={{ fontSize: 12 }}
                        onClick={() => setShowRecommender((v) => !v)}
                      >
                        <Sparkles size={12} /> {showRecommender ? "收起推荐" : "推荐后续节点"}
                      </button>
                      {onOpenTaskCreate && (
                        <button
                          type="button"
                          className="btn-primary"
                          style={{ fontSize: 12 }}
                          onClick={() =>
                            onOpenTaskCreate({
                              matterCodes: [detail.matter.matterCode],
                              mode: "single",
                            })
                          }
                        >
                          <Plus size={12} /> 新建排期节点
                        </button>
                      )}
                      <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={() => onOpenQuickCapture(detail.matter.matterCode)}>
                        <Plus size={12} /> 快速录入
                      </button>
                    </div>
                  </div>

                  {workflows.length > 0 && (
                    <div
                      className="ui-panel-subtle"
                      style={{
                        padding: "8px 12px",
                        display: "flex",
                        flexDirection: "column",
                        gap: 8,
                        fontSize: 12,
                      }}
                    >
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          flexWrap: "wrap",
                          gap: 8,
                        }}
                      >
                        <span style={{ fontWeight: 700, color: "var(--c-text-secondary)" }}>
                          <GitBranch size={12} style={{ verticalAlign: "-2px", marginRight: 4 }} />
                          WBS 程序包模板：
                        </span>
                        <CustomSelect
                          compact
                          width={250}
                          value={selectedWfCode}
                          onChange={setSelectedWfCode}
                          options={workflows.map((w) => ({
                            value: w.code,
                            label: `${w.name}（${w.category}）`,
                          }))}
                        />
                        <span style={{ color: "var(--c-text-muted)" }}>起算日</span>
                        <input
                          type="date"
                          className="input-token font-mono-code"
                          value={wfAnchorDate}
                          onChange={(e) => setWfAnchorDate(e.target.value)}
                          style={{ width: 132, height: 28, fontSize: 12, padding: "2px 7px" }}
                        />
                        <button
                          type="button"
                          className={showInlineWfPreview ? "btn-primary" : "btn-secondary"}
                          style={{ height: 28, fontSize: 12 }}
                          disabled={!selectedWfCode}
                          onClick={() => setShowInlineWfPreview((v) => !v)}
                        >
                          {showInlineWfPreview ? "收起预览" : "预览日期"}
                        </button>
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ height: 28, fontSize: 12 }}
                          disabled={applyingWf || !selectedWfCode}
                          onClick={async () => {
                            if (!detail || !selectedWfCode || applyingWf) return;
                            setApplyingWf(true);
                            try {
                              const created = await api.applyWorkflow(
                                selectedWfCode,
                                detail.matter.matterCode,
                                wfAnchorDate || localTodayYmd()
                              );
                              onMutated();
                              await loadDetail(detail.matter.matterCode);
                              onTriggerSeal(
                                `已展开 ${created.length} 个 WBS 节点`,
                                detail.matter.matterCode,
                                "gold"
                              );
                            } catch (e) {
                              onTriggerSeal("套用 WBS 模板失败", String(e), "oxblood");
                            } finally {
                              setApplyingWf(false);
                            }
                          }}
                        >
                          {applyingWf ? "生成中..." : "一键套用模板"}
                        </button>
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ height: 28, fontSize: 12 }}
                          onClick={() => setWorkflowStudioOpen(true)}
                          title="打开程序模板库，预览步骤并计算法定期限"
                        >
                          <ListChecks size={12} /> 程序模板库
                        </button>
                      </div>

                      {showInlineWfPreview && wfPreview && (
                        <div
                          style={{
                            borderTop: "1px solid var(--c-border-light)",
                            paddingTop: 8,
                            display: "flex",
                            flexDirection: "column",
                            gap: 5,
                          }}
                        >
                          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
                            <span style={{ fontWeight: 700, fontSize: 11.5, color: "var(--c-primary)" }}>
                              预览 · {wfPreview.parentTitle}（共 {wfPreview.steps.length} 步，起算日 {wfPreview.anchorDate}）
                            </span>
                            {wfPreview.hasUnverifiedYear && (
                              <span className="dl-chip dl-chip--review" style={{ fontSize: 10.5 }}>
                                含 2027+ 年份节点，已自动标 [待核对]
                              </span>
                            )}
                          </div>
                          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(230px, 1fr))", gap: 6 }}>
                            {wfPreview.steps.map((step) => (
                              <div
                                key={step.key}
                                style={{
                                  padding: "6px 8px",
                                  borderRadius: 7,
                                  background: "var(--c-bg-card)",
                                  border: "1px solid var(--c-border-light)",
                                  display: "flex",
                                  flexDirection: "column",
                                  gap: 2,
                                }}
                              >
                                <div style={{ fontWeight: 600, fontSize: 11.5, color: "var(--c-text-heading)" }}>
                                  {step.title}
                                </div>
                                <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-primary)" }}>
                                  {step.dueDate || "待官方通知"} · {step.nodeKind}
                                </div>
                                <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                                  {step.derivationNote}
                                </div>
                              </div>
                            ))}
                          </div>
                        </div>
                      )}
                    </div>
                  )}

                  {showRecommender && (
                    <div className="ui-panel-subtle" style={{ padding: 12 }}>
                      <NodeRecommendationPanel
                        title={`${detail.matter.matterCode} · 后续节点推荐`}
                        request={{
                          mode: "matter_flow",
                          matterCode: detail.matter.matterCode,
                        }}
                        matters={matters}
                        onMatterCreated={() => {
                          onMutated();
                        }}
                        onAdopted={async (res) => {
                          onMutated();
                          await loadDetail(detail.matter.matterCode);
                          onTriggerSeal(
                            `已采纳 ${res.createdNodes.length} 个排期节点`,
                            detail.matter.matterCode,
                            "gold"
                          );
                          setShowRecommender(false);
                        }}
                      />
                    </div>
                  )}

                  {/* Compact Case Kanban Board (Pointer Drag, Zero HTML5 Drag Conflict) vs WBS Phases */}
                  {planSubMode === "board" ? (
                    <div style={{ display: "grid", gridTemplateColumns: "repeat(4, minmax(175px, 1fr))", gap: 8, overflowX: "auto", alignItems: "start", position: "relative" }}>
                      {[
                        { id: "todo", label: "未开始", target: "未开始", fn: (n: NodeItem) => n.status === "未开始" },
                        { id: "prog", label: "进行中/待召开", target: "进行中", fn: (n: NodeItem) => n.status === "进行中" || n.status === "待召开" },
                        { id: "wait", label: "外部/待通知", target: "待客户确认", fn: (n: NodeItem) => n.status === "待客户确认" || n.status === "待核验" || n.status === "待通知" },
                        { id: "done", label: "已完成", target: "已完成", fn: (n: NodeItem) => isNodeClosed(n.status) },
                      ].map((col) => {
                        const colItems = detail.nodes.filter(col.fn);
                        const hovered =
                          caseDragPos?.hoverTarget === col.target ||
                          todoDrag?.hoverTarget === col.target;
                        return (
                          <div
                            key={col.id}
                            data-case-kanban-target={col.target}
                            className="ui-card"
                            style={{
                              padding: 8,
                              background: hovered ? "var(--c-bg-selected)" : "var(--c-bg-subtle)",
                              borderColor: hovered ? "var(--c-primary)" : undefined,
                              minHeight: 220,
                              display: "flex",
                              flexDirection: "column",
                              gap: 6,
                              transition: "background 0.12s ease, border-color 0.12s ease",
                            }}
                          >
                            <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11.5, fontWeight: 700 }}>
                              <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                                <LinearStatusGlyph status={col.target} size={12} /> {col.label}
                              </span>
                              <span className="dl-chip">{colItems.length}</span>
                            </div>
                            {colItems.map((cn) => (
                              <div
                                key={cn.id}
                                onPointerDown={(ev) => {
                                  if (ev.button !== 0) return;
                                  beginPointerDrag({
                                    startX: ev.clientX,
                                    startY: ev.clientY,
                                    hitAttr: "data-case-kanban-target",
                                    onMove: (x, y, hoverTarget) => {
                                      setCaseDragCode(cn.nodeCode);
                                      setCaseDragPos({ x, y, title: cn.title, hoverTarget });
                                    },
                                    onCancel: () => {
                                      setCaseDragCode(null);
                                      setCaseDragPos(null);
                                    },
                                    onDrop: async (targetStatus) => {
                                      setCaseDragCode(null);
                                      setCaseDragPos(null);
                                      if (!targetStatus || targetStatus === cn.status) return;
                                      if (targetStatus === "已完成") {
                                        onCompleteNode(cn, "看板拖入完成");
                                        return;
                                      }
                                      try {
                                        if (onUpdateNodeOptimistic) {
                                          await onUpdateNodeOptimistic(cn.nodeCode, { status: targetStatus });
                                        } else {
                                          await api.updateNode(cn.nodeCode, { status: targetStatus });
                                          onMutated();
                                        }
                                        await loadDetail(detail.matter.matterCode);
                                        onTriggerSeal(`已移至「${targetStatus}」`, cn.title, "gold");
                                      } catch (e) {
                                        onTriggerSeal("更新节点状态失败", String(e), "oxblood");
                                      }
                                    },
                                    onClick: () => onInspectNode(cn.nodeCode),
                                  });
                                }}
                                className="ui-card"
                                style={{
                                  padding: "7px 8px",
                                  background: "var(--c-bg-elevated)",
                                  cursor: "grab",
                                  display: "flex",
                                  flexDirection: "column",
                                  gap: 4,
                                  opacity: caseDragCode === cn.nodeCode ? 0.45 : 1,
                                  userSelect: "none",
                                  WebkitUserSelect: "none",
                                }}
                              >
                                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 4 }}>
                                  <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                                    <LinearPriorityBars node={cn} size={11} />
                                    <span className="font-mono-code" style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)" }}>{cn.nodeCode}</span>
                                  </span>
                                  <NodeNatureBadge node={cn} />
                                </div>
                                <div style={{ fontSize: 12, fontWeight: 600 }}>{cn.title}</div>
                                <DeadlineChip daysRemaining={cn.daysRemaining} status={cn.status} needsReview={cn.needsReview} dateCertainty={cn.dateCertainty} dueDate={cn.dueDate} windowLabel={cn.windowLabel} />
                              </div>
                            ))}
                          </div>
                        );
                      })}
                      {caseDragPos && (
                        <div
                          style={{
                            position: "fixed",
                            left: caseDragPos.x + 12,
                            top: caseDragPos.y + 12,
                            zIndex: 140,
                            pointerEvents: "none",
                            padding: "6px 11px",
                            borderRadius: 8,
                            background: "var(--c-bg-elevated)",
                            border: "1.5px solid var(--c-primary)",
                            boxShadow: "var(--c-shadow-pop)",
                            fontSize: 12,
                            fontWeight: 700,
                            maxWidth: 240,
                          }}
                        >
                          {caseDragPos.title}
                          {caseDragPos.hoverTarget && (
                            <span style={{ marginLeft: 8, color: "var(--c-primary)" }}>
                              → {caseDragPos.hoverTarget}
                            </span>
                          )}
                        </div>
                      )}
                    </div>
                  ) : (
                    <>
                      {wbsTree.phases.map((grp) => {
                        const collapsed = Boolean(collapsedPhases[grp.phase.nodeCode]);
                        const subDraft = subtaskDrafts[grp.phase.nodeCode] || "";
                        return (
                          <div key={grp.phase.id} className="ui-card" style={{ overflow: "hidden" }}>
                            <div
                              style={{
                                padding: "9px 14px",
                                background: "var(--c-bg-subtle)",
                                borderBottom: collapsed ? 0 : "1px solid var(--c-border-light)",
                                display: "flex",
                                justifyContent: "space-between",
                                alignItems: "center",
                                gap: 10,
                              }}
                            >
                              <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0, flex: 1 }}>
                                <button
                                  type="button"
                                  className="btn-ghost"
                                  style={{ padding: 2 }}
                                  onClick={() => setCollapsedPhases((p) => ({ ...p, [grp.phase.nodeCode]: !p[grp.phase.nodeCode] }))}
                                >
                                  {collapsed ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
                                </button>
                                <div style={{ cursor: "pointer", minWidth: 0 }} onClick={() => onInspectNode(grp.phase.nodeCode)}>
                                  <div style={{ fontSize: 13.5, fontWeight: 700, color: "var(--c-text-heading)", display: "flex", alignItems: "center", gap: 6 }}>
                                    <LinearStatusGlyph status={grp.phase.status} size={13} />
                                    <span className="font-mono-code" style={{ color: "var(--c-primary)" }}>{grp.phase.nodeCode}</span>
                                    <span>{grp.phase.title}</span>
                                  </div>
                                </div>
                              </div>
                              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                                <div style={{ width: 64, height: 5, borderRadius: 99, background: "var(--c-border)" }}>
                                  <div style={{ width: `${grp.pct}%`, height: "100%", borderRadius: 99, background: grp.pct >= 100 ? "var(--c-success)" : "var(--c-primary)" }} />
                                </div>
                                <span className="font-mono-code" style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                                  {grp.doneCount}/{grp.totalCount} ({grp.pct}%)
                                </span>
                              </div>
                            </div>
                            {!collapsed && (
                              <>
                                <div className="ui-hairline-list">
                                  {grp.children.map((ch) => renderNodeRow(ch, true))}
                                </div>
                                <div style={{ padding: "6px 14px", borderTop: "1px solid var(--c-border-light)", background: "var(--c-bg-page)", display: "flex", gap: 6, alignItems: "center" }}>
                                  <input
                                    className="input-token"
                                    style={{ flex: 1, fontSize: 11.5, padding: "4px 8px" }}
                                    placeholder={`+ 在「${grp.phase.title}」下快速拆解子任务，回车创建…`}
                                    value={subDraft}
                                    onChange={(e) => setSubtaskDrafts((p) => ({ ...p, [grp.phase.nodeCode]: e.target.value }))}
                                    onKeyDown={async (e) => {
                                      if (isImeComposing(e)) return;
                                      if (e.key === "Enter" && subDraft.trim()) {
                                        e.preventDefault();
                                        try {
                                          await api.createNode({
                                            matterCode: detail.matter.matterCode,
                                            parentId: grp.phase.id,
                                            wbsLevel: "L2-模块(Module)",
                                            nodeKind: "WBS工作项",
                                            dateCertainty: "内部目标",
                                            title: subDraft.trim(),
                                            status: "未开始",
                                          });
                                          setSubtaskDrafts((p) => ({ ...p, [grp.phase.nodeCode]: "" }));
                                          onMutated();
                                          await loadDetail(detail.matter.matterCode);
                                          onTriggerSeal("已拆解子任务", subDraft.trim(), "gold");
                                        } catch (err) {
                                          onTriggerSeal("拆解子任务失败", String(err), "oxblood");
                                        }
                                      }
                                    }}
                                  />
                                  <button
                                    type="button"
                                    className="btn-ghost"
                                    style={{ fontSize: 11.5, padding: "3px 8px" }}
                                    disabled={!subDraft.trim()}
                                    onClick={async () => {
                                      if (!subDraft.trim()) return;
                                      try {
                                        await api.createNode({
                                          matterCode: detail.matter.matterCode,
                                          parentId: grp.phase.id,
                                          wbsLevel: "L2-模块(Module)",
                                          nodeKind: "WBS工作项",
                                          dateCertainty: "内部目标",
                                          title: subDraft.trim(),
                                          status: "未开始",
                                        });
                                        setSubtaskDrafts((p) => ({ ...p, [grp.phase.nodeCode]: "" }));
                                        onMutated();
                                        await loadDetail(detail.matter.matterCode);
                                        onTriggerSeal("已拆解子任务", subDraft.trim(), "gold");
                                      } catch (err) {
                                        onTriggerSeal("拆解子任务失败", String(err), "oxblood");
                                      }
                                    }}
                                  >
                                    <Plus size={12} /> 拆解
                                  </button>
                                </div>
                              </>
                            )}
                          </div>
                        );
                      })}

                      {wbsTree.standalone.length > 0 && (
                        <div className="ui-card" style={{ overflow: "hidden" }}>
                          <div className="ui-hairline-list">
                            {wbsTree.standalone.map((n) => renderNodeRow(n, false))}
                          </div>
                        </div>
                      )}
                    </>
                  )}

                  {/* Layer 2: Scoped Case QuickTodo Companion Pool (auto-folds when formal nodes > 0) */}
                  {(() => {
                    const todoPoolCollapsed = shouldAutoCollapseCompanionPool(
                      detail.nodes.length,
                      manualTodoPoolOpen
                    );
                    return (
                      <div className="companion-pool-tray">
                        <button
                          type="button"
                          className="companion-pool-header"
                          onClick={() => setManualTodoPoolOpen(todoPoolCollapsed)}
                          aria-expanded={!todoPoolCollapsed}
                        >
                          <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                            {todoPoolCollapsed ? <ChevronRight size={13} /> : <ChevronDown size={13} />}
                            <span>
                              {formatCompanionSummaryLabel(
                                "本案轻待办池",
                                openMatterTodos.length,
                                todoPoolCollapsed,
                                "可快速添加临时提醒"
                              )}
                            </span>
                            {doneMatterTodos.length > 0 && (
                              <span style={{ fontSize: 11, color: "var(--c-text-muted)", fontWeight: 500 }}>
                                · 已处理 {doneMatterTodos.length}
                              </span>
                            )}
                          </span>
                          <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                            {todoPoolCollapsed ? "展开" : "收起"}
                          </span>
                        </button>
                        {!todoPoolCollapsed && (
                          <div className="companion-pool-body">
                            <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                              <input
                                className="input-token"
                                style={{ flex: 1, fontSize: 12, padding: "4px 8px" }}
                                placeholder={`记一条 ${detail.matter.matterCode} 临时待办，回车添加…`}
                                value={todoDraftTitle}
                                onChange={(e) => setTodoDraftTitle(e.target.value)}
                                onKeyDown={(e) => {
                                  if (isImeComposing(e)) return;
                                  if (e.key === "Enter" && todoDraftTitle.trim()) {
                                    e.preventDefault();
                                    void handleCreateCaseTodo();
                                  }
                                }}
                              />
                              <button
                                type="button"
                                className="btn-secondary"
                                style={{ fontSize: 11.5, padding: "4px 9px" }}
                                disabled={todoCreating || !todoDraftTitle.trim()}
                                onClick={() => void handleCreateCaseTodo()}
                              >
                                <Plus size={12} /> 记待办
                              </button>
                            </div>
                            {openMatterTodos.length === 0 ? (
                              <div style={{ fontSize: 11.5, color: "var(--c-text-muted)", padding: "4px 2px" }}>
                                暂无本案轻待办。需要纳入法定排期时可一键转为正式节点。
                              </div>
                            ) : (
                              <div className="ui-hairline-list">
                                {openMatterTodos.map((qt) => (
                                  <div
                                    key={qt.id}
                                    className="ui-hairline-row"
                                    style={{
                                      padding: "5px 4px",
                                      gap: 8,
                                      userSelect: planSubMode === "board" ? "none" : undefined,
                                      WebkitUserSelect: planSubMode === "board" ? "none" : undefined,
                                    }}
                                    onPointerDown={
                                      planSubMode === "board"
                                        ? (ev) => {
                                            if (ev.button !== 0) return;
                                            const targetEl = ev.target as HTMLElement | null;
                                            if (targetEl?.closest("button,input")) return;
                                            beginPointerDrag({
                                              startX: ev.clientX,
                                              startY: ev.clientY,
                                              hitAttr: "data-case-kanban-target",
                                              onMove: (x, y, hoverTarget) =>
                                                setTodoDrag({ todo: qt, x, y, hoverTarget }),
                                              onCancel: () => setTodoDrag(null),
                                              onDrop: async (targetStatus) => {
                                                setTodoDrag(null);
                                                if (!targetStatus) return;
                                                await handlePromoteCaseTodoToNode(qt, targetStatus);
                                              },
                                            });
                                          }
                                        : undefined
                                    }
                                    title={
                                      planSubMode === "board"
                                        ? "可拖拽到上方看板列直接转为正式节点"
                                        : undefined
                                    }
                                  >
                                    <label style={{ display: "flex", alignItems: "center", gap: 7, flex: 1, minWidth: 0, cursor: "pointer", fontSize: 12 }}>
                                      <input
                                        type="checkbox"
                                        checked={qt.done}
                                        onChange={() => void handleToggleCaseTodo(qt)}
                                      />
                                      <span style={{ color: "var(--c-text-heading)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                                        {qt.title}
                                      </span>
                                      {qt.dueDate && (
                                        <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                                          {qt.dueDate}
                                        </span>
                                      )}
                                    </label>
                                    <button
                                      type="button"
                                      className="btn-ghost"
                                      style={{ fontSize: 11, padding: "2px 7px", color: "var(--c-primary)", flexShrink: 0 }}
                                      onClick={() => void handlePromoteCaseTodoToNode(qt)}
                                      title="转为正式排期节点"
                                    >
                                      <ArrowUpRight size={11} /> 转为正式节点
                                    </button>
                                  </div>
                                ))}
                              </div>
                            )}
                          </div>
                        )}
                      </div>
                    );
                  })()}

                  {todoDrag && (
                    <div
                      style={{
                        position: "fixed",
                        left: todoDrag.x + 12,
                        top: todoDrag.y + 12,
                        zIndex: 145,
                        pointerEvents: "none",
                        padding: "6px 11px",
                        borderRadius: 8,
                        background: "var(--c-bg-elevated)",
                        border: "1.5px solid var(--c-primary)",
                        boxShadow: "var(--c-shadow-pop)",
                        fontSize: 12,
                        fontWeight: 700,
                        maxWidth: 240,
                      }}
                    >
                      {todoDrag.todo.title}
                      {todoDrag.hoverTarget && (
                        <span style={{ marginLeft: 8, color: "var(--c-primary)" }}>
                          → 转为节点 ({todoDrag.hoverTarget})
                        </span>
                      )}
                    </div>
                  )}

                  {/* Layer 3: Process Events & Promotion Loop */}
                  <CaseEventsTimeline
                    matterCode={detail.matter.matterCode}
                    matterTitle={detail.matter.title}
                    events={detail.events}
                    matterNodes={detail.nodes}
                    onRefreshDetail={() => loadDetail(detail.matter.matterCode)}
                    onMutated={onMutated}
                    onInspectNode={onInspectNode}
                    onEditEvent={onOpenEventModal ? (ev) => onOpenEventModal({ event: ev }) : undefined}
                    onPromoteEventToNode={onPromoteEventToNode}
                    onTriggerSeal={onTriggerSeal}
                  />
                </div>
              )}

              {/* TAB 2: CASE DOSSIER */}
              {detailTab === "dossier" && (
                <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span style={{ fontSize: 12.5, color: "var(--c-text-secondary)" }}>
                      本案已归档 {matterDossier.length} 份卷宗材料（含跨案共享证据与往来底稿）
                    </span>
                    <div style={{ display: "flex", gap: 8 }}>
                      {onOpenPocket && (
                        <button type="button" className="btn-primary" style={{ fontSize: 12 }} onClick={() => onOpenPocket([], detail.matter.matterCode)}>
                          <Inbox size={13} /> 归档文件至本案
                        </button>
                      )}
                      <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={() => onJumpToDossier(detail.matter.matterCode)}>
                        <FolderOpenDot size={13} /> 在案卷库查看
                      </button>
                    </div>
                  </div>
                  <div className="ui-hairline-list">
                    {matterDossier.length === 0 ? (
                      <div style={{ padding: 24, textAlign: "center", color: "var(--c-text-secondary)" }}>
                        本案暂无已归档卷宗材料，可点击右上角「归档文件」录入。
                      </div>
                    ) : (
                      matterDossier.map((d) => (
                        <div
                          key={d.id}
                          className="ui-hairline-row"
                          style={{ cursor: "pointer" }}
                          onClick={() => onJumpToDossier(detail.matter.matterCode, d.id)}
                        >
                          <div style={{ minWidth: 0 }}>
                            <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                              {d.evidenceNo && (
                                <span className="dl-chip dl-chip--r2">{d.partyRole} {d.evidenceNo}</span>
                              )}
                              <span className="dl-chip">{d.stageFolder}</span>
                              {d.docDate && <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>{d.docDate}</span>}
                            </div>
                            <div style={{ fontSize: 13, fontWeight: 600, marginTop: 4 }}>{d.originalName}</div>
                          </div>
                          <button type="button" className="btn-secondary" style={{ fontSize: 12 }}>
                            <FileText size={12} /> 预览
                          </button>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              )}

              {/* TAB 2B: CONTACTS DIRECTORY */}
              {detailTab === "contacts" && (
                <CaseContactsPanel
                  matterCode={detail.matter.matterCode}
                  onMutated={onMutated}
                  onTriggerSeal={onTriggerSeal}
                />
              )}

              {/* TAB 3: FULL PROCEDURE PROFILE & BENCH / CONTACTS */}
              {detailTab === "profile" && profileDraft && (
                <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                  <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                        <strong style={{ fontSize: 13.5 }}>四轨程序结构化档案</strong>
                        {profileDirty && (
                          <span className="dl-chip dl-chip--review" style={{ fontSize: 10.5 }}>
                            有未保存修改
                          </span>
                        )}
                      </div>
                      <button
                        type="button"
                        className="btn-primary"
                        style={{ fontSize: 12 }}
                        disabled={savingProfile}
                        onClick={() => void handleSaveFullProfile()}
                      >
                        <Check size={13} /> {savingProfile ? "保存中…" : "保存程序档案"}
                      </button>
                    </div>

                    <div style={{ display: "grid", gridTemplateColumns: "repeat(3, minmax(0, 1fr))", gap: 10, fontSize: 12 }}>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>法定程序轨道</div>
                        <CustomSelect
                          compact
                          width="100%"
                          value={profileDraft.procedureTrack}
                          onChange={(val) => {
                            const nextDef = tracks.find((t) => t.track === val);
                            setProfileDraft({
                              ...profileDraft,
                              procedureTrack: val,
                              subTrack: nextDef?.subTracks[0]?.key || "",
                              ourRole: nextDef?.validRoles[0] || profileDraft.ourRole,
                              currentPhaseKey: nextDef?.stages[0]?.key || profileDraft.currentPhaseKey,
                            });
                          }}
                          options={tracks.map((t) => ({ value: t.track, label: t.label }))}
                        />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>细分程序类型</div>
                        <CustomSelect
                          compact
                          width="100%"
                          value={profileDraft.subTrack}
                          onChange={(val) => setProfileDraft({ ...profileDraft, subTrack: val })}
                          options={(selectedTrackDefForEdit?.subTracks ?? []).map((st) => ({
                            value: st.key,
                            label: st.label,
                          }))}
                        />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>我方程序地位</div>
                        <CustomSelect
                          compact
                          width="100%"
                          value={profileDraft.ourRole}
                          onChange={(val) => setProfileDraft({ ...profileDraft, ourRole: val })}
                          options={(selectedTrackDefForEdit?.validRoles ?? ["原告", "被告", "第三人"]).map((r) => ({
                            value: r,
                            label: r,
                          }))}
                        />
                      </div>

                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>案号 / 无效号 / 裁决号</div>
                        <input className="input-token font-mono-code" value={docketEdit} onChange={(e) => setDocketEdit(e.target.value)} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>审理法院 / 知产局 / 国知局</div>
                        <input className="input-token" value={forumEdit} onChange={(e) => setForumEdit(e.target.value)} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>涉案专利号</div>
                        <input className="input-token font-mono-code" value={patentEdit} onChange={(e) => setPatentEdit(e.target.value)} />
                      </div>

                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>我方主体</div>
                        <input className="input-token" value={profileDraft.ourEntities} onChange={(e) => setProfileDraft({ ...profileDraft, ourEntities: e.target.value })} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>对方当事人</div>
                        <input className="input-token" value={profileDraft.opponentEntities} onChange={(e) => setProfileDraft({ ...profileDraft, opponentEntities: e.target.value })} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>第三人</div>
                        <input className="input-token" value={profileDraft.thirdPartyEntities} onChange={(e) => setProfileDraft({ ...profileDraft, thirdPartyEntities: e.target.value })} />
                      </div>

                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>涉案专利名称</div>
                        <input className="input-token" value={profileDraft.patentTitle} onChange={(e) => setProfileDraft({ ...profileDraft, patentTitle: e.target.value })} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>被控侵权产品 / 靶点</div>
                        <input className="input-token" value={profileDraft.accusedProduct} onChange={(e) => setProfileDraft({ ...profileDraft, accusedProduct: e.target.value })} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>主办律师</div>
                        <input className="input-token" value={ownersEdit} onChange={(e) => setOwnersEdit(e.target.value)} />
                      </div>

                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>承办法官 / 主审员</div>
                        <input className="input-token" value={profileDraft.presidingJudge} onChange={(e) => setProfileDraft({ ...profileDraft, presidingJudge: e.target.value })} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>书记员</div>
                        <input className="input-token" value={profileDraft.clerkName} onChange={(e) => setProfileDraft({ ...profileDraft, clerkName: e.target.value })} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>庭室 / 审查员电话</div>
                        <input className="input-token font-mono-code" value={profileDraft.clerkContact} onChange={(e) => setProfileDraft({ ...profileDraft, clerkContact: e.target.value })} />
                      </div>

                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>立案日</div>
                        <input type="date" className="input-token" value={profileDraft.filingDate} onChange={(e) => setProfileDraft({ ...profileDraft, filingDate: e.target.value })} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>法定审限 / 结案监控日</div>
                        <input type="date" className="input-token" value={profileDraft.statutoryTrialLimitDate} onChange={(e) => setProfileDraft({ ...profileDraft, statutoryTrialLimitDate: e.target.value })} />
                      </div>
                      <div>
                        <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>当事人简记 (Pepin同步字段)</div>
                        <input className="input-token" value={partiesEdit} onChange={(e) => setPartiesEdit(e.target.value)} />
                      </div>
                    </div>

                    <div style={{ display: "flex", gap: 16, flexWrap: "wrap", fontSize: 12, paddingTop: 4 }}>
                      <label style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
                        <input
                          type="checkbox"
                          checked={profileDraft.hasForeignNoDomicile}
                          onChange={(e) =>
                            setProfileDraft({
                              ...profileDraft,
                              hasForeignNoDomicile: e.target.checked,
                              isForeignRelated: e.target.checked || profileDraft.isForeignRelated,
                            })
                          }
                        />
                        在境内无住所涉外当事人（适用 30 日答辩/上诉期）
                      </label>
                      <label style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
                        <input
                          type="checkbox"
                          checked={profileDraft.isForeignRelated}
                          onChange={(e) => setProfileDraft({ ...profileDraft, isForeignRelated: e.target.checked })}
                        />
                        涉外案件（公证认证手续跟踪）
                      </label>
                    </div>
                  </div>

                  {/* External Contacts */}
                  <div className="ui-panel-subtle" style={{ padding: 14 }}>
                    <div style={{ fontSize: 13, fontWeight: 700, display: "flex", alignItems: "center", gap: 6, marginBottom: 8 }}>
                      <Users size={14} style={{ color: "var(--c-primary)" }} /> 对接联系人（{detail.contacts.length} 位）
                    </div>
                    {detail.contacts.length === 0 ? (
                      <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>暂无外部对接人记录</div>
                    ) : (
                      <div className="ui-hairline-list">
                        {detail.contacts.map((ct) => (
                          <div key={ct.id} className="ui-hairline-row" style={{ fontSize: 12.5 }}>
                            <strong>{ct.name}</strong> · {ct.organization} · {ct.role} · {ct.contactInfo}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
              )}
            </div>
          </>
        )}
      </div>
      </div>
      )}

      <WorkflowStudioModal
        open={workflowStudioOpen}
        matters={matters}
        defaultMatterCode={detail?.matter.matterCode || selectedCode}
        defaultTemplateCode={selectedWfCode || undefined}
        defaultAnchorDate={wfAnchorDate || undefined}
        onClose={() => setWorkflowStudioOpen(false)}
        onMutated={() => {
          onMutated();
          if (detail?.matter.matterCode) {
            void loadDetail(detail.matter.matterCode);
          }
        }}
        onTriggerSeal={onTriggerSeal}
      />
    </div>
  );
};
