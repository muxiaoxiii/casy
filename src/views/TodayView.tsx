import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUpRight,
  BookOpenText,
  CalendarClock,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  ClipboardList,
  Copy,
  DownloadCloud,
  Edit3,
  FileText,
  FlaskConical,
  FolderOpenDot,
  ListPlus,
  Mail,
  Moon,
  Pause,
  Pin,
  PinOff,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Sparkles,
  Square,
  Sunrise,
  Timer,
  Trash2,
  X,
} from "lucide-react";
import { AiPreviewFillCard } from "../components/AiPreviewFillCard";
import { OmniComposer } from "../components/OmniComposer";
import type { TaskCreatePreset } from "../components/TaskCreateModal";
import {
  CustomSelect,
  DeadlineChip,
  EffortFootprint,
  NodeNatureBadge,
} from "../components/ui/Primitives";
import { buildFallbackJournalDraftPreview } from "../lib/aiPreviewFallback";
import { COMPANION_HIT_ATTRS, shouldAutoCollapseCompanionPool } from "../lib/companionPool";
import { beginPointerDrag } from "../lib/dragState";
import { api, localTodayYmd } from "../lib/ipc";
import { isImeComposing } from "../lib/keyboard";
import {
  addCalendarDays,
  formatShortCaseName,
  formatSmartNodeDate,
  getWeekdayCn,
  isNodeClosed,
  isWaitingOfficial,
  isWbsL1,
} from "../lib/nodeSemantics";
import { groupParallelNodes, type ParallelNodeGroup } from "../lib/parallelNodes";
import { playCheckChime } from "../lib/sound";
import { useWheelZoom } from "../lib/useWheelZoom";
import { useViewMemory } from "../lib/viewMemory";
import type {
  DashboardData,
  DossierEntry,
  DossierSummary,
  JournalDraftAiInput,
  JournalDraftAiPreview,
  Matter,
  MatterDetailTab,
  MatterProcedureBundle,
  NodeItem,
  NodeOptimisticPatch,
  ProcessEvent,
  QuickTodo,
  TodayRhythm,
} from "../lib/types";

export interface ReportsOpenPreset {
  tab?: "pro" | "keepsake";
  personalKind?: "morning" | "evening" | "todo" | "weekly";
  preselectedMatterCodes?: string[];
  preselectedNodeCodes?: string[];
}

interface Props {
  data: DashboardData | null;
  rhythm: TodayRhythm | null;
  matters: Matter[];
  nodes: NodeItem[];
  events?: ProcessEvent[];
  dossierEntries: DossierEntry[];
  dossierSummary?: DossierSummary | null;
  procedureBundles?: Record<string, MatterProcedureBundle>;
  bootError?: string | null;
  sandboxMode?: boolean;
  seedingDemo?: boolean;
  onSeedDemoData?: () => void;
  onRefresh: () => void;
  onMutated: () => void;
  onUpdateNodeOptimistic?: (nodeCode: string, patch: NodeOptimisticPatch) => Promise<NodeItem | void>;
  onOpenMatter: (matterCode: string, initialTab?: MatterDetailTab) => void;
  onJumpToDossier: (matterCode: string) => void;
  onInspectNode: (nodeCode: string) => void;
  onCompleteNode: (node: NodeItem, note?: string) => void;
  onOpenQuickCapture: (matterCode?: string) => void;
  onOpenCaseIntake?: (seedText?: string) => void;
  onOpenTaskCreate: (preset?: TaskCreatePreset) => void;
  onOpenEventModal?: (opts?: {
    event?: ProcessEvent | null;
    matterCode?: string;
    eventDate?: string;
    rawText?: string;
  }) => void;
  onOpenReports: (preset: ReportsOpenPreset) => void;
  onOpenPocket: (paths?: string[], matterCode?: string, note?: string) => void;
  onPullFromFeishu?: () => void;
  onSubmittedCourtSms: (rawSms: string) => Promise<void>;
  onAskAi: (prompt: string, matterCode?: string) => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
}

type TodayHorizon = "today" | "3d" | "7d";
const HORIZON_LEVELS: readonly TodayHorizon[] = ["today", "3d", "7d"];
const HORIZON_META: Array<{ id: TodayHorizon; label: string }> = [
  { id: "today", label: "今日" },
  { id: "3d", label: "近3日" },
  { id: "7d", label: "近7日" },
];

function getWorkbenchSummaryLine(horizon: TodayHorizon): string {
  const hr = new Date().getHours();
  const baseLabel = hr >= 18 ? "晚间工作台" : "今日待办";
  const horizonText =
    horizon === "today" ? "聚焦今日到期与逾期事项" : horizon === "3d" ? "查看未来 3 日排期与待办" : "查看未来 7 日排期与待办";
  return `${baseLabel} · ${horizonText}`;
}

const ALL_STATUS_OPTIONS = [
  "未开始",
  "进行中",
  "待召开",
  "待核验",
  "待通知",
  "待客户确认",
  "已完成",
  "已取消",
] as const;

const JOURNAL_MOODS = ["从容", "高压冲刺", "稳步推进", "晚间复盘"] as const;
const FOCUS_TIMER_STORAGE_KEY = "casy.today.focusTimer.v1";

interface PersistedFocusTimer {
  dateYmd: string;
  durationMin: number;
  targetCode: string;
  running: boolean;
  endAtMs: number | null;
  pausedLeft: number;
}

function loadPersistedFocusTimer(todayYmd: string): PersistedFocusTimer | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.sessionStorage.getItem(FOCUS_TIMER_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<PersistedFocusTimer>;
    if (!parsed || parsed.dateYmd !== todayYmd) return null;
    const durationMin =
      typeof parsed.durationMin === "number" && [15, 25, 45].includes(parsed.durationMin)
        ? parsed.durationMin
        : 25;
    const targetCode = typeof parsed.targetCode === "string" ? parsed.targetCode : "";
    const running = Boolean(parsed.running);
    const endAtMs = typeof parsed.endAtMs === "number" ? parsed.endAtMs : null;
    const pausedLeft =
      typeof parsed.pausedLeft === "number" && parsed.pausedLeft >= 0
        ? parsed.pausedLeft
        : durationMin * 60;
    return {
      dateYmd: todayYmd,
      durationMin,
      targetCode,
      running,
      endAtMs,
      pausedLeft,
    };
  } catch {
    return null;
  }
}

export const TodayView: React.FC<Props> = ({
  data,
  rhythm,
  matters,
  nodes,
  events,
  bootError,
  sandboxMode,
  seedingDemo,
  onSeedDemoData,
  onRefresh,
  onMutated,
  onUpdateNodeOptimistic,
  onOpenMatter,
  onJumpToDossier,
  onInspectNode,
  onCompleteNode,
  onOpenQuickCapture,
  onOpenCaseIntake,
  onOpenTaskCreate,
  onOpenEventModal,
  onOpenReports,
  onOpenPocket,
  onPullFromFeishu,
  onSubmittedCourtSms,
  onAskAi,
  onTriggerSeal,
}) => {
  const today = data?.today || rhythm?.dateYmd || localTodayYmd();
  const tomorrow = useMemo(() => addCalendarDays(today, 1), [today]);
  const isMorningDefault = new Date().getHours() < 14;
  const todayContainerRef = useRef<HTMLDivElement | null>(null);

  const [horizon, setHorizon] = useViewMemory<TodayHorizon>("today.horizon", "today");
  const [mergeParallel, setMergeParallel] = useViewMemory<boolean>("today.mergeParallel", true);
  useWheelZoom<TodayHorizon>({
    containerRef: todayContainerRef,
    levels: HORIZON_LEVELS,
    current: horizon,
    onChange: setHorizon,
  });

  const [focusScope, setFocusScope] = useState<"all" | "urgent_now" | "near7" | "client">("all");
  const [searchText, setSearchText] = useState("");
  const [showAllCasesDrawer, setShowAllCasesDrawer] = useState(false);

  // Self-fetch events when App does not pass `events` prop
  const [fallbackEvents, setFallbackEvents] = useState<ProcessEvent[]>(
    () => data?.recentEvents ?? []
  );
  useEffect(() => {
    if (events !== undefined) return;
    let active = true;
    api
      .listEvents(undefined, 120)
      .then((res) => {
        if (active) setFallbackEvents(res);
      })
      .catch(() => {
        if (active && data?.recentEvents) setFallbackEvents(data.recentEvents);
      });
    return () => {
      active = false;
    };
  }, [events, nodes, data?.recentEvents]);

  const effectiveEvents = events ?? fallbackEvents;

  // Companion pool collapse + pointer drag onto Top-3 slots
  const [manualCompanionOpen, setManualCompanionOpen] = useState<boolean | null>(null);
  const [top3Drag, setTop3Drag] = useState<{
    kind: "node" | "todo";
    label: string;
    x: number;
    y: number;
    hoverSlot: string | null;
  } | null>(null);
  const [promotingEventId, setPromotingEventId] = useState<number | null>(null);

  // Morning / Evening AI draft preview state
  const [journalDraftPreview, setJournalDraftPreview] = useState<JournalDraftAiPreview | null>(null);
  const [journalDraftLoading, setJournalDraftLoading] = useState(false);

  // Top-3 Daily Focus & Pomodoro Timer state (persisted across view switches)
  const [localRhythm, setLocalRhythm] = useState<TodayRhythm | null>(rhythm);
  const initialFocusTimer = useMemo(() => loadPersistedFocusTimer(today), [today]);
  const [focusDurationMin, setFocusDurationMin] = useState<number>(
    initialFocusTimer?.durationMin ?? 25
  );
  const [focusEndAtMs, setFocusEndAtMs] = useState<number | null>(
    initialFocusTimer?.running ? initialFocusTimer.endAtMs : null
  );
  const [focusSecondsLeft, setFocusSecondsLeft] = useState<number>(() => {
    if (initialFocusTimer?.running && initialFocusTimer.endAtMs) {
      return Math.max(0, Math.ceil((initialFocusTimer.endAtMs - Date.now()) / 1000));
    }
    return initialFocusTimer?.pausedLeft ?? 25 * 60;
  });
  const [focusRunning, setFocusRunning] = useState<boolean>(
    Boolean(initialFocusTimer?.running && initialFocusTimer.endAtMs)
  );
  const [focusTargetCode, setFocusTargetCode] = useState<string>(
    initialFocusTimer?.targetCode ?? ""
  );
  const [recordingFocus, setRecordingFocus] = useState<boolean>(false);
  const [recommendingTop3, setRecommendingTop3] = useState<boolean>(false);
  const completionFiredRef = React.useRef<boolean>(false);

  // Quick Todos state
  const [todoInput, setTodoInput] = useState("");
  const [todoMatterCode, setTodoMatterCode] = useState("");
  const [todoDueDate, setTodoDueDate] = useState(today);
  const prevTodayRef = React.useRef(today);
  const [todoFilter, setTodoFilter] = useState<"open" | "all" | "done">("open");
  const [todos, setTodos] = useState<QuickTodo[]>(rhythm?.quickTodos ?? []);
  const [addingTodo, setAddingTodo] = useState(false);
  const [editingTodoId, setEditingTodoId] = useState<number | null>(null);
  const [editTodoTitle, setEditTodoTitle] = useState("");
  const [editTodoMatterCode, setEditTodoMatterCode] = useState("");
  const [editTodoDueDate, setEditTodoDueDate] = useState("");
  const [savingTodoEdit, setSavingTodoEdit] = useState(false);

  // Morning / Evening briefing card state
  const [briefMode, setBriefMode] = useState<"morning" | "evening">(
    isMorningDefault ? "morning" : "evening"
  );
  const [morningNote, setMorningNote] = useState("");
  const [eveningNote, setEveningNote] = useState("");
  const [morningMood, setMorningMood] = useState<string>("从容");
  const [eveningMood, setEveningMood] = useState<string>("晚间复盘");
  const [savedMorningSnapshot, setSavedMorningSnapshot] = useState<{ text: string; mood: string }>({
    text: "",
    mood: "从容",
  });
  const [savedEveningSnapshot, setSavedEveningSnapshot] = useState<{ text: string; mood: string }>({
    text: "",
    mood: "晚间复盘",
  });
  const [savingNote, setSavingNote] = useState(false);

  useEffect(() => {
    setLocalRhythm(rhythm);
  }, [rhythm]);

  useEffect(() => {
    if (prevTodayRef.current !== today) {
      if (!todoDueDate || todoDueDate === prevTodayRef.current) {
        setTodoDueDate(today);
      }
      prevTodayRef.current = today;
    }
  }, [today, todoDueDate]);

  const refreshRhythm = useCallback(async () => {
    try {
      const fresh = await api.getTodayRhythm(today);
      setLocalRhythm(fresh);
      return fresh;
    } catch {
      return null;
    }
  }, [today]);

  useEffect(() => {
    void refreshRhythm();
  }, [refreshRhythm]);

  const loadTodos = useCallback(() => {
    api
      .quickTodoList(true)
      .then(setTodos)
      .catch(() => {
        if (rhythm?.quickTodos) setTodos(rhythm.quickTodos);
      });
  }, [rhythm?.quickTodos]);

  useEffect(() => {
    loadTodos();
  }, [loadTodos, nodes]);

  useEffect(() => {
    let active = true;
    api
      .loadJournalNote("morning", today)
      .then((n) => {
        if (!active) return;
        const text = n?.noteText ?? "";
        const mood = n?.mood || "从容";
        setMorningNote(text);
        setMorningMood(mood);
        setSavedMorningSnapshot({ text, mood });
      })
      .catch(() => {
        if (!active) return;
        setMorningNote("");
        setMorningMood("从容");
        setSavedMorningSnapshot({ text: "", mood: "从容" });
      });
    api
      .loadJournalNote("evening", today)
      .then((n) => {
        if (!active) return;
        const text = n?.noteText ?? "";
        const mood = n?.mood || "晚间复盘";
        setEveningNote(text);
        setEveningMood(mood);
        setSavedEveningSnapshot({ text, mood });
      })
      .catch(() => {
        if (!active) return;
        setEveningNote("");
        setEveningMood("晚间复盘");
        setSavedEveningSnapshot({ text: "", mood: "晚间复盘" });
      });
    return () => {
      active = false;
    };
  }, [today]);

  const matterByCode = useMemo(() => {
    const map = new Map<string, Matter>();
    for (const m of matters) map.set(m.matterCode, m);
    return map;
  }, [matters]);

  const openActionNodes = useMemo(() => {
    return nodes
      .filter((n) => !isNodeClosed(n.status) && !isWbsL1(n))
      .slice()
      .sort((a, b) => {
        const wa = isWaitingOfficial(a) ? 1 : 0;
        const wb = isWaitingOfficial(b) ? 1 : 0;
        if (wa !== wb) return wa - wb;
        const da = a.dueDate || "9999-99-99";
        const db = b.dueDate || "9999-99-99";
        if (da !== db) return da.localeCompare(db);
        return a.sortOrder - b.sortOrder;
      });
  }, [nodes]);

  const overdueOrTodayNodes = useMemo(
    () =>
      openActionNodes.filter(
        (n) => !isWaitingOfficial(n) && n.dueDate && (n.isOverdue || (n.daysRemaining ?? 99) <= 0)
      ),
    [openActionNodes]
  );

  const near7dNodes = useMemo(
    () =>
      openActionNodes.filter(
        (n) =>
          !isWaitingOfficial(n) &&
          n.dueDate &&
          (n.daysRemaining ?? 99) <= 7
      ),
    [openActionNodes]
  );

  const clientGateNodes = useMemo(
    () =>
      openActionNodes.filter(
        (n) =>
          n.status === "待客户确认" ||
          n.nodeKind === "待客户决策" ||
          n.nodeKind === "待澄清事项"
      ),
    [openActionNodes]
  );

  const horizonMaxDays = horizon === "today" ? 0 : horizon === "3d" ? 3 : 7;

  const visibleStreamNodes = useMemo(() => {
    const q = searchText.trim().toLowerCase();
    return openActionNodes.filter((n) => {
      if (focusScope === "urgent_now") {
        if (isWaitingOfficial(n) || !n.dueDate || (n.daysRemaining ?? 99) > 3) return false;
      } else if (focusScope === "near7") {
        if (isWaitingOfficial(n) || !n.dueDate || (n.daysRemaining ?? 99) > 7) return false;
      } else if (focusScope === "client") {
        if (
          n.status !== "待客户确认" &&
          n.nodeKind !== "待客户决策" &&
          n.nodeKind !== "待澄清事项"
        ) {
          return false;
        }
      } else {
        // Default "all" scope obeys active horizon (今日 / 近3日 / 近7日)
        const isClientGate =
          n.status === "待客户确认" ||
          n.nodeKind === "待客户决策" ||
          n.nodeKind === "待澄清事项";
        if (horizon === "today") {
          const dueTodayOrOverdue = !isWaitingOfficial(n) && Boolean(n.dueDate) && (n.isOverdue || (n.daysRemaining ?? 99) <= 0);
          if (!dueTodayOrOverdue) return false;
        } else if (horizon === "3d") {
          const within3d = !isWaitingOfficial(n) && Boolean(n.dueDate) && (n.isOverdue || (n.daysRemaining ?? 99) <= 3);
          if (!within3d) return false;
        } else {
          const within7d = !isWaitingOfficial(n) && Boolean(n.dueDate) && (n.isOverdue || (n.daysRemaining ?? 99) <= 7);
          if (!within7d && !isClientGate) return false;
        }
      }
      if (!q) return true;
      const m = matterByCode.get(n.matterCode);
      const hay = `${n.title} ${n.matterCode} ${n.clientGroup} ${m?.title ?? ""} ${n.nextAction}`.toLowerCase();
      return hay.includes(q);
    });
  }, [openActionNodes, focusScope, horizon, searchText, matterByCode]);

  const spotlightNode = visibleStreamNodes[0] ?? openActionNodes[0] ?? null;

  const urgent3dGroup = useMemo(
    () =>
      visibleStreamNodes.filter(
        (n) =>
          n.nodeCode !== spotlightNode?.nodeCode &&
          !isWaitingOfficial(n) &&
          Boolean(n.dueDate) &&
          (n.daysRemaining ?? 99) <= Math.min(3, horizonMaxDays === 0 ? 0 : 3)
      ),
    [visibleStreamNodes, spotlightNode?.nodeCode, horizonMaxDays]
  );

  const near14dGroup = useMemo(
    () =>
      visibleStreamNodes.filter(
        (n) =>
          n.nodeCode !== spotlightNode?.nodeCode &&
          !isWaitingOfficial(n) &&
          Boolean(n.dueDate) &&
          (n.daysRemaining ?? 99) > 3 &&
          (n.daysRemaining ?? 99) <= (focusScope === "all" ? horizonMaxDays : 14)
      ),
    [visibleStreamNodes, spotlightNode?.nodeCode, focusScope, horizonMaxDays]
  );

  const clientFollowGroup = useMemo(
    () =>
      visibleStreamNodes.filter(
        (n) =>
          n.nodeCode !== spotlightNode?.nodeCode &&
          !urgent3dGroup.some((u) => u.nodeCode === n.nodeCode) &&
          !near14dGroup.some((u) => u.nodeCode === n.nodeCode) &&
          (n.status === "待客户确认" || n.nodeKind === "待客户决策" || n.nodeKind === "待澄清事项")
      ),
    [visibleStreamNodes, spotlightNode?.nodeCode, urgent3dGroup, near14dGroup]
  );

  const horizonEvents = useMemo(() => {
    const startYmd =
      horizon === "today"
        ? today
        : horizon === "3d"
        ? addCalendarDays(today, -2)
        : addCalendarDays(today, -6);
    const q = searchText.trim().toLowerCase();
    return effectiveEvents
      .filter((ev) => {
        if (!ev.eventDate) return false;
        if (horizon === "today" ? ev.eventDate !== today : ev.eventDate < startYmd) return false;
        if (!q) return true;
        const m = matterByCode.get(ev.matterCode);
        const hay = `${ev.title} ${ev.category} ${ev.matterCode} ${m?.title ?? ""} ${ev.detail}`.toLowerCase();
        return hay.includes(q);
      })
      .slice()
      .sort((a, b) => b.eventDate.localeCompare(a.eventDate) || b.id - a.id);
  }, [effectiveEvents, horizon, today, searchText, matterByCode]);

  const todayEvents = useMemo(
    () =>
      effectiveEvents
        .filter((ev) => ev.eventDate === today)
        .slice()
        .sort((a, b) => b.id - a.id),
    [effectiveEvents, today]
  );

  const openTodos = useMemo(() => todos.filter((t) => !t.done), [todos]);
  const doneTodayTodos = useMemo(
    () => todos.filter((t) => t.done && t.completedAt.startsWith(today)),
    [todos, today]
  );
  const filteredTodos = useMemo(() => {
    if (todoFilter === "open") return openTodos;
    if (todoFilter === "done") return todos.filter((t) => t.done);
    return todos;
  }, [todos, openTodos, todoFilter]);

  const nodesDoneToday = useMemo(
    () =>
      nodes.filter(
        (n) =>
          isNodeClosed(n.status) &&
          (n.updatedAt.startsWith(today) || n.finalSubmitNote.includes(today.slice(5)))
      ),
    [nodes, today]
  );

  const tomorrowNodes = useMemo(
    () =>
      openActionNodes.filter(
        (n) => n.dueDate && (n.dueDate === tomorrow || ((n.daysRemaining ?? 99) >= 1 && (n.daysRemaining ?? 99) <= 3))
      ),
    [openActionNodes, tomorrow]
  );

  const pinnedNodeCodes = useMemo(
    () => localRhythm?.pinnedNodeCodes ?? [],
    [localRhythm?.pinnedNodeCodes]
  );
  const pinnedNodeSet = useMemo(() => new Set(pinnedNodeCodes), [pinnedNodeCodes]);

  const nodeByCode = useMemo(() => {
    const map = new Map<string, NodeItem>();
    for (const n of nodes) map.set(n.nodeCode, n);
    return map;
  }, [nodes]);

  const pinnedNodes = useMemo(
    () =>
      pinnedNodeCodes
        .map((code) => nodeByCode.get(code))
        .filter((n): n is NodeItem => Boolean(n)),
    [pinnedNodeCodes, nodeByCode]
  );

  const companionBacklogNodes = useMemo(
    () =>
      openActionNodes
        .filter((n) => !pinnedNodeSet.has(n.nodeCode))
        .slice(0, 12),
    [openActionNodes, pinnedNodeSet]
  );

  const companionCollapsed = shouldAutoCollapseCompanionPool(
    pinnedNodes.length + visibleStreamNodes.length,
    manualCompanionOpen
  );

  // Keep focusTargetCode synced with available pinned / spotlight node if unset
  useEffect(() => {
    if (focusTargetCode && !nodeByCode.has(focusTargetCode)) {
      setFocusTargetCode("");
    }
  }, [focusTargetCode, nodeByCode]);

  const logFocusMinutes = useCallback(
    async (minutesToLog: number, customTargetCode?: string) => {
      if (minutesToLog <= 0 || recordingFocus) return;
      setRecordingFocus(true);
      const targetCode = customTargetCode ?? focusTargetCode;
      const targetNode = targetCode ? nodeByCode.get(targetCode) : undefined;
      try {
        await api.recordFocusSession({
          matterCode: targetNode?.matterCode || "",
          nodeCode: targetNode?.nodeCode || "",
          title: targetNode ? targetNode.title : "案卷研判与文书推进",
          minutes: minutesToLog,
          dateYmd: today,
        });
        await refreshRhythm();
        onMutated();
        onTriggerSeal(
          `已记入 ${minutesToLog} 分钟专注`,
          targetNode ? `${targetNode.nodeCode} · ${targetNode.title}` : "已同步至 28 天专注足迹",
          "gold"
        );
      } catch (e) {
        onTriggerSeal("记录专注时长失败", String(e), "oxblood");
      } finally {
        setRecordingFocus(false);
      }
    },
    [focusTargetCode, nodeByCode, onMutated, onTriggerSeal, recordingFocus, refreshRhythm, today]
  );

  // Persist Pomodoro timer state across tab/view switches
  useEffect(() => {
    try {
      const payload: PersistedFocusTimer = {
        dateYmd: today,
        durationMin: focusDurationMin,
        targetCode: focusTargetCode,
        running: focusRunning,
        endAtMs: focusEndAtMs,
        pausedLeft: focusSecondsLeft,
      };
      window.sessionStorage.setItem(FOCUS_TIMER_STORAGE_KEY, JSON.stringify(payload));
    } catch {
      // ignore storage failures
    }
  }, [today, focusDurationMin, focusTargetCode, focusRunning, focusEndAtMs, focusSecondsLeft]);

  useEffect(() => {
    if (!focusRunning || focusEndAtMs === null) return;
    const tick = () => {
      const left = Math.max(0, Math.ceil((focusEndAtMs - Date.now()) / 1000));
      setFocusSecondsLeft(left);
    };
    tick();
    const timer = window.setInterval(tick, 500);
    return () => window.clearInterval(timer);
  }, [focusRunning, focusEndAtMs]);

  useEffect(() => {
    if (!focusRunning || focusSecondsLeft > 0) return;
    if (completionFiredRef.current) return;
    completionFiredRef.current = true;
    setFocusRunning(false);
    setFocusEndAtMs(null);
    setFocusSecondsLeft(focusDurationMin * 60);
    playCheckChime();
    void logFocusMinutes(focusDurationMin);
  }, [focusRunning, focusSecondsLeft, focusDurationMin, logFocusMinutes]);

  const handleToggleFocusRunning = () => {
    if (focusRunning) {
      const left = focusEndAtMs
        ? Math.max(1, Math.ceil((focusEndAtMs - Date.now()) / 1000))
        : focusSecondsLeft;
      setFocusRunning(false);
      setFocusEndAtMs(null);
      setFocusSecondsLeft(left);
    } else {
      completionFiredRef.current = false;
      const secs = focusSecondsLeft > 0 ? focusSecondsLeft : focusDurationMin * 60;
      setFocusSecondsLeft(secs);
      setFocusEndAtMs(Date.now() + secs * 1000);
      setFocusRunning(true);
    }
  };

  const handleResetFocusTimer = () => {
    completionFiredRef.current = false;
    setFocusRunning(false);
    setFocusEndAtMs(null);
    setFocusSecondsLeft(focusDurationMin * 60);
  };

  const handleSelectFocusDuration = (mins: number) => {
    completionFiredRef.current = false;
    setFocusRunning(false);
    setFocusEndAtMs(null);
    setFocusDurationMin(mins);
    setFocusSecondsLeft(mins * 60);
  };

  const handleTogglePin = async (nodeCode: string) => {
    try {
      const nextPins = await api.toggleDailyPin(nodeCode, today);
      setLocalRhythm((prev) =>
        prev
          ? { ...prev, pinnedNodeCodes: nextPins }
          : {
              dateYmd: today,
              pinnedNodeCodes: nextPins,
              focusMinutesToday: 0,
              focusSessionsToday: [],
              journal: null,
              footprint28d: [],
              quickTodos: todos,
            }
      );
      const pinnedNow = nextPins.includes(nodeCode);
      onTriggerSeal(
        pinnedNow ? "已钉选至今日 Top-3 聚焦" : "已从今日 Top-3 取消钉选",
        nodeCode,
        "gold"
      );
      await refreshRhythm();
      onMutated();
    } catch (e) {
      onTriggerSeal("今日聚焦钉选调整失败", String(e), "oxblood");
    }
  };

  const handleAutoRecommendTop3 = async () => {
    if (recommendingTop3) return;
    setRecommendingTop3(true);
    try {
      const updated = await api.autoRecommendTop3(today);
      setLocalRhythm(updated);
      onTriggerSeal(
        "已自动精选今日 Top-3 聚焦",
        `共钉选 ${updated.pinnedNodeCodes.length} 项高优推进节点`,
        "gold"
      );
      onMutated();
    } catch (e) {
      onTriggerSeal("自动精选 Top-3 失败", String(e), "oxblood");
    } finally {
      setRecommendingTop3(false);
    }
  };

  const handleQuickStatus = async (node: NodeItem, status: string) => {
    if (status === node.status) return;
    if (status === "已完成") {
      onCompleteNode(node, `${today} 工作台标记完成`);
      return;
    }
    const prevStatus = node.status;
    try {
      if (onUpdateNodeOptimistic) {
        await onUpdateNodeOptimistic(node.nodeCode, { status });
      } else {
        await api.updateNode(node.nodeCode, { status });
        onMutated();
      }
      onTriggerSeal(`状态已切换为「${status}」`, node.title, "gold", {
        label: "撤回状态",
        onUndo: async () => {
          try {
            if (onUpdateNodeOptimistic) {
              await onUpdateNodeOptimistic(node.nodeCode, { status: prevStatus });
            } else {
              await api.updateNode(node.nodeCode, { status: prevStatus });
              onMutated();
            }
          } catch (err) {
            onTriggerSeal("撤回状态失败", String(err), "oxblood");
          }
        },
      });
    } catch (e) {
      onTriggerSeal("状态切换失败", String(e), "oxblood");
    }
  };

  const pinNodeToTop3Slot = async (nodeCode: string, title: string, targetSlot: string) => {
    if (pinnedNodeSet.has(nodeCode)) {
      onTriggerSeal("已在今日 Top-3 聚焦中", title, "gold");
      return;
    }
    const slotIdx = Number(targetSlot);
    const openPinned = pinnedNodes.filter((p) => !isNodeClosed(p.status));
    try {
      if (openPinned.length >= 3) {
        const slotNode = Number.isInteger(slotIdx) ? pinnedNodes[slotIdx] : undefined;
        if (slotNode && !isNodeClosed(slotNode.status)) {
          await api.toggleDailyPin(slotNode.nodeCode, today);
        } else {
          onTriggerSeal("Top-3 聚焦已满 3 项", "请先右键移出某项，或直接拖到需替换的槽位上", "oxblood");
          return;
        }
      }
      await api.toggleDailyPin(nodeCode, today);
      await refreshRhythm();
      onMutated();
      onTriggerSeal("已钉选至今日 Top-3 聚焦", title, "gold");
    } catch (e) {
      onTriggerSeal("钉选至 Top-3 失败", String(e), "oxblood");
    }
  };

  const promoteTodoToTop3Slot = async (todo: QuickTodo, targetSlot: string) => {
    const targetMatterCode = todo.matterCode || matters[0]?.matterCode || "";
    if (!targetMatterCode) {
      onTriggerSeal("请先关联案件", "新建或关联案件后再将待办升格至 Top-3", "oxblood");
      return;
    }
    const slotIdx = Number(targetSlot);
    const openPinned = pinnedNodes.filter((p) => !isNodeClosed(p.status));
    try {
      if (openPinned.length >= 3) {
        const slotNode = Number.isInteger(slotIdx) ? pinnedNodes[slotIdx] : undefined;
        if (slotNode && !isNodeClosed(slotNode.status)) {
          await api.toggleDailyPin(slotNode.nodeCode, today);
        } else {
          onTriggerSeal("Top-3 聚焦已满 3 项", "请先右键移出某项，或直接拖到需替换的槽位上", "oxblood");
          return;
        }
      }
      const created = await api.createNode({
        matterCode: targetMatterCode,
        title: todo.title,
        nodeKind: "内部任务",
        dateCertainty: "内部目标",
        dueDate: todo.dueDate || today,
        status: "进行中",
      });
      await api.toggleDailyPin(created.nodeCode, today);
      const updatedTodo = await api.quickTodoToggle(todo.id, true);
      setTodos((prev) => prev.map((t) => (t.id === updatedTodo.id ? updatedTodo : t)));
      playCheckChime();
      await refreshRhythm();
      onMutated();
      onTriggerSeal("已升格为节点并钉入 Top-3", created.title, "gold");
    } catch (e) {
      onTriggerSeal("待办升格失败", String(e), "oxblood");
    }
  };

  const startNodeTop3Drag = (ev: React.PointerEvent, n: NodeItem, onSingleClick?: () => void) => {
    if (ev.button !== 0) return;
    if ((ev.target as HTMLElement).closest("button, input, textarea, [role='combobox']")) return;
    beginPointerDrag({
      startX: ev.clientX,
      startY: ev.clientY,
      hitAttr: COMPANION_HIT_ATTRS.todaySlot,
      onMove: (x, y, hoverSlot) => {
        setTop3Drag({ kind: "node", label: n.title, x, y, hoverSlot });
      },
      onCancel: () => setTop3Drag(null),
      onClick: onSingleClick,
      onDrop: (targetSlot) => {
        setTop3Drag(null);
        if (!targetSlot) return;
        void pinNodeToTop3Slot(n.nodeCode, n.title, targetSlot);
      },
    });
  };

  const startTodoTop3Drag = (ev: React.PointerEvent, todo: QuickTodo) => {
    if (ev.button !== 0 || todo.done) return;
    if ((ev.target as HTMLElement).closest("button, input, textarea, [role='combobox']")) return;
    beginPointerDrag({
      startX: ev.clientX,
      startY: ev.clientY,
      hitAttr: COMPANION_HIT_ATTRS.todaySlot,
      onMove: (x, y, hoverSlot) => {
        setTop3Drag({ kind: "todo", label: todo.title, x, y, hoverSlot });
      },
      onCancel: () => setTop3Drag(null),
      onDrop: (targetSlot) => {
        setTop3Drag(null);
        if (!targetSlot) return;
        void promoteTodoToTop3Slot(todo, targetSlot);
      },
    });
  };

  const handlePromoteEvent = async (ev: ProcessEvent) => {
    if (promotingEventId === ev.id) return;
    setPromotingEventId(ev.id);
    try {
      const created = await api.promoteEventToNode(ev.id, today);
      onMutated();
      onTriggerSeal("已将过程记录转为正式节点", `${created.nodeCode} · ${created.title}`, "gold");
    } catch (e) {
      onTriggerSeal("转为正式节点失败", String(e), "oxblood");
    } finally {
      setPromotingEventId(null);
    }
  };

  const handleGenerateJournalDraft = async (kind: "morning" | "evening") => {
    if (journalDraftLoading) return;
    setJournalDraftLoading(true);
    const completedTitles = [
      ...nodesDoneToday.map((n) => `${n.matterCode} ${n.title}`),
      ...doneTodayTodos.map((t) => t.title),
    ];
    const eventTitles = todayEvents.map(
      (ev) => `${ev.matterCode} [${ev.category}] ${ev.title}`
    );
    const pendingSet = new Set<string>();
    const pendingTitles: string[] = [];
    for (const p of pinnedNodes.filter((n) => !isNodeClosed(n.status))) {
      const line = `${p.matterCode} ${p.title}${p.dueDate ? `（${p.dueDate}）` : ""}`;
      if (!pendingSet.has(line)) {
        pendingSet.add(line);
        pendingTitles.push(line);
      }
    }
    for (const n of openActionNodes.slice(0, 6)) {
      const line = `${n.matterCode} ${n.title}${n.dueDate ? `（${n.dueDate}）` : ""}`;
      if (!pendingSet.has(line)) {
        pendingSet.add(line);
        pendingTitles.push(line);
      }
    }
    for (const t of openTodos.slice(0, 5)) {
      const line = t.matterCode ? `${t.matterCode} ${t.title}` : t.title;
      if (!pendingSet.has(line)) {
        pendingSet.add(line);
        pendingTitles.push(line);
      }
    }
    const shortNote = (kind === "morning" ? morningNote : eveningNote).trim() || undefined;
    const input: JournalDraftAiInput = {
      kind,
      date: today,
      completedTitles,
      eventTitles,
      pendingTitles,
      shortNote,
    };
    try {
      const pv = await api.enrichJournalDraftAi(input);
      setJournalDraftPreview(pv);
    } catch {
      setJournalDraftPreview(buildFallbackJournalDraftPreview(input));
    } finally {
      setJournalDraftLoading(false);
    }
  };

  const handleCopyJournalDraft = async (kind: "morning" | "evening") => {
    const text = (kind === "morning" ? morningNote : eveningNote).trim();
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      onTriggerSeal("已复制工作日志草稿", `${today} · ${kind === "morning" ? "晨间计划" : "晚间小结"}`, "gold");
    } catch (e) {
      onTriggerSeal("复制失败", String(e), "oxblood");
    }
  };

  const handleAddTodo = async () => {
    const clean = todoInput.trim();
    if (!clean || addingTodo) return;
    setAddingTodo(true);
    try {
      const created = await api.quickTodoCreate(clean, todoMatterCode || undefined, todoDueDate || undefined);
      setTodos((prev) => [created, ...prev]);
      setTodoInput("");
      playCheckChime();
    } catch (e) {
      onTriggerSeal("添加待办失败", String(e), "oxblood");
    } finally {
      setAddingTodo(false);
    }
  };

  const handleToggleTodo = async (todo: QuickTodo) => {
    try {
      const updated = await api.quickTodoToggle(todo.id, !todo.done);
      setTodos((prev) => prev.map((t) => (t.id === updated.id ? updated : t)));
      if (updated.done) playCheckChime();
    } catch (e) {
      onTriggerSeal("更新待办失败", String(e), "oxblood");
    }
  };

  const handleStartEditTodo = (todo: QuickTodo) => {
    setEditingTodoId(todo.id);
    setEditTodoTitle(todo.title);
    setEditTodoMatterCode(todo.matterCode || "");
    setEditTodoDueDate(todo.dueDate || "");
  };

  const handleSaveEditTodo = async () => {
    if (editingTodoId === null || !editTodoTitle.trim() || savingTodoEdit) return;
    setSavingTodoEdit(true);
    try {
      const updated = await api.quickTodoUpdate(editingTodoId, {
        title: editTodoTitle.trim(),
        matterCode: editTodoMatterCode,
        dueDate: editTodoDueDate,
      });
      setTodos((prev) => prev.map((t) => (t.id === updated.id ? updated : t)));
      setEditingTodoId(null);
      onTriggerSeal("轻量待办已更新", updated.title, "gold");
    } catch (e) {
      onTriggerSeal("保存待办修改失败", String(e), "oxblood");
    } finally {
      setSavingTodoEdit(false);
    }
  };

  const handleDeleteTodo = async (todo: QuickTodo) => {
    try {
      await api.quickTodoDelete(todo.id);
      setTodos((prev) => prev.filter((t) => t.id !== todo.id));
      onTriggerSeal("已删除轻量待办", todo.title, "oxblood", {
        label: "撤销删除",
        onUndo: async () => {
          try {
            const restored = await api.quickTodoCreate(
              todo.title,
              todo.matterCode || undefined,
              todo.dueDate || undefined
            );
            const finalItem = todo.done
              ? await api.quickTodoToggle(restored.id, true)
              : restored;
            setTodos((prev) => [finalItem, ...prev]);
          } catch (err) {
            onTriggerSeal("撤销删除待办失败", String(err), "oxblood");
          }
        },
      });
    } catch (e) {
      onTriggerSeal("删除待办失败", String(e), "oxblood");
    }
  };

  const isMorningDirty =
    morningNote !== savedMorningSnapshot.text || morningMood !== savedMorningSnapshot.mood;
  const isEveningDirty =
    eveningNote !== savedEveningSnapshot.text || eveningMood !== savedEveningSnapshot.mood;

  const handleSaveBriefNote = async (kind: "morning" | "evening") => {
    setSavingNote(true);
    try {
      const text = kind === "morning" ? morningNote : eveningNote;
      const mood = kind === "morning" ? morningMood : eveningMood;
      await api.saveJournalNote(kind, today, mood, text);
      if (kind === "morning") {
        setSavedMorningSnapshot({ text, mood });
      } else {
        setSavedEveningSnapshot({ text, mood });
      }
      onTriggerSeal(
        kind === "morning" ? "今日晨间计划已保存" : "今日晚间复盘已保存",
        `${today} · 状态「${mood}」· 已同步至工作汇报`,
        "gold"
      );
    } catch (e) {
      onTriggerSeal("保存工作日志失败", String(e), "oxblood");
    } finally {
      setSavingNote(false);
    }
  };

  const renderParallelGroupRow = (pg: ParallelNodeGroup) => {
    if (!pg.isMerged) return renderNodeRow(pg.primary);
    const n = pg.primary;
    const sd = formatSmartNodeDate(n);
    const isPinned = pinnedNodeSet.has(n.nodeCode);
    const handleCompleteAll = async () => {
      try {
        const codes = pg.items.map((x) => x.nodeCode);
        await api.completeNodes(codes, `${today} 并行案联合办结`);
        playCheckChime();
        onMutated();
        onTriggerSeal(
          `已完成并行案 ${codes.length} 项任务`,
          `${pg.matterCodes.join(" / ")} · ${n.title}`,
          "gold"
        );
      } catch (e) {
        onTriggerSeal("批量完成失败", String(e), "oxblood");
      }
    };
    return (
      <div
        key={pg.key}
        onPointerDown={(ev) => startNodeTop3Drag(ev, n)}
        style={{
          padding: "10px 12px",
          borderRadius: 10,
          background: "var(--c-bg-page)",
          border: isPinned ? "1px solid var(--c-primary)" : "1px solid var(--c-border-light)",
          display: "flex",
          alignItems: "flex-start",
          justifyContent: "space-between",
          gap: 10,
          cursor: "grab",
          userSelect: "none",
          WebkitUserSelect: "none",
        }}
        title="已合并同客户并行案同一事项；点击右侧案号徽标可单独查看对应节点"
      >
        <div style={{ minWidth: 0, flex: 1 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", marginBottom: 4 }}>
            <span
              style={{
                fontSize: 11.5,
                fontWeight: 700,
                padding: "1px 7px",
                borderRadius: 99,
                background: "color-mix(in srgb, var(--c-primary) 13%, transparent)",
                color: "var(--c-primary)",
              }}
            >
              {pg.mergedCaseLabel}
            </span>
            {pg.items.map((it) => (
              <button
                key={it.nodeCode}
                type="button"
                className="font-mono-code"
                style={{
                  fontSize: 10,
                  fontWeight: 700,
                  padding: "1px 6px",
                  borderRadius: 5,
                  border: "1px solid var(--c-border)",
                  background: "var(--c-bg-card)",
                  color: "var(--c-primary)",
                  cursor: "pointer",
                }}
                onClick={(ev) => {
                  ev.stopPropagation();
                  onInspectNode(it.nodeCode);
                }}
                title={`点击单独查看 ${it.matterCode} · ${it.nodeCode}`}
              >
                {it.matterCode}
              </button>
            ))}
            <NodeNatureBadge node={n} />
            <DeadlineChip
              daysRemaining={n.daysRemaining}
              status={n.status}
              needsReview={n.needsReview}
              dateCertainty={n.dateCertainty}
              dueDate={n.dueDate}
              windowLabel={n.windowLabel}
            />
            <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
              {sd.primaryLabel}
            </span>
          </div>
          <div
            style={{ fontSize: 13.5, fontWeight: 700, color: "var(--c-text-heading)", lineHeight: 1.4, cursor: "pointer" }}
            onClick={() => onInspectNode(n.nodeCode)}
          >
            {n.title}
          </div>
          {n.nextAction && (
            <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginTop: 2, lineHeight: 1.4 }}>
              下一步：{n.nextAction}
            </div>
          )}
        </div>

        <div
          style={{ display: "flex", alignItems: "center", gap: 5, flexShrink: 0 }}
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "4px 9px" }}
            onClick={() => void handleCompleteAll()}
            title={`一并办结 ${pg.matterCodes.join(" / ")} 的该任务`}
          >
            <Check size={12} /> 联合完成 ({pg.items.length}案)
          </button>
        </div>
      </div>
    );
  };

  const renderNodeRow = (n: NodeItem) => {
    const matter = matterByCode.get(n.matterCode);
    const shortCase = matter
      ? formatShortCaseName(matter)
      : `${n.clientGroup ? `${n.clientGroup} · ` : ""}${n.matterTitle || n.matterCode}`;
    const sd = formatSmartNodeDate(n);
    const isPinned = pinnedNodeSet.has(n.nodeCode);
    return (
      <div
        key={n.nodeCode}
        onPointerDown={(ev) => startNodeTop3Drag(ev, n)}
        style={{
          padding: "10px 12px",
          borderRadius: 10,
          background: "var(--c-bg-page)",
          border: isPinned ? "1px solid var(--c-primary)" : "1px solid var(--c-border-light)",
          display: "flex",
          alignItems: "flex-start",
          justifyContent: "space-between",
          gap: 10,
          cursor: "grab",
          userSelect: "none",
          WebkitUserSelect: "none",
        }}
        title="可拖拽至上方 Top-3 槽位钉选"
      >
        <div
          style={{ minWidth: 0, flex: 1, cursor: "pointer" }}
          onClick={() => onInspectNode(n.nodeCode)}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", marginBottom: 4 }}>
            <span
              style={{
                fontSize: 11.5,
                fontWeight: 700,
                padding: "1px 7px",
                borderRadius: 99,
                background: "color-mix(in srgb, var(--c-primary) 11%, transparent)",
                color: "var(--c-primary)",
              }}
            >
              {shortCase}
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
            <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
              {sd.primaryLabel}
            </span>
          </div>
          <div style={{ fontSize: 13.5, fontWeight: 700, color: "var(--c-text-heading)", lineHeight: 1.4 }}>
            {n.title}
          </div>
          {n.nextAction && (
            <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginTop: 2, lineHeight: 1.4 }}>
              下一步：{n.nextAction}
            </div>
          )}
        </div>

        <div
          style={{ display: "flex", alignItems: "center", gap: 5, flexShrink: 0 }}
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            className="btn-ghost"
            style={{
              padding: "4px 6px",
              color: isPinned ? "var(--c-primary)" : "var(--c-text-secondary)",
              background: isPinned ? "var(--c-primary-light)" : undefined,
            }}
            onClick={() => void handleTogglePin(n.nodeCode)}
            title={isPinned ? "从今日 Top-3 聚焦取消钉选" : "钉选至今日 Top-3 聚焦"}
            aria-label={isPinned ? "取消钉选" : "钉选至Top3"}
          >
            {isPinned ? <PinOff size={12} /> : <Pin size={12} />}
          </button>
          <CustomSelect
            compact
            width={108}
            value={n.status}
            onChange={(val) => void handleQuickStatus(n, val)}
            ariaLabel="切换状态"
            options={ALL_STATUS_OPTIONS.map((st) => ({ value: st, label: st }))}
          />
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "4px 9px" }}
            onClick={() => onCompleteNode(n, `${today} 工作台标记完成`)}
            title="标记完成（支持撤销）"
          >
            <Check size={12} /> 标记完成
          </button>
        </div>
      </div>
    );
  };

  // Empty state if DB has zero matters
  if (matters.length === 0) {
    return (
      <div className="ui-card" style={{ padding: 28, display: "flex", flexDirection: "column", gap: 14 }}>
        <div style={{ fontSize: 20, fontWeight: 700, color: "var(--c-text-heading)" }}>
          {sandboxMode ? "当前沙盒工作台暂无演示数据" : "尚未检测到本地案件台账"}
        </div>
        {bootError && (
          <div style={{ fontSize: 12.5, color: "var(--c-danger)" }}>{bootError}</div>
        )}
        <div style={{ display: "flex", gap: 10, flexWrap: "wrap" }}>
          {sandboxMode && onSeedDemoData && (
            <button type="button" className="btn-primary" disabled={seedingDemo} onClick={onSeedDemoData}>
              <FlaskConical size={14} /> {seedingDemo ? "正在生成沙盒四轨数据…" : "载入四轨演示台账"}
            </button>
          )}
          {onPullFromFeishu && !sandboxMode && (
            <button type="button" className="btn-primary" onClick={onPullFromFeishu}>
              <DownloadCloud size={14} /> 从飞书拉取台账
            </button>
          )}
          {onOpenCaseIntake && (
            <button type="button" className="btn-secondary" onClick={() => onOpenCaseIntake("")}>
              + 新建立案
            </button>
          )}
          <button type="button" className="btn-secondary" onClick={onRefresh}>
            <RefreshCw size={14} /> 重试
          </button>
        </div>
      </div>
    );
  }

  return (
    <div ref={todayContainerRef} style={{ display: "flex", flexDirection: "column", gap: 14 }}>
      {/* Header Command Strip */}
      <div
        className="ui-card paper-grain-surface"
        style={{
          padding: "16px 20px",
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 16,
          flexWrap: "wrap",
        }}
      >
        <div style={{ display: "flex", flexDirection: "column", gap: 5, minWidth: 260, flex: 1 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
            <h1 className="font-serif-sc" style={{ margin: 0, fontSize: 22, fontWeight: 700, color: "var(--c-text-heading)" }}>
              {today} {getWeekdayCn(today)}
            </h1>
            <div className="seg-tabs" role="group" aria-label="时间视野">
              {HORIZON_META.map((h) => (
                <button
                  key={h.id}
                  type="button"
                  className={horizon === h.id ? "seg-tab is-active" : "seg-tab"}
                  style={{ fontSize: 11.5, padding: "3px 9px" }}
                  onClick={() => setHorizon(h.id)}
                  title="支持 ⌘/Ctrl+滚轮 或触控板捏合切换视野"
                >
                  {h.label}
                </button>
              ))}
            </div>
            {overdueOrTodayNodes.length > 0 && (
              <span className="dl-chip dl-chip--r1" style={{ fontSize: 11.5 }}>
                {overdueOrTodayNodes.length} 项今日或已逾期
              </span>
            )}
            <span className="dl-chip dl-chip--r4" style={{ fontSize: 11.5 }}>
              在办 {matters.length} 宗 · 轻待办 {openTodos.length} 项
            </span>
          </div>
          <div style={{ fontSize: 12.5, color: "var(--c-text-secondary)", lineHeight: 1.5 }}>
            {getWorkbenchSummaryLine(horizon)}
          </div>
          {(localRhythm?.footprint28d || rhythm?.footprint28d) && (localRhythm?.footprint28d || rhythm?.footprint28d)!.length > 0 && (
            <div style={{ marginTop: 4 }}>
              <EffortFootprint cells={(localRhythm?.footprint28d || rhythm?.footprint28d)!} />
            </div>
          )}
        </div>

        {/* Direct Creation & Personal Report Action Buttons */}
        <div style={{ display: "flex", flexDirection: "column", alignItems: "flex-end", gap: 8 }}>
          <div style={{ display: "flex", gap: 7, flexWrap: "wrap", justifyContent: "flex-end" }}>
            <button
              type="button"
              className="btn-primary"
              onClick={() => onOpenTaskCreate({ mode: "single" })}
              title="新建正式排期节点 (⌘N)"
            >
              <ListPlus size={14} /> + 新建任务
            </button>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => onOpenTaskCreate({ mode: "extract" })}
              title="粘贴邮件或会议纪要拆解多条排期"
            >
              <Mail size={14} /> 粘贴文本拆任务
            </button>
            <button
              type="button"
              className="btn-secondary"
              style={{
                borderColor: "var(--c-primary)",
                color: "var(--c-primary)",
              }}
              onClick={() =>
                onOpenReports({
                  tab: "keepsake",
                  personalKind: isMorningDefault ? "morning" : "evening",
                })
              }
            >
              {isMorningDefault ? <Sunrise size={14} /> : <Moon size={14} />}
              {isMorningDefault ? "晨间计划" : "晚间小结"}
            </button>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => onOpenReports({ tab: "keepsake", personalKind: "todo" })}
            >
              <ClipboardList size={14} /> 待办清单
            </button>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => onOpenReports({ tab: "keepsake", personalKind: "weekly" })}
            >
              <BookOpenText size={14} /> 本周总结
            </button>
          </div>
        </div>
      </div>

      {/* Quick OmniComposer */}
      <OmniComposer
        matters={matters}
        variant="inline"
        onAttachFiles={(paths) => onOpenPocket(paths)}
        onOpenModalWithFiles={(paths, note) => onOpenPocket(paths, undefined, note)}
        onSubmittedUniversal={(res, undoFn) => {
          onMutated();
          loadTodos();
          onTriggerSeal(
            res.summary || "已录入工作台",
            res.matterCode ? `关联案件 ${res.matterCode}` : undefined,
            "gold",
            undoFn
              ? {
                  label: "撤回录入",
                  onUndo: async () => {
                    try {
                      await undoFn();
                      onMutated();
                      loadTodos();
                    } catch (err) {
                      onTriggerSeal("撤回录入失败", String(err), "oxblood");
                    }
                  },
                }
              : undefined
          );
        }}
        onSubmittedCourtSms={onSubmittedCourtSms}
        onOpenNewCaseIntake={onOpenCaseIntake}
        onOpenAiDrawerWithQuery={onAskAi}
        onOpenMatter={onOpenMatter}
        onOpenTaskCreate={onOpenTaskCreate}
      />

      {/* 4 Interactive KPI Filter Strip Cards */}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))",
          gap: 10,
        }}
      >
        {[
          {
            id: "urgent_now" as const,
            label: "3日内与逾期必办",
            value: openActionNodes.filter((n) => !isWaitingOfficial(n) && n.dueDate && (n.daysRemaining ?? 99) <= 3).length,
            sub: overdueOrTodayNodes[0] ? `最近: ${overdueOrTodayNodes[0].title.slice(0, 14)}` : "暂无逾期事项",
            active: focusScope === "urgent_now",
            accent: "var(--c-danger)",
          },
          {
            id: "near7" as const,
            label: "7日内待推进",
            value: near7dNodes.length,
            sub: "仅看未来 7 日排期",
            active: focusScope === "near7",
            accent: "var(--c-primary)",
          },
          {
            id: "client" as const,
            label: "待客户确认",
            value: clientGateNodes.length,
            sub: "需催办或客户确认",
            active: focusScope === "client",
            accent: "var(--c-waiting)",
          },
          {
            id: "all" as const,
            label: "轻量待办 / 全部",
            value: openTodos.length,
            sub: `待办 ${openTodos.length} · 今日已完成 ${doneTodayTodos.length}`,
            active: focusScope === "all",
            accent: "var(--c-success)",
          },
        ].map((card) => (
          <button
            key={card.id}
            type="button"
            className="ui-card"
            onClick={() =>
              setFocusScope((prev) => (prev === card.id ? "all" : card.id))
            }
            style={{
              padding: "11px 14px",
              textAlign: "left",
              cursor: "pointer",
              borderColor: card.active ? card.accent : undefined,
              boxShadow: card.active ? `0 0 0 1px ${card.accent}` : undefined,
            }}
          >
            <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", fontWeight: 600 }}>
              {card.label}
            </div>
            <div
              className="tabular-nums font-serif-sc"
              style={{ fontSize: 24, fontWeight: 700, color: card.accent, marginTop: 2 }}
            >
              {card.value}
            </div>
            <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 2, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              {card.sub}
            </div>
          </button>
        ))}
      </div>

      {/* Main 2-Column Asymmetric Command Grid */}
      <div
        className="casy-responsive-2col"
        style={{
          display: "grid",
          gridTemplateColumns: "minmax(0, 1.55fr) minmax(350px, 1fr)",
          gap: 16,
          alignItems: "start",
        }}
      >
        {/* LEFT COLUMN: Top-3 Focus + Spotlight + Human-Readable Action Stream */}
        <div style={{ display: "flex", flexDirection: "column", gap: 14, minWidth: 0 }}>
          {/* Top-3 Daily Focus & Pomodoro Focus Timer Card */}
          <div className="ui-card" style={{ padding: "14px 16px", display: "flex", flexDirection: "column", gap: 11 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <Pin size={15} style={{ color: "var(--c-primary)" }} />
                <strong style={{ fontSize: 14, color: "var(--c-text-heading)" }}>
                  今日 Top-3 聚焦（{pinnedNodes.length}/3）
                </strong>
                <span className="dl-chip" style={{ fontSize: 11 }}>
                  今日已专注 {localRhythm?.focusMinutesToday ?? 0} 分钟 · {localRhythm?.focusSessionsToday?.length ?? 0} 次
                </span>
              </div>
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                disabled={recommendingTop3}
                onClick={() => void handleAutoRecommendTop3()}
                title="按逾期与临期规则自动补满今日 3 项聚焦事项"
              >
                <Sparkles size={12} /> {recommendingTop3 ? "挑选中…" : "自动推荐 3 项"}
              </button>
            </div>

            {/* 3 Tactile Slots (Drag-In + Right-Click Remove) */}
            <div style={{ display: "flex", flexDirection: "column", gap: 7 }}>
              {[0, 1, 2].map((slotIdx) => {
                const pinned = pinnedNodes[slotIdx];
                const slotKey = String(slotIdx);
                const isDropActive = top3Drag?.hoverSlot === slotKey;
                if (!pinned) {
                  return (
                    <div
                      key={`empty-${slotIdx}`}
                      data-top3-slot={slotKey}
                      className={`top3-slot-empty${isDropActive ? " top3-drop-active" : ""}`}
                    >
                      <span>空位 #{slotIdx + 1} · 拖拽下方节点或轻待办到此处钉入，或点击右上角「自动推荐 3 项」</span>
                    </div>
                  );
                }
                const m = matterByCode.get(pinned.matterCode);
                const closed = isNodeClosed(pinned.status);
                return (
                  <div
                    key={pinned.nodeCode}
                    data-top3-slot={slotKey}
                    className={`top3-slot-filled${isDropActive ? " top3-drop-active" : ""}`}
                    style={{ opacity: closed ? 0.65 : 1 }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      void handleTogglePin(pinned.nodeCode);
                    }}
                    title="左键查看详情 · 右键从 Top-3 移出"
                  >
                    <div
                      style={{ minWidth: 0, flex: 1, cursor: "pointer" }}
                      onClick={() => onInspectNode(pinned.nodeCode)}
                    >
                      <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", marginBottom: 2 }}>
                        <span className="font-mono-code" style={{ fontSize: 11, fontWeight: 700, color: "var(--c-primary)" }}>
                          #{slotIdx + 1} {m ? formatShortCaseName(m) : pinned.matterCode}
                        </span>
                        <DeadlineChip
                          daysRemaining={pinned.daysRemaining}
                          status={pinned.status}
                          needsReview={pinned.needsReview}
                          dateCertainty={pinned.dateCertainty}
                          dueDate={pinned.dueDate}
                          windowLabel={pinned.windowLabel}
                        />
                      </div>
                      <div
                        style={{
                          fontSize: 13,
                          fontWeight: 600,
                          color: "var(--c-text-heading)",
                          textDecoration: closed ? "line-through" : undefined,
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          whiteSpace: "nowrap",
                        }}
                      >
                        {pinned.title}
                      </div>
                    </div>
                    <div style={{ display: "flex", alignItems: "center", gap: 4, flexShrink: 0 }}>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "3px 6px", color: "var(--c-primary)" }}
                        onClick={() => setFocusTargetCode(pinned.nodeCode)}
                        title="绑定到下方专注计时器"
                      >
                        <Timer size={12} /> 专注
                      </button>
                      {!closed && (
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ fontSize: 11, padding: "3px 8px" }}
                          onClick={() => onCompleteNode(pinned, `${today} Top-3 标记完成`)}
                        >
                          <Check size={11} /> 标记完成
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: 4, color: "var(--c-text-secondary)" }}
                        onClick={() => void handleTogglePin(pinned.nodeCode)}
                        title="移出 Top-3"
                      >
                        <PinOff size={12} />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>

            {/* Auto-Folding Companion Pool (QuickTodo + Backlog Nodes) */}
            <div className="companion-pool-tray">
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", paddingRight: 8 }}>
                <button
                  type="button"
                  className="companion-pool-header"
                  style={{ flex: 1 }}
                  onClick={() => setManualCompanionOpen(companionCollapsed)}
                >
                  <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                    {companionCollapsed ? <ChevronRight size={13} /> : <ChevronDown size={13} />}
                    <span>待选聚焦池（轻待办 {openTodos.length} · 排期节点 {companionBacklogNodes.length}）</span>
                    {companionCollapsed && (
                      <span style={{ fontSize: 11, fontWeight: 400, color: "var(--c-text-secondary)" }}>
                        点击展开并拖拽至 Top-3 槽位
                      </span>
                    )}
                  </span>
                </button>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11, padding: "2px 6px" }}
                  onClick={() => onOpenTaskCreate({ mode: "single" })}
                  title="新建节点"
                >
                  <Plus size={12} />
                </button>
              </div>
              {!companionCollapsed && (
                <div className="companion-pool-body">
                  {openTodos.length === 0 && companionBacklogNodes.length === 0 ? (
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                      暂无可拖入的待办或未钉选节点。
                    </div>
                  ) : (
                    <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                      {openTodos.slice(0, 8).map((todo) => (
                        <div
                          key={`pool-todo-${todo.id}`}
                          className="cal-pill-todo"
                          onPointerDown={(ev) => startTodoTop3Drag(ev, todo)}
                          title="拖拽至上方 Top-3 槽位（将自动转为正式节点并钉选）"
                        >
                          <span style={{ fontSize: 10, color: "var(--c-accent)", fontWeight: 700 }}>待办</span>
                          <span style={{ maxWidth: 180, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                            {todo.title}
                          </span>
                          {todo.matterCode && (
                            <span className="font-mono-code" style={{ fontSize: 10, color: "var(--c-text-secondary)" }}>
                              {todo.matterCode}
                            </span>
                          )}
                        </div>
                      ))}
                      {companionBacklogNodes.slice(0, 8).map((n) => (
                        <div
                          key={`pool-node-${n.nodeCode}`}
                          className="cal-pill-event"
                          style={{ cursor: "grab", userSelect: "none", WebkitUserSelect: "none" }}
                          onPointerDown={(ev) => startNodeTop3Drag(ev, n, () => onInspectNode(n.nodeCode))}
                          title="拖拽至上方 Top-3 槽位钉选 · 点击查看详情"
                        >
                          <span className="font-mono-code" style={{ fontSize: 10, color: "var(--c-primary)", fontWeight: 700 }}>
                            {n.matterCode}
                          </span>
                          <span style={{ maxWidth: 180, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                            {n.title}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </div>

            {/* Persistent Non-Blocking Pomodoro Timer Bar */}
            <div
              className="ui-panel-subtle"
              style={{
                padding: "9px 12px",
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 10,
                flexWrap: "wrap",
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", minWidth: 0, flex: "1 1 260px" }}>
                <Timer size={15} style={{ color: focusRunning ? "var(--c-danger)" : "var(--c-primary)", flexShrink: 0 }} />
                <span
                  className="font-mono-code tabular-nums"
                  style={{
                    fontSize: 18,
                    fontWeight: 700,
                    color: focusRunning ? "var(--c-primary)" : "var(--c-text-heading)",
                    minWidth: 56,
                  }}
                >
                  {String(Math.floor(focusSecondsLeft / 60)).padStart(2, "0")}:
                  {String(focusSecondsLeft % 60).padStart(2, "0")}
                </span>
                <div style={{ display: "flex", gap: 4 }}>
                  {[15, 25, 45].map((mins) => (
                    <button
                      key={mins}
                      type="button"
                      className={focusDurationMin === mins ? "pill-btn is-active" : "pill-btn"}
                      style={{ fontSize: 11, padding: "2px 7px" }}
                      onClick={() => handleSelectFocusDuration(mins)}
                    >
                      {mins}m
                    </button>
                  ))}
                </div>
                <CustomSelect
                  compact
                  width={190}
                  value={focusTargetCode}
                  onChange={setFocusTargetCode}
                  options={[
                    { value: "", label: "通用：案卷研判与文书推进" },
                    ...pinnedNodes.map((n) => ({
                      value: n.nodeCode,
                      label: `📌 ${n.title}`,
                      sublabel: n.matterCode,
                    })),
                    ...openActionNodes
                      .filter((n) => !pinnedNodeSet.has(n.nodeCode))
                      .slice(0, 12)
                      .map((n) => ({
                        value: n.nodeCode,
                        label: n.title,
                        sublabel: n.matterCode,
                      })),
                  ]}
                />
              </div>

              <div style={{ display: "flex", alignItems: "center", gap: 5, flexWrap: "wrap" }}>
                <button
                  type="button"
                  className={focusRunning ? "btn-secondary" : "btn-primary"}
                  style={{ fontSize: 11.5, padding: "4px 10px" }}
                  onClick={handleToggleFocusRunning}
                >
                  {focusRunning ? <Pause size={12} /> : <Play size={12} />}
                  {focusRunning ? "暂停" : "开始专注"}
                </button>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11.5, padding: "4px 7px" }}
                  onClick={handleResetFocusTimer}
                  title="重置计时器"
                >
                  <RotateCcw size={12} />
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5, padding: "4px 9px" }}
                  disabled={recordingFocus}
                  onClick={() => void logFocusMinutes(15)}
                  title="立即记入 15 分钟专注时长（同步计入近 28 天足迹）"
                >
                  +15m 记入
                </button>
              </div>
            </div>
          </div>

          {/* Spotlight #1 Card */}
          {spotlightNode && (
            <div
              className="ui-card"
              style={{
                padding: "16px 18px",
                borderLeft: "4px solid var(--c-primary)",
                display: "flex",
                flexDirection: "column",
                gap: 10,
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 10, flexWrap: "wrap" }}>
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <span className="dl-chip dl-chip--r1" style={{ fontSize: 11 }}>
                    优先焦点事项
                  </span>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{
                      padding: "2px 8px",
                      fontSize: 12,
                      fontWeight: 700,
                      color: "var(--c-primary)",
                      background: "color-mix(in srgb, var(--c-primary) 10%, transparent)",
                      borderRadius: 99,
                    }}
                    onClick={() => onOpenMatter(spotlightNode.matterCode)}
                  >
                    {(() => {
                      const m = matterByCode.get(spotlightNode.matterCode);
                      return m ? formatShortCaseName(m) : spotlightNode.matterTitle || spotlightNode.matterCode;
                    })()}
                  </button>
                  <DeadlineChip
                    daysRemaining={spotlightNode.daysRemaining}
                    status={spotlightNode.status}
                    needsReview={spotlightNode.needsReview}
                    dateCertainty={spotlightNode.dateCertainty}
                    dueDate={spotlightNode.dueDate}
                    windowLabel={spotlightNode.windowLabel}
                  />
                </div>
                <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{
                      fontSize: 11,
                      padding: "2px 7px",
                      color: pinnedNodeSet.has(spotlightNode.nodeCode) ? "var(--c-primary)" : "var(--c-text-secondary)",
                      background: pinnedNodeSet.has(spotlightNode.nodeCode) ? "var(--c-primary-light)" : undefined,
                    }}
                    onClick={() => void handleTogglePin(spotlightNode.nodeCode)}
                    title={pinnedNodeSet.has(spotlightNode.nodeCode) ? "从 Top-3 取消钉选" : "钉选至今日 Top-3"}
                  >
                    {pinnedNodeSet.has(spotlightNode.nodeCode) ? <PinOff size={12} /> : <Pin size={12} />}
                    {pinnedNodeSet.has(spotlightNode.nodeCode) ? "已钉选" : "钉入Top3"}
                  </button>
                  <span className="font-mono-code" style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
                    {formatSmartNodeDate(spotlightNode).primaryLabel}
                  </span>
                </div>
              </div>

              <div
                style={{ fontSize: 17, fontWeight: 700, color: "var(--c-text-heading)", cursor: "pointer", lineHeight: 1.4 }}
                onClick={() => onInspectNode(spotlightNode.nodeCode)}
              >
                {spotlightNode.title}
              </div>

              {spotlightNode.nextAction && (
                <div style={{ fontSize: 12.5, color: "var(--c-text-regular)", lineHeight: 1.55 }}>
                  推进要点：{spotlightNode.nextAction}
                </div>
              )}

              {/* Direct Inline Status Bar + Actions */}
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap", paddingTop: 4, borderTop: "1px dashed var(--c-border-light)" }}>
                <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                  {(["未开始", "进行中", "待客户确认", "待召开", "待核验"] as const).map((st) => {
                    const active = spotlightNode.status === st;
                    return (
                      <button
                        key={st}
                        type="button"
                        className={active ? "pill-btn is-active" : "pill-btn"}
                        style={{ fontSize: 11, padding: "2px 8px" }}
                        onClick={() => void handleQuickStatus(spotlightNode, st)}
                      >
                        {st}
                      </button>
                    );
                  })}
                </div>
                <div style={{ display: "flex", gap: 6 }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5 }}
                    onClick={() => onAskAi(`请针对「${spotlightNode.title}」（${spotlightNode.matterCode}）给出今天可直接发出的推进动作或文书框架。`, spotlightNode.matterCode)}
                  >
                    <Sparkles size={12} /> AI 助写
                  </button>
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ fontSize: 12 }}
                    onClick={() => onCompleteNode(spotlightNode, `${today} 焦点事项标记完成`)}
                  >
                    <CheckCircle2 size={13} /> 标记完成
                  </button>
                </div>
              </div>
            </div>
          )}

          {/* Filter & Search Bar for Action Stream */}
          <div className="ui-card" style={{ padding: "12px 14px", display: "flex", flexDirection: "column", gap: 12 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                <strong style={{ fontSize: 14, color: "var(--c-text-heading)" }}>
                  {horizon === "today" ? "今日聚焦节点" : horizon === "3d" ? "近 3 日待推进节点" : "近 7 日排期推进"}
                </strong>
                <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                  ({visibleStreamNodes.length} 项)
                </span>
                <button
                  type="button"
                  className={mergeParallel ? "pill-btn is-active" : "pill-btn"}
                  style={{ fontSize: 10.5, padding: "2px 8px" }}
                  onClick={() => setMergeParallel((v) => !v)}
                  title="合并展示同客户并行案的相同任务"
                >
                  合并并行案
                </button>
              </div>
              <div style={{ position: "relative", minWidth: 200 }}>
                <Search size={13} style={{ position: "absolute", left: 9, top: "50%", transform: "translateY(-50%)", color: "var(--c-text-secondary)" }} />
                <input
                  className="input-token"
                  style={{ paddingLeft: 28, fontSize: 12, width: "100%" }}
                  placeholder="搜客户、案名、任务或要点..."
                  value={searchText}
                  onKeyDown={(e) => {
                    if (isImeComposing(e)) return;
                    if (e.key === "Escape") setSearchText("");
                  }}
                  onChange={(e) => setSearchText(e.target.value)}
                />
              </div>
            </div>

            {urgent3dGroup.length > 0 && (
              <div style={{ display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-danger)" }}>
                  {horizon === "today" ? "今日到期与逾期事项" : "逾期与 3 日内事项"} ({urgent3dGroup.length})
                </div>
                {mergeParallel
                  ? groupParallelNodes(urgent3dGroup, matterByCode).map(renderParallelGroupRow)
                  : urgent3dGroup.map(renderNodeRow)}
              </div>
            )}

            {near14dGroup.length > 0 && (
              <div style={{ display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-primary)" }}>
                  {horizon === "7d" ? "4–7 日排期事项" : "近期排期事项"} ({near14dGroup.length})
                </div>
                {mergeParallel
                  ? groupParallelNodes(near14dGroup, matterByCode).slice(0, 12).map(renderParallelGroupRow)
                  : near14dGroup.slice(0, 12).map(renderNodeRow)}
              </div>
            )}

            {clientFollowGroup.length > 0 && (
              <div style={{ display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-waiting)" }}>
                  待客户确认与协同 ({clientFollowGroup.length})
                </div>
                {mergeParallel
                  ? groupParallelNodes(clientFollowGroup, matterByCode).slice(0, 10).map(renderParallelGroupRow)
                  : clientFollowGroup.slice(0, 10).map(renderNodeRow)}
              </div>
            )}

            {urgent3dGroup.length === 0 && near14dGroup.length === 0 && clientFollowGroup.length === 0 && (
              <div style={{ fontSize: 12.5, color: "var(--c-text-secondary)", padding: "8px 0", display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span>当前视野下无额外待推进节点。</span>
                {horizon === "today" && near7dNodes.length > 0 && (
                  <>
                    <button type="button" className="pill-btn" style={{ fontSize: 11, padding: "2px 8px" }} onClick={() => setHorizon("3d")}>
                      切换至近3日
                    </button>
                    <button type="button" className="pill-btn" style={{ fontSize: 11, padding: "2px 8px" }} onClick={() => setHorizon("7d")}>
                      查看近7日 ({near7dNodes.length})
                    </button>
                  </>
                )}
              </div>
            )}

            {/* Collapsible Matter Stage Overview */}
            <div style={{ borderTop: "1px solid var(--c-border-light)", paddingTop: 10 }}>
              <button
                type="button"
                className="btn-ghost"
                style={{ width: "100%", justifyContent: "space-between", padding: "4px 6px", fontSize: 12.5, fontWeight: 700 }}
                onClick={() => setShowAllCasesDrawer((v) => !v)}
              >
                <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                  {showAllCasesDrawer ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                  在办案件阶段速览 ({matters.length} 宗)
                </span>
                <span style={{ fontSize: 11, color: "var(--c-text-secondary)", fontWeight: 500 }}>
                  按客户与案件查看阶段进展
                </span>
              </button>
              {showAllCasesDrawer && (
                <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(260px, 1fr))", gap: 8, marginTop: 8 }}>
                  {matters.map((m) => (
                    <div
                      key={m.matterCode}
                      style={{
                        padding: "9px 11px",
                        borderRadius: 9,
                        background: "var(--c-bg-page)",
                        border: "1px solid var(--c-border-light)",
                        display: "flex",
                        flexDirection: "column",
                        gap: 4,
                      }}
                    >
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 0, fontWeight: 700, fontSize: 12.5, color: "var(--c-primary)", textAlign: "left" }}
                          onClick={() => onOpenMatter(m.matterCode)}
                        >
                          {formatShortCaseName(m)}
                        </button>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 2, fontSize: 11 }}
                          onClick={() => onJumpToDossier(m.matterCode)}
                          title="打开本案卷宗"
                        >
                          <FolderOpenDot size={12} />
                        </button>
                      </div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", lineHeight: 1.4 }}>
                        {m.stageSummary || m.nearestNodeTitle || "持续推进中"}
                      </div>
                      {m.nearestDueDate && (
                        <div className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-primary)" }}>
                          下一节点: {m.nearestDueDate} {m.nearestNodeTitle ? `· ${m.nearestNodeTitle}` : ""}
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>

          {/* Layer 3: ProcessEvent (过程记录，可点击编辑或一键升格为正式节点) */}
          <div className="ui-card" style={{ padding: "12px 14px", display: "flex", flexDirection: "column", gap: 10 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                <FileText size={15} style={{ color: "var(--c-accent)" }} />
                <strong style={{ fontSize: 13.5, color: "var(--c-text-heading)" }}>
                  {horizon === "today" ? "今日过程记录" : horizon === "3d" ? "近 3 日过程记录" : "近 7 日过程记录"}
                </strong>
                <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                  ({horizonEvents.length})
                </span>
              </div>
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "3px 9px" }}
                onClick={() =>
                  onOpenEventModal ? onOpenEventModal({ eventDate: today }) : onOpenQuickCapture()
                }
              >
                <Plus size={12} /> 记录过程事件
              </button>
            </div>

            {horizonEvents.length === 0 ? (
              <div style={{ fontSize: 12, color: "var(--c-text-secondary)", padding: "4px 2px" }}>
                当前时间视野内暂无过程记录；常规沟通、送达或纪要可通过「记录过程事件」归集，不污染正式排期。
              </div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                {horizonEvents.slice(0, 10).map((ev) => {
                  const m = matterByCode.get(ev.matterCode);
                  return (
                    <div
                      key={ev.id}
                      style={{
                        padding: "8px 10px",
                        borderRadius: 8,
                        background: "var(--c-bg-page)",
                        border: "1px solid var(--c-border-light)",
                        display: "flex",
                        alignItems: "flex-start",
                        justifyContent: "space-between",
                        gap: 8,
                      }}
                    >
                      <div
                        style={{ flex: 1, minWidth: 0, cursor: "pointer" }}
                        onClick={() =>
                          onOpenEventModal
                            ? onOpenEventModal({ event: ev })
                            : onOpenMatter(ev.matterCode)
                        }
                        title={onOpenEventModal ? "点击查看或编辑该过程记录" : "查看所属案件"}
                      >
                        <div style={{ display: "flex", alignItems: "center", gap: 5, flexWrap: "wrap", marginBottom: 2 }}>
                          <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                            {ev.eventDate}
                          </span>
                          <span className="dl-chip" style={{ fontSize: 10 }}>
                            {ev.category}
                          </span>
                          {ev.importance === "key" && (
                            <span className="dl-chip dl-chip--r2" style={{ fontSize: 10 }}>
                              关键进展
                            </span>
                          )}
                          <span style={{ fontSize: 11, fontWeight: 600, color: "var(--c-primary)" }}>
                            {m ? formatShortCaseName(m) : ev.matterCode}
                          </span>
                        </div>
                        <div style={{ fontSize: 12.5, fontWeight: 600, color: "var(--c-text-heading)", lineHeight: 1.4 }}>
                          {ev.title}
                        </div>
                        {ev.detail && (
                          <div
                            style={{
                              fontSize: 11,
                              color: "var(--c-text-secondary)",
                              marginTop: 2,
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                          >
                            {ev.detail}
                          </div>
                        )}
                      </div>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "3px 7px", color: "var(--c-primary)", flexShrink: 0 }}
                        disabled={promotingEventId === ev.id}
                        onClick={() => void handlePromoteEvent(ev)}
                        title="将该过程记录转为正式排期节点"
                      >
                        <ArrowUpRight size={12} /> {promotingEventId === ev.id ? "转换中…" : "转为正式节点"}
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>

        {/* RIGHT COLUMN: Always-Visible Quick Todo Checklist + Morning/Evening Brief Card */}
        <div style={{ display: "flex", flexDirection: "column", gap: 14, minWidth: 0 }}>
          {/* Card A: Quick Todo Checklist */}
          <div className="ui-card" style={{ padding: "14px 16px", display: "flex", flexDirection: "column", gap: 10 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                <CheckCircle2 size={16} style={{ color: "var(--c-primary)" }} />
                <strong style={{ fontSize: 14.5 }}>轻量待办</strong>
                <span className="font-mono-code" style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                  {openTodos.length} 未完成
                </span>
              </div>
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() => onOpenReports({ tab: "keepsake", personalKind: "todo" })}
                title="生成待办清单报告"
              >
                <ClipboardList size={12} /> 待办清单
              </button>
            </div>

            {/* Inline Quick-Add Todo */}
            <div style={{ display: "flex", flexDirection: "column", gap: 6, background: "var(--c-bg-page)", padding: 9, borderRadius: 9, border: "1px solid var(--c-border-light)" }}>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="input-token"
                  style={{ flex: 1, fontSize: 12.5 }}
                  placeholder="记一条轻量待办（回车加入，可拖拽至 Top-3）…"
                  value={todoInput}
                  onChange={(e) => setTodoInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (isImeComposing(e)) return;
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handleAddTodo();
                    }
                  }}
                />
                <button
                  type="button"
                  className="btn-primary"
                  style={{ fontSize: 12, padding: "0 12px" }}
                  disabled={addingTodo || !todoInput.trim()}
                  onClick={() => void handleAddTodo()}
                >
                  <Plus size={13} /> 添加
                </button>
              </div>
              <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                <CustomSelect
                  compact
                  width={185}
                  value={todoMatterCode}
                  onChange={setTodoMatterCode}
                  options={[
                    { value: "", label: "不关联案件（个人待办）" },
                    ...matters.map((m) => ({
                      value: m.matterCode,
                      label: formatShortCaseName(m),
                      sublabel: m.matterCode,
                    })),
                  ]}
                />
                <input
                  type="date"
                  className="input-token font-mono-code"
                  style={{ fontSize: 11.5, width: 128 }}
                  value={todoDueDate}
                  onChange={(e) => setTodoDueDate(e.target.value)}
                />
              </div>
            </div>

            {/* Todo Filter Tabs */}
            <div style={{ display: "flex", gap: 4 }}>
              {(
                [
                  { id: "open", label: `未完成 (${openTodos.length})` },
                  { id: "done", label: `已办 (${todos.filter((t) => t.done).length})` },
                  { id: "all", label: `全部 (${todos.length})` },
                ] as const
              ).map((tab) => (
                <button
                  key={tab.id}
                  type="button"
                  className={todoFilter === tab.id ? "pill-btn is-active" : "pill-btn"}
                  style={{ fontSize: 11, padding: "2px 9px" }}
                  onClick={() => setTodoFilter(tab.id)}
                >
                  {tab.label}
                </button>
              ))}
            </div>

            {/* Todo Checklist Items */}
            <div style={{ display: "flex", flexDirection: "column", gap: 6, maxHeight: 320, overflowY: "auto" }}>
              {filteredTodos.length === 0 ? (
                <div style={{ fontSize: 12, color: "var(--c-text-secondary)", padding: "12px 4px", textAlign: "center" }}>
                  当前无匹配待办事项
                </div>
              ) : (
                filteredTodos.map((t) => {
                  const m = t.matterCode ? matterByCode.get(t.matterCode) : undefined;
                  const isEditing = editingTodoId === t.id;
                  return (
                    <div
                      key={t.id}
                      onPointerDown={!isEditing && !t.done ? (ev) => startTodoTop3Drag(ev, t) : undefined}
                      style={{
                        padding: "7px 9px",
                        borderRadius: 8,
                        background: "var(--c-bg-page)",
                        border: isEditing ? "1px solid var(--c-primary)" : "1px solid var(--c-border-light)",
                        display: "flex",
                        flexDirection: "column",
                        gap: 6,
                        opacity: t.done && !isEditing ? 0.65 : 1,
                        cursor: !isEditing && !t.done ? "grab" : undefined,
                        userSelect: !isEditing && !t.done ? "none" : undefined,
                        WebkitUserSelect: !isEditing && !t.done ? "none" : undefined,
                      }}
                      title={!isEditing && !t.done ? "可拖拽至左侧 Top-3 槽位升格并钉选" : undefined}
                    >
                      {isEditing ? (
                        <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                          <input
                            className="input-token"
                            style={{ fontSize: 12.5, padding: "4px 8px" }}
                            value={editTodoTitle}
                            onChange={(e) => setEditTodoTitle(e.target.value)}
                            onKeyDown={(e) => {
                              if (isImeComposing(e)) return;
                              if (e.key === "Enter") {
                                e.preventDefault();
                                void handleSaveEditTodo();
                              } else if (e.key === "Escape") {
                                setEditingTodoId(null);
                              }
                            }}
                            autoFocus
                          />
                          <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                            <CustomSelect
                              compact
                              width={165}
                              value={editTodoMatterCode}
                              onChange={setEditTodoMatterCode}
                              options={[
                                { value: "", label: "不关联案件（个人待办）" },
                                ...matters.map((mt) => ({
                                  value: mt.matterCode,
                                  label: formatShortCaseName(mt),
                                  sublabel: mt.matterCode,
                                })),
                              ]}
                            />
                            <input
                              type="date"
                              className="input-token font-mono-code"
                              style={{ fontSize: 11, width: 124, padding: "3px 6px" }}
                              value={editTodoDueDate}
                              onChange={(e) => setEditTodoDueDate(e.target.value)}
                            />
                            <div style={{ marginLeft: "auto", display: "flex", gap: 4 }}>
                              <button
                                type="button"
                                className="btn-ghost"
                                style={{ fontSize: 11, padding: "3px 6px" }}
                                onClick={() => setEditingTodoId(null)}
                              >
                                <X size={12} /> 取消
                              </button>
                              <button
                                type="button"
                                className="btn-primary"
                                style={{ fontSize: 11, padding: "3px 9px" }}
                                disabled={savingTodoEdit || !editTodoTitle.trim()}
                                onClick={() => void handleSaveEditTodo()}
                              >
                                <Check size={12} /> 保存
                              </button>
                            </div>
                          </div>
                        </div>
                      ) : (
                        <div style={{ display: "flex", alignItems: "flex-start", justifyContent: "space-between", gap: 8 }}>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: 2, marginTop: 1, color: t.done ? "var(--c-success)" : "var(--c-text-secondary)" }}
                            onClick={() => void handleToggleTodo(t)}
                            title={t.done ? "标为未完" : "打勾完成"}
                          >
                            {t.done ? <CheckCircle2 size={15} /> : <Square size={15} />}
                          </button>
                          <div style={{ flex: 1, minWidth: 0 }}>
                            <div
                              style={{
                                fontSize: 12.5,
                                fontWeight: 600,
                                textDecoration: t.done ? "line-through" : undefined,
                                lineHeight: 1.4,
                              }}
                            >
                              {t.title}
                            </div>
                            <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 2, fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                              {m && <span style={{ color: "var(--c-primary)", fontWeight: 600 }}>{formatShortCaseName(m)}</span>}
                              {!m && t.matterCode && <span>{t.matterCode}</span>}
                              {t.dueDate && <span className="font-mono-code">截止 {t.dueDate}</span>}
                            </div>
                          </div>
                          <div style={{ display: "flex", gap: 2, flexShrink: 0 }}>
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ padding: 3, color: "var(--c-text-secondary)" }}
                              onClick={() => handleStartEditTodo(t)}
                              title="编辑待办"
                            >
                              <Edit3 size={12} />
                            </button>
                            {!t.done && (
                              <button
                                type="button"
                                className="btn-ghost"
                                style={{ padding: "2px 6px", fontSize: 10.5, color: "var(--c-primary)" }}
                                onClick={() =>
                                  onOpenTaskCreate({
                                    mode: "single",
                                    matterCodes: t.matterCode ? [t.matterCode] : undefined,
                                    dueDate: t.dueDate || undefined,
                                    initialText: t.title,
                                  })
                                }
                                title="升格为正式案件排期节点"
                              >
                                <CalendarClock size={12} /> 升格
                              </button>
                            )}
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ padding: 3, color: "var(--c-text-secondary)" }}
                              onClick={() => void handleDeleteTodo(t)}
                              title="删除（支持撤销）"
                            >
                              <Trash2 size={12} />
                            </button>
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })
              )}
            </div>
          </div>

          {/* Card B: Live Morning / Evening Brief Card */}
          <div className="ui-card" style={{ padding: "14px 16px", display: "flex", flexDirection: "column", gap: 10 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <div style={{ display: "inline-flex", background: "var(--c-bg-subtle)", padding: 3, borderRadius: 9 }}>
                <button
                  type="button"
                  onClick={() => setBriefMode("morning")}
                  style={{
                    border: 0,
                    borderRadius: 7,
                    padding: "4px 10px",
                    fontSize: 12,
                    fontWeight: briefMode === "morning" ? 700 : 500,
                    cursor: "pointer",
                    background: briefMode === "morning" ? "var(--c-bg-elevated)" : "transparent",
                    color: briefMode === "morning" ? "var(--c-primary)" : "var(--c-text-secondary)",
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 5,
                  }}
                >
                  <Sunrise size={13} /> 晨间计划
                </button>
                <button
                  type="button"
                  onClick={() => setBriefMode("evening")}
                  style={{
                    border: 0,
                    borderRadius: 7,
                    padding: "4px 10px",
                    fontSize: 12,
                    fontWeight: briefMode === "evening" ? 700 : 500,
                    cursor: "pointer",
                    background: briefMode === "evening" ? "var(--c-bg-elevated)" : "transparent",
                    color: briefMode === "evening" ? "var(--c-primary)" : "var(--c-text-secondary)",
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 5,
                  }}
                >
                  <Moon size={13} /> 晚间复盘
                </button>
              </div>

              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() =>
                  onOpenReports({ tab: "keepsake", personalKind: briefMode })
                }
              >
                <BookOpenText size={12} /> 打开工作汇报 ↗
              </button>
            </div>

            {briefMode === "morning" ? (
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)" }}>
                  今日重点排期（{overdueOrTodayNodes.length + near7dNodes.length} 项排期 · {openTodos.length} 条待办）
                </div>
                <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                  {openActionNodes.slice(0, 3).map((n) => {
                    const m = matterByCode.get(n.matterCode);
                    return (
                      <div
                        key={n.nodeCode}
                        style={{
                          fontSize: 12,
                          padding: "5px 8px",
                          borderRadius: 7,
                          background: "var(--c-bg-page)",
                          display: "flex",
                          justifyContent: "space-between",
                          gap: 8,
                        }}
                      >
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          <strong>{m ? formatShortCaseName(m) : n.matterCode}</strong> · {n.title}
                        </span>
                        <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-primary)", flexShrink: 0 }}>
                          {n.dueDate || "待定"}
                        </span>
                      </div>
                    );
                  })}
                </div>
                <div style={{ display: "flex", gap: 5, alignItems: "center", flexWrap: "wrap" }}>
                  <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>状态：</span>
                  {JOURNAL_MOODS.map((mood) => (
                    <button
                      key={mood}
                      type="button"
                      className={morningMood === mood ? "pill-btn is-active" : "pill-btn"}
                      style={{ fontSize: 10.5, padding: "2px 8px" }}
                      onClick={() => setMorningMood(mood)}
                    >
                      {mood}
                    </button>
                  ))}
                  {isMorningDirty && (
                    <span className="dl-chip dl-chip--review" style={{ fontSize: 10.5, marginLeft: "auto" }}>
                      未保存改动
                    </span>
                  )}
                </div>
                <textarea
                  className="input-token"
                  rows={4}
                  style={{ fontSize: 12, resize: "vertical" }}
                  placeholder="补充今日工作重点、客户沟通或庭审备注…"
                  value={morningNote}
                  onKeyDown={(e) => {
                    if (isImeComposing(e)) return;
                    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                      e.preventDefault();
                      void handleSaveBriefNote("morning");
                    }
                  }}
                  onChange={(e) => setMorningNote(e.target.value)}
                />
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5 }}
                    disabled={journalDraftLoading}
                    onClick={() => void handleGenerateJournalDraft("morning")}
                  >
                    <Sparkles size={12} /> {journalDraftLoading ? "生成中…" : "生成晨报草稿"}
                  </button>
                  <div style={{ display: "flex", gap: 6 }}>
                    {morningNote.trim() && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11.5 }}
                        onClick={() => void handleCopyJournalDraft("morning")}
                      >
                        <Copy size={12} /> 复制日志
                      </button>
                    )}
                    <button
                      type="button"
                      className={isMorningDirty ? "btn-primary" : "btn-secondary"}
                      style={{ fontSize: 11.5 }}
                      disabled={savingNote}
                      onClick={() => void handleSaveBriefNote("morning")}
                    >
                      保存晨间计划
                    </button>
                  </div>
                </div>
              </div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                <div style={{ padding: "8px 10px", borderRadius: 8, background: "var(--c-bg-page)", border: "1px solid var(--c-border-light)" }}>
                  <div style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-success)", marginBottom: 4 }}>
                    今日已完成（节点 {nodesDoneToday.length} 项 · 轻待办 {doneTodayTodos.length} 条 · 过程记录 {todayEvents.length} 条）
                  </div>
                  {nodesDoneToday.length === 0 && doneTodayTodos.length === 0 && todayEvents.length === 0 ? (
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>今日尚无已完成记录或新增过程记录。</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 2, fontSize: 11.5 }}>
                      {nodesDoneToday.slice(0, 4).map((n) => (
                        <div key={n.nodeCode}>· [节点] {n.title}</div>
                      ))}
                      {doneTodayTodos.slice(0, 4).map((t) => (
                        <div key={t.id}>· [待办] {t.title}</div>
                      ))}
                      {todayEvents.slice(0, 3).map((ev) => (
                        <div key={ev.id}>· [记录] {ev.title}</div>
                      ))}
                    </div>
                  )}
                </div>

                <div style={{ padding: "8px 10px", borderRadius: 8, background: "var(--c-bg-page)", border: "1px solid var(--c-border-light)" }}>
                  <div style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-primary)", marginBottom: 4 }}>
                    明日及近 3 日待跟进（{tomorrowNodes.length} 项排期 · {openTodos.length} 条待办）
                  </div>
                  {tomorrowNodes.length === 0 ? (
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>未来 3 日暂无临期排期。</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 2, fontSize: 11.5 }}>
                      {tomorrowNodes.slice(0, 4).map((n) => {
                        const m = matterByCode.get(n.matterCode);
                        return (
                          <div key={n.nodeCode} style={{ display: "flex", justifyContent: "space-between", gap: 6 }}>
                            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {m ? formatShortCaseName(m) : n.matterCode} · {n.title}
                            </span>
                            <span className="font-mono-code" style={{ flexShrink: 0 }}>{n.dueDate}</span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>

                <div style={{ display: "flex", gap: 5, alignItems: "center", flexWrap: "wrap" }}>
                  <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>状态：</span>
                  {JOURNAL_MOODS.map((mood) => (
                    <button
                      key={mood}
                      type="button"
                      className={eveningMood === mood ? "pill-btn is-active" : "pill-btn"}
                      style={{ fontSize: 10.5, padding: "2px 8px" }}
                      onClick={() => setEveningMood(mood)}
                    >
                      {mood}
                    </button>
                  ))}
                  {isEveningDirty && (
                    <span className="dl-chip dl-chip--review" style={{ fontSize: 10.5, marginLeft: "auto" }}>
                      未保存改动
                    </span>
                  )}
                </div>
                <textarea
                  className="input-token"
                  rows={4}
                  style={{ fontSize: 12, resize: "vertical" }}
                  placeholder="记录今日办案小结、阻塞点与明日优先事项…"
                  value={eveningNote}
                  onKeyDown={(e) => {
                    if (isImeComposing(e)) return;
                    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                      e.preventDefault();
                      void handleSaveBriefNote("evening");
                    }
                  }}
                  onChange={(e) => setEveningNote(e.target.value)}
                />
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5 }}
                    disabled={journalDraftLoading}
                    onClick={() => void handleGenerateJournalDraft("evening")}
                  >
                    <Sparkles size={12} /> {journalDraftLoading ? "生成中…" : "生成晚报草稿"}
                  </button>
                  <div style={{ display: "flex", gap: 6 }}>
                    {eveningNote.trim() && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11.5 }}
                        onClick={() => void handleCopyJournalDraft("evening")}
                      >
                        <Copy size={12} /> 复制日志
                      </button>
                    )}
                    <button
                      type="button"
                      className={isEveningDirty ? "btn-primary" : "btn-secondary"}
                      style={{ fontSize: 11.5 }}
                      disabled={savingNote}
                      onClick={() => void handleSaveBriefNote("evening")}
                    >
                      保存晚间复盘
                    </button>
                  </div>
                </div>
              </div>
            )}

            {journalDraftPreview && (
              <AiPreviewFillCard
                title={journalDraftPreview.title}
                aiUsed={journalDraftPreview.aiUsed}
                beforeText={briefMode === "morning" ? morningNote : eveningNote}
                afterText={journalDraftPreview.draftMarkdown}
                beforeLabel="当前手记"
                afterLabel="建议日志草稿"
                chips={journalDraftPreview.highlights.slice(0, 3).map((h) => ({ label: h, tone: "accent" }))}
                adoptLabel="采纳填入"
                loading={journalDraftLoading}
                onAdopt={() => {
                  if (briefMode === "morning") {
                    setMorningNote(journalDraftPreview.draftMarkdown);
                  } else {
                    setEveningNote(journalDraftPreview.draftMarkdown);
                  }
                  setJournalDraftPreview(null);
                }}
                onRegenerate={() => void handleGenerateJournalDraft(briefMode)}
                onDismiss={() => setJournalDraftPreview(null)}
              />
            )}
          </div>
        </div>
      </div>

      {top3Drag && (
        <div
          style={{
            position: "fixed",
            left: top3Drag.x + 12,
            top: top3Drag.y + 12,
            zIndex: 120,
            pointerEvents: "none",
            padding: "5px 10px",
            borderRadius: 8,
            background: "var(--c-bg-elevated)",
            border: "1.5px solid var(--c-primary)",
            boxShadow: "var(--c-shadow-pop)",
            fontSize: 12,
            fontWeight: 600,
            color: "var(--c-text-heading)",
            maxWidth: 260,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          }}
        >
          {top3Drag.kind === "todo" ? "升格并钉入 Top-3：" : "钉入 Top-3："}
          {top3Drag.label}
        </div>
      )}
    </div>
  );
};
