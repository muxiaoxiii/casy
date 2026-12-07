import React, { Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  Bot,
  ChevronDown,
  Command,
  DownloadCloud,
  ExternalLink,
  FileText,
  FolderPlus,
  Inbox,
  Keyboard,
  ListPlus,
  Settings,
  Sparkles,
  UploadCloud,
  X,
} from "lucide-react";
import { type DuckDeliveryEvent, DadaDuckEasterEgg } from "./components/DadaDuckEasterEgg";
import { ShortcutHelpModal } from "./components/ShortcutHelpModal";
import { Sidebar } from "./components/Sidebar";
import type { TaskCreatePreset } from "./components/TaskCreateModal";
import { WaxSealToast, type WaxSealNotification } from "./components/WaxSealToast";
import { isInternalDragActive } from "./lib/dragState";
import { api, isTauriRuntime, localTodayYmd, subscribeEvent } from "./lib/ipc";
import { hasOpenOverlay, isImeComposing, useOverlayEscape } from "./lib/keyboard";
import { playCheckChime, playDuckDeliveryChime, playWaxSealStamp } from "./lib/sound";
import { useViewMemory } from "./lib/viewMemory";
import {
  CASY_THEMES,
  type AppUpdateStatus,
  type DashboardData,
  type DossierEntry,
  type DossierSummary,
  type EcosystemHealth,
  type FeishuConfigStatus,
  type Matter,
  type MatterDetailTab,
  type MatterProcedureBundle,
  type NodeItem,
  type NodeOptimisticPatch,
  type ProcessEvent,
  type QuickTodo,
  type SandboxStatus,
  type ThemeId,
  type TodayRhythm,
  type UpdateProgressEvent,
  type ViewId,
} from "./lib/types";
import type { SettingsTab } from "./components/SettingsModal";
import { TodayView, type ReportsOpenPreset } from "./views/TodayView";

const CasesView = React.lazy(() =>
  import("./views/CasesView").then((m) => ({ default: m.CasesView }))
);
const DossierView = React.lazy(() =>
  import("./views/DossierView").then((m) => ({ default: m.DossierView }))
);
const ScheduleView = React.lazy(() =>
  import("./views/ScheduleView").then((m) => ({ default: m.ScheduleView }))
);
const ReportsView = React.lazy(() =>
  import("./views/ReportsView").then((m) => ({ default: m.ReportsView }))
);
const AgentDrawer = React.lazy(() =>
  import("./components/AgentDrawer").then((m) => ({ default: m.AgentDrawer }))
);
const CaseIntakeModal = React.lazy(() =>
  import("./components/CaseIntakeModal").then((m) => ({ default: m.CaseIntakeModal }))
);
const SettingsModal = React.lazy(() =>
  import("./components/SettingsModal").then((m) => ({ default: m.SettingsModal }))
);
const CommandPalette = React.lazy(() =>
  import("./components/CommandPalette").then((m) => ({ default: m.CommandPalette }))
);
const DadaDuckBackgroundHost = React.lazy(() =>
  import("./components/DadaDuckBackgroundHost").then((m) => ({ default: m.DadaDuckBackgroundHost }))
);
const NodeInspectorDrawer = React.lazy(() =>
  import("./components/NodeInspectorDrawer").then((m) => ({ default: m.NodeInspectorDrawer }))
);
const NodeRecommendationPanel = React.lazy(() =>
  import("./components/NodeRecommendationPanel").then((m) => ({ default: m.NodeRecommendationPanel }))
);
const OmniPocketModal = React.lazy(() =>
  import("./components/OmniPocketModal").then((m) => ({ default: m.OmniPocketModal }))
);
const TaskCreateModal = React.lazy(() =>
  import("./components/TaskCreateModal").then((m) => ({ default: m.TaskCreateModal }))
);
const EventRecordModal = React.lazy(() =>
  import("./components/EventRecordModal").then((m) => ({ default: m.EventRecordModal }))
);

const VIEW_TITLES: Record<ViewId, string> = {
  today: "今日 · 待办与晨晚规划",
  schedule: "看板 · 甘特 · 日历 · 台账",
  cases: "案件 · 项目全景",
  dossier: "案卷 · 证据档案",
  reports: "工作汇报",
};

const VALID_THEME_IDS = new Set<string>(CASY_THEMES.map((t) => t.id));

function computeDaysRemaining(dueDate: string, todayYmd: string): number | null {
  if (!dueDate || dueDate.length < 10 || !todayYmd || todayYmd.length < 10) return null;
  const dueMs = Date.parse(`${dueDate.slice(0, 10)}T00:00:00Z`);
  const todayMs = Date.parse(`${todayYmd.slice(0, 10)}T00:00:00Z`);
  if (Number.isNaN(dueMs) || Number.isNaN(todayMs)) return null;
  return Math.round((dueMs - todayMs) / 86400_000);
}

export const App: React.FC = () => {
  const [activeView, setActiveView] = useViewMemory<ViewId>("shell.activeView", "today");
  const [sidebarCollapsed, setSidebarCollapsed] = useViewMemory<boolean>("shell.sidebarCollapsed", false);
  const [agentOpen, setAgentOpen] = useState(false);
  const [agentExpanded, setAgentExpanded] = useState(false);
  const [cmdOpen, setCmdOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [createMenuOpen, setCreateMenuOpen] = useState(false);
  const createMenuRef = useRef<HTMLDivElement | null>(null);

  const [inspectingNodeCode, setInspectingNodeCode] = useState<string | null>(null);
  const [dragOverWindow, setDragOverWindow] = useState(false);
  const [dropIntake, setDropIntake] = useState<{
    paths: string[];
    activeIdx: number;
    matterCode?: string;
  } | null>(null);
  const [pocketOpen, setPocketOpen] = useState(false);
  const [pocketPaths, setPocketPaths] = useState<string[]>([]);
  const [pocketNote, setPocketNote] = useState<string>("");
  const [pocketMatter, setPocketMatter] = useState<string | undefined>(undefined);
  const [dadaduckRunningCount, setDadaduckRunningCount] = useState<number>(0);
  const [duckProfilesOpen, setDuckProfilesOpen] = useState<boolean>(false);
  const [caseIntakeOpen, setCaseIntakeOpen] = useState<boolean>(false);
  const caseIntakeOpenRef = useRef(false);
  caseIntakeOpenRef.current = caseIntakeOpen;
  const [caseIntakeSeedText, setCaseIntakeSeedText] = useState<string>("");
  const [taskCreateOpen, setTaskCreateOpen] = useState<boolean>(false);
  const [taskCreatePreset, setTaskCreatePreset] = useState<TaskCreatePreset | null>(null);
  const [eventModalState, setEventModalState] = useState<{
    open: boolean;
    event?: ProcessEvent | null;
    preset?: { matterCode?: string; eventDate?: string; rawText?: string; filePaths?: string[] };
  }>({ open: false });
  const [settingsOpen, setSettingsOpen] = useState<boolean>(false);
  const [settingsInitialTab, setSettingsInitialTab] = useState<SettingsTab>("appearance");
  const [scheduleSubTab, setScheduleSubTab] = useState<"board" | "gantt" | "calendar" | "ledger" | "reports">("board");
  const [reportsPreset, setReportsPreset] = useState<ReportsOpenPreset | null>(null);
  const [previewEgg, setPreviewEgg] = useState<DuckDeliveryEvent | null>(null);
  const externalFileDragRef = useRef(false);

  const [theme, setTheme] = useState<ThemeId>(() => {
    const saved = localStorage.getItem("casy-next-theme");
    return saved && VALID_THEME_IDS.has(saved) ? (saved as ThemeId) : "rice-paper";
  });

  const [dashboard, setDashboard] = useState<DashboardData | null>(null);
  const [rhythm, setRhythm] = useState<TodayRhythm | null>(null);
  const [matters, setMatters] = useState<Matter[]>([]);
  const [nodes, setNodes] = useState<NodeItem[]>([]);
  const [events, setEvents] = useState<ProcessEvent[]>([]);
  const [quickTodos, setQuickTodos] = useState<QuickTodo[]>([]);
  const [dossierEntries, setDossierEntries] = useState<DossierEntry[]>([]);
  const [dossierSummary, setDossierSummary] = useState<DossierSummary | null>(null);
  const [workbenchRevision, setWorkbenchRevision] = useState(0);
  const [procedureBundles, setProcedureBundles] = useState<Record<string, MatterProcedureBundle>>({});
  const [bootError, setBootError] = useState<string | null>(null);
  const [health, setHealth] = useState<EcosystemHealth | null>(null);
  const [feishuStatus, setFeishuStatus] = useState<FeishuConfigStatus | null>(null);
  const [feishuMenuOpen, setFeishuMenuOpen] = useState<boolean>(false);
  const feishuMenuRef = useRef<HTMLDivElement | null>(null);
  const [syncingFeishu, setSyncingFeishu] = useState<"pull" | "push" | null>(null);
  const [feishuDirty, setFeishuDirty] = useState(false);
  const [sandboxStatus, setSandboxStatus] = useState<SandboxStatus | null>(null);
  const [seedingDemo, setSeedingDemo] = useState(false);
  const [updateStatus, setUpdateStatus] = useState<AppUpdateStatus | null>(null);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);
  const [updateInstalling, setUpdateInstalling] = useState(false);

  useOverlayEscape(feishuMenuOpen, () => setFeishuMenuOpen(false));
  useOverlayEscape(createMenuOpen, () => setCreateMenuOpen(false));
  useEffect(() => {
    if (!feishuMenuOpen && !createMenuOpen) return;
    const onMouseDown = (e: MouseEvent) => {
      if (feishuMenuOpen && feishuMenuRef.current && !feishuMenuRef.current.contains(e.target as Node)) {
        setFeishuMenuOpen(false);
      }
      if (createMenuOpen && createMenuRef.current && !createMenuRef.current.contains(e.target as Node)) {
        setCreateMenuOpen(false);
      }
    };
    window.addEventListener("mousedown", onMouseDown);
    return () => window.removeEventListener("mousedown", onMouseDown);
  }, [feishuMenuOpen, createMenuOpen]);
  useOverlayEscape(Boolean(dropIntake && dropIntake.paths.length > 0), () => setDropIntake(null));

  // Cross-view selection navigation
  const [focusedMatter, setFocusedMatter] = useState<string | null>(null);
  const [focusedMatterTab, setFocusedMatterTab] = useState<MatterDetailTab | undefined>(undefined);
  const [dossierMatterFilter, setDossierMatterFilter] = useState<string | undefined>(undefined);
  const [dossierEntryTarget, setDossierEntryTarget] = useState<number | null>(null);
  const [pendingAiPrompt, setPendingAiPrompt] = useState<{ text: string; matterCode?: string } | null>(null);
  const [sealToast, setSealToast] = useState<WaxSealNotification | null>(null);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    localStorage.setItem("casy-next-theme", theme);
  }, [theme]);

  const triggerSeal = useCallback(
    (
      title: string,
      subtitle?: string,
      tone: "oxblood" | "gold" = "oxblood",
      undo?: { label?: string; onUndo: () => void }
    ) => {
      playWaxSealStamp();
      const id = `${Date.now()}-${Math.random()}`;
      setSealToast({
        id,
        title,
        subtitle,
        tone,
        durationMs: undo ? 6200 : 3400,
        undoLabel: undo?.label,
        onUndo: undo?.onUndo,
      });
    },
    []
  );

  const refreshWorkbench = useCallback(async () => {
    setBootError(null);
    try {
      const [d, r, m, n, evs, qtodos, dos, dosSum, bundles] = await Promise.all([
        api.getDashboard(),
        api.getTodayRhythm().catch(() => null),
        api.listMatters({ includeArchived: false }).catch(() => [] as Matter[]),
        api.listNodes({ onlyOpen: false }).catch(() => [] as NodeItem[]),
        api.listEvents(undefined, 600).catch(() => [] as ProcessEvent[]),
        api.quickTodoList(true).catch(() => [] as QuickTodo[]),
        api.dossierList({ sortBy: "evidence", limit: 250 }).catch(() => [] as DossierEntry[]),
        api.dossierSummary().catch(() => null),
        api.listMatterProcedureBundles().catch(() => [] as MatterProcedureBundle[]),
      ]);
      setDashboard(d);
      setRhythm(r);
      setMatters(m);
      setNodes(n);
      setEvents(evs);
      setQuickTodos(qtodos);
      setDossierEntries(dos);
      setDossierSummary(dosSum);
      setWorkbenchRevision((v) => v + 1);
      const bMap: Record<string, MatterProcedureBundle> = {};
      for (const b of bundles) {
        bMap[b.matterCode] = b;
      }
      setProcedureBundles(bMap);
    } catch (e) {
      console.error("Failed to refresh workbench:", e);
      setBootError(String(e));
    }
  }, []);

  const refreshLightweightStats = useCallback(() => {
    void api.getDashboard().then(setDashboard).catch(() => {});
    void api.listMatters({ includeArchived: false }).then(setMatters).catch(() => {});
  }, []);

  const markMutated = useCallback(() => {
    setFeishuDirty(true);
    refreshWorkbench();
  }, [refreshWorkbench]);

  const updateNodeOptimistic = useCallback(
    async (
      nodeCode: string,
      patch: NodeOptimisticPatch
    ): Promise<NodeItem | void> => {
      const todayYmd = dashboard?.today || localTodayYmd();
      let prevSnapshot: NodeItem[] = [];
      setNodes((cur) => {
        prevSnapshot = cur;
        return cur.map((n) => {
          if (n.nodeCode !== nodeCode) return n;
          const nextDue = patch.dueDate ?? n.dueDate;
          const dr = computeDaysRemaining(nextDue, todayYmd);
          const nextStatus = patch.status ?? n.status;
          const nextCert = patch.dateCertainty ?? n.dateCertainty;
          const waiting = nextStatus === "待通知" || nextCert === "待通知";
          return {
            ...n,
            ...patch,
            daysRemaining: dr,
            isOverdue: !waiting && nextStatus !== "已完成" && nextStatus !== "已取消" && dr !== null && dr < 0,
          };
        });
      });
      setFeishuDirty(true);
      try {
        const saved = await api.updateNode(nodeCode, patch);
        setNodes((cur) => cur.map((n) => (n.nodeCode === nodeCode ? saved : n)));
        refreshLightweightStats();
        return saved;
      } catch (e) {
        setNodes(prevSnapshot);
        triggerSeal("保存失败，已自动回滚", String(e), "oxblood");
        throw e;
      }
    },
    [dashboard?.today, refreshLightweightStats, triggerSeal]
  );

  const batchUpdateNodesOptimistic = useCallback(
    async (
      nodeCodes: string[],
      patch: { status?: string; reviewStatus?: string; dueDate?: string; clientVisible?: boolean }
    ) => {
      if (nodeCodes.length === 0) return [];
      const codeSet = new Set(nodeCodes);
      const todayYmd = dashboard?.today || localTodayYmd();
      let prevSnapshot: NodeItem[] = [];
      setNodes((cur) => {
        prevSnapshot = cur;
        return cur.map((n) => {
          if (!codeSet.has(n.nodeCode)) return n;
          const nextDue = patch.dueDate ?? n.dueDate;
          const dr = computeDaysRemaining(nextDue, todayYmd);
          const nextStatus = patch.status ?? n.status;
          return {
            ...n,
            ...patch,
            daysRemaining: dr,
            isOverdue: nextStatus !== "已完成" && nextStatus !== "已取消" && dr !== null && dr < 0,
          };
        });
      });
      setFeishuDirty(true);
      try {
        const saved = await api.batchUpdateNodes({ nodeCodes, ...patch });
        const byCode = new Map(saved.map((x) => [x.nodeCode, x]));
        setNodes((cur) => cur.map((n) => byCode.get(n.nodeCode) ?? n));
        refreshLightweightStats();
        return saved;
      } catch (e) {
        setNodes(prevSnapshot);
        triggerSeal("批量更新失败，已回滚", String(e), "oxblood");
        throw e;
      }
    },
    [dashboard?.today, refreshLightweightStats, triggerSeal]
  );

  const refreshFeishuAndHealth = useCallback(async () => {
    api.checkEcosystemHealth().then(setHealth).catch(() => {});
    api.feishuGetStatus().then(setFeishuStatus).catch(() => {});
    api.getSandboxStatus().then(setSandboxStatus).catch(() => {});
  }, []);

  const handleSeedDemoData = useCallback(async () => {
    if (seedingDemo) return;
    setSeedingDemo(true);
    try {
      const currentStatus = await api.getSandboxStatus().catch(() => sandboxStatus);
      if (!currentStatus?.sandboxMode) {
        await api.setSandboxMode(true);
      }
      const seeded = await api.seedSandboxDemoData();
      await Promise.all([refreshWorkbench(), refreshFeishuAndHealth()]);
      triggerSeal(
        "四轨演示台账已载入（沙盒隔离）",
        `生成 ${seeded.mattersCount} 宗案件 · ${seeded.nodesCount} 项节点 · ${seeded.dossierCount} 份真实格式案卷（已停用飞书远端写入）`,
        "gold"
      );
    } catch (e) {
      triggerSeal("沙盒演示数据载入失败", String(e), "oxblood");
    } finally {
      setSeedingDemo(false);
    }
  }, [seedingDemo, sandboxStatus, refreshWorkbench, refreshFeishuAndHealth, triggerSeal]);

  const handleSeedMegaDossier = useCallback(async () => {
    if (seedingDemo) return;
    setSeedingDemo(true);
    try {
      const currentStatus = await api.getSandboxStatus().catch(() => sandboxStatus);
      if (!currentStatus?.sandboxMode) {
        await api.setSandboxMode(true);
      }
      const count = await api.seedSandboxMegaDossier(1200);
      await Promise.all([refreshWorkbench(), refreshFeishuAndHealth()]);
      triggerSeal(
        `已注入 ${count} 份超大卷宗压测样本（沙盒隔离）`,
        "含多格式文件族、跨案同源、5 级重点标签、冻存批次与模拟离线 NAS 归档根",
        "gold"
      );
    } catch (e) {
      triggerSeal("超大卷宗压测注入失败", String(e), "oxblood");
    } finally {
      setSeedingDemo(false);
    }
  }, [seedingDemo, sandboxStatus, refreshWorkbench, refreshFeishuAndHealth, triggerSeal]);

  useEffect(() => {
    refreshWorkbench();
    void refreshFeishuAndHealth();
  }, [refreshWorkbench, refreshFeishuAndHealth]);

  const checkAppUpdate = useCallback(async (force = false): Promise<AppUpdateStatus | null> => {
    try {
      if (!force) {
        const cfg = await api.appGetUpdateConfig().catch(() => null);
        if (cfg && !cfg.autoCheck) return null;
      }
      const res = await api.appCheckUpdate();
      setUpdateStatus(res);
      return res;
    } catch {
      return null;
    }
  }, []);

  const handleInstallUpdate = useCallback(async () => {
    if (updateInstalling) return;
    setUpdateInstalling(true);
    setUpdateProgress({
      stage: "checking",
      downloadedBytes: 0,
      totalBytes: 0,
      percent: 2,
      message: "正在检查更新包与签名…",
    });
    try {
      const res = await api.appInstallUpdate(true);
      if (!res.willRelaunch) {
        setUpdateInstalling(false);
        setUpdateStatus((prev) => (prev ? { ...prev, hasUpdate: false } : prev));
        triggerSeal(`已更新至 v${res.installedVersion}`, res.message, "gold");
      }
    } catch (e) {
      setUpdateInstalling(false);
      triggerSeal("自动更新失败", String(e), "oxblood");
    }
  }, [updateInstalling, triggerSeal]);

  useEffect(() => {
    let cancelled = false;
    let unsub: (() => void) | undefined;
    void subscribeEvent<UpdateProgressEvent>("app:update-progress", (ev) => {
      if (!cancelled) setUpdateProgress(ev);
    }).then((fn) => {
      if (cancelled) fn();
      else unsub = fn;
    });
    const initTimer = window.setTimeout(() => {
      void checkAppUpdate(false);
    }, 3500);
    const interval = window.setInterval(() => {
      void checkAppUpdate(false);
    }, 4 * 60 * 60 * 1000);
    return () => {
      cancelled = true;
      window.clearTimeout(initTimer);
      window.clearInterval(interval);
      if (unsub) unsub();
    };
  }, [checkAppUpdate]);

  const openFeishuSettings = useCallback(() => {
    setFeishuMenuOpen(false);
    setSettingsInitialTab("feishu");
    setSettingsOpen(true);
  }, []);

  const handleFeishuPull = useCallback(async () => {
    if (syncingFeishu) return;
    setFeishuMenuOpen(false);
    if (sandboxStatus?.sandboxMode) {
      triggerSeal(
        "沙盒隔离保护已拦截",
        "沙盒演练模式下已停用远端飞书同步，仅本地保存",
        "oxblood"
      );
      return;
    }
    try {
      const st = await api.feishuGetStatus();
      setFeishuStatus(st);
      if (!st.canPull) {
        openFeishuSettings();
        triggerSeal("请先配置飞书多维表连接", "填入 App ID、App Secret 与多维表链接即可拉取", "oxblood");
        return;
      }
    } catch {
      openFeishuSettings();
      return;
    }

    setSyncingFeishu("pull");
    try {
      const res = await api.syncFeishuPull();
      setFeishuDirty(false);
      await refreshWorkbench();
      await refreshFeishuAndHealth();
      triggerSeal(
        "已从飞书拉取最新台账",
        `同步案件 ${res.mattersCount} 宗 · 排期节点 ${res.nodesCount} 项`,
        "gold"
      );
    } catch (e) {
      triggerSeal("飞书拉取失败", String(e), "oxblood");
    } finally {
      setSyncingFeishu(null);
    }
  }, [syncingFeishu, sandboxStatus?.sandboxMode, openFeishuSettings, refreshWorkbench, refreshFeishuAndHealth, triggerSeal]);

  const handleFeishuPush = useCallback(async () => {
    if (syncingFeishu) return;
    setFeishuMenuOpen(false);
    if (sandboxStatus?.sandboxMode) {
      triggerSeal(
        "沙盒隔离保护已拦截",
        "沙盒演练模式下已停用远端飞书同步，仅本地保存",
        "oxblood"
      );
      return;
    }
    try {
      const st = await api.feishuGetStatus();
      setFeishuStatus(st);
      if (!st.configured) {
        openFeishuSettings();
        triggerSeal("请先配置飞书应用凭据", "填写 App ID 与 App Secret 后即可推送", "oxblood");
        return;
      }
    } catch {
      openFeishuSettings();
      return;
    }

    setSyncingFeishu("push");
    try {
      const res = await api.syncFeishuPush();
      setFeishuDirty(false);
      await refreshFeishuAndHealth();
      triggerSeal(
        "飞书台账已推送同步",
        `已同步案件 ${res.mattersCount} 宗 · 节点 ${res.nodesCount} 项`,
        "gold"
      );
    } catch (e) {
      triggerSeal("飞书推送失败", String(e), "oxblood");
    } finally {
      setSyncingFeishu(null);
    }
  }, [syncingFeishu, sandboxStatus?.sandboxMode, openFeishuSettings, refreshFeishuAndHealth, triggerSeal]);

  const handleToggleSandbox = useCallback(async () => {
    try {
      const cur = await api.getSandboxStatus().catch(() => sandboxStatus);
      const next = await api.setSandboxMode(!cur?.sandboxMode);
      setSandboxStatus(next);
      await Promise.all([refreshWorkbench(), refreshFeishuAndHealth()]);
      triggerSeal(
        next.sandboxMode ? "已切换至沙盒演练模式" : "已切回正式工作区模式",
        next.sandboxMode ? "已隔离真实数据库并停用远端飞书写入" : "已恢复连接本地工作区数据源",
        "gold"
      );
    } catch (e) {
      triggerSeal("沙盒模式切换失败", String(e), "oxblood");
    }
  }, [sandboxStatus, refreshWorkbench, refreshFeishuAndHealth, triggerSeal]);

  // Global keyboard shortcuts: ⌘K palette, ⌘J AI drawer, ⌘N Task Create, ⌘I Omni-Pocket, ⌘⇧N Case Intake, ⌘\ Sidebar, ⌘, Settings, ⌘⇧S sync Feishu, ⌘1..5 views, ? Shortcut Help
  useEffect(() => {
    const viewOrder: ViewId[] = ["today", "schedule", "cases", "dossier", "reports"];
    const onKey = (e: KeyboardEvent) => {
      if (isImeComposing(e)) return;
      const target = e.target as HTMLElement | null;
      const inEditable =
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable);

      if (!e.metaKey && !e.ctrlKey && !e.altKey && e.key === "?" && !inEditable && !hasOpenOverlay()) {
        e.preventDefault();
        setShortcutsOpen((v) => !v);
        return;
      }
      if (!(e.metaKey || e.ctrlKey)) return;
      const key = e.key.toLowerCase();
      if (key === "k") {
        e.preventDefault();
        setCmdOpen((v) => !v);
      } else if (key === "j") {
        e.preventDefault();
        setAgentOpen((v) => !v);
      } else if (key === "\\") {
        e.preventDefault();
        setSidebarCollapsed((v) => !v);
      } else if (key === ",") {
        e.preventDefault();
        setSettingsOpen((v) => {
          if (!v) setSettingsInitialTab("appearance");
          return !v;
        });
      } else if (e.shiftKey && key === "n") {
        e.preventDefault();
        setCaseIntakeSeedText("");
        setCaseIntakeOpen(true);
      } else if (!e.shiftKey && key === "n") {
        e.preventDefault();
        setTaskCreatePreset(focusedMatter ? { matterCodes: [focusedMatter], mode: "single" } : null);
        setTaskCreateOpen(true);
      } else if (key === "i") {
        e.preventDefault();
        setPocketPaths([]);
        setPocketNote("");
        setPocketMatter(focusedMatter ?? undefined);
        setPocketOpen(true);
      } else if (e.shiftKey && key === "s") {
        e.preventDefault();
        void handleFeishuPush();
      } else if (!e.shiftKey && ["1", "2", "3", "4", "5"].includes(key)) {
        e.preventDefault();
        setActiveView(viewOrder[Number(key) - 1]);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [focusedMatter, handleFeishuPush, setActiveView, setSidebarCollapsed]);

  // Native macOS Drag-and-Drop to open files directly in Omni-Pocket (never hijacks in-app Kanban/Gantt/Cal pointer drags)
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let unlisten: (() => void) | null = null;
    try {
      getCurrentWebview()
        .onDragDropEvent(async (event) => {
          const t = event.payload.type;
          if (t === "enter") {
            const hasPaths = "paths" in event.payload && (event.payload.paths?.length ?? 0) > 0;
            if (hasPaths && !isInternalDragActive() && !caseIntakeOpenRef.current) {
              externalFileDragRef.current = true;
              setDragOverWindow(true);
            }
          } else if (t === "over") {
            if (externalFileDragRef.current && !isInternalDragActive() && !caseIntakeOpenRef.current) {
              setDragOverWindow(true);
            }
          } else if (t === "leave") {
            externalFileDragRef.current = false;
            setDragOverWindow(false);
          } else if (t === "drop") {
            externalFileDragRef.current = false;
            setDragOverWindow(false);
            if (isInternalDragActive() || caseIntakeOpenRef.current) return;
            const paths = event.payload.paths ?? [];
            if (paths.length === 0) return;
            const targetMatter =
              activeView === "cases" && focusedMatter
                ? focusedMatter
                : activeView === "dossier" && dossierMatterFilter
                ? dossierMatterFilter
                : undefined;
            setPocketPaths(paths);
            setPocketNote("");
            setPocketMatter(targetMatter);
            setPocketOpen(true);
          }
        })
        .then((fn) => {
          unlisten = fn;
        })
        .catch(() => {});
    } catch {
      // Non-Tauri browser preview safe no-op
    }
    return () => {
      if (unlisten) unlisten();
    };
  }, [activeView, focusedMatter, dossierMatterFilter]);

  const handleSubmitCourtSms = useCallback(
    async (rawSms: string) => {
      try {
        const res = await api.dadaduckParseAndEnqueue(rawSms);
        await api.dadaduckStartQueue();
        triggerSeal(
          "已加入后台取件队列",
          res.added.length > 0
            ? `已加入 ${res.added.length} 条送达链接，取回完成后将提示`
            : res.skippedDuplicates > 0
            ? "该送达链接已在取件队列，正在核对最新状态"
            : "已交由送达引擎检查下载",
          "gold"
        );
      } catch (e) {
        triggerSeal("送达取件启动失败", String(e), "oxblood");
      }
    },
    [triggerSeal]
  );

  const handleCompleteNodeWithUndo = useCallback(
    async (node: NodeItem, note?: string) => {
      const snapshot = {
        nodeCode: node.nodeCode,
        status: node.status,
        reviewStatus: node.reviewStatus,
        progressPct: node.progressPct,
        progressNote: node.progressNote,
      };
      let prevNodes: NodeItem[] = [];
      setNodes((cur) => {
        prevNodes = cur;
        return cur.map((n) =>
          n.nodeCode === node.nodeCode
            ? { ...n, status: "已完成", reviewStatus: "✅ 已核对", progressPct: 100, isOverdue: false }
            : n
        );
      });
      setFeishuDirty(true);
      try {
        await api.completeNodes([node.nodeCode], note);
        playCheckChime();
        refreshLightweightStats();
        triggerSeal("已标记完成", `${node.nodeCode} · ${node.title}`, "oxblood", {
          label: "撤销完成",
          onUndo: async () => {
            try {
              await updateNodeOptimistic(snapshot.nodeCode, {
                status: snapshot.status,
                reviewStatus: snapshot.reviewStatus,
                progressPct: snapshot.progressPct,
                progressNote: snapshot.progressNote,
              });
            } catch (err) {
              triggerSeal("撤销完成失败", String(err), "oxblood");
            }
          },
        });
      } catch (e) {
        setNodes(prevNodes);
        triggerSeal("标记完成失败，已回滚", String(e), "oxblood");
      }
    },
    [refreshLightweightStats, triggerSeal, updateNodeOptimistic]
  );

  const inspectingNode = useMemo(
    () => (inspectingNodeCode ? nodes.find((n) => n.nodeCode === inspectingNodeCode) ?? null : null),
    [inspectingNodeCode, nodes]
  );

  const handleAskAi = (prompt: string, matterCode?: string) => {
    setAgentOpen(true);
    setPendingAiPrompt({ text: prompt, matterCode });
  };

  const handleOpenMatter = (mc: string, initialTab?: MatterDetailTab) => {
    setFocusedMatter(mc);
    setFocusedMatterTab(initialTab);
    setActiveView("cases");
  };

  const handleJumpToDossier = (mc: string, entryId?: number) => {
    setDossierMatterFilter(mc);
    setDossierEntryTarget(entryId ?? null);
    setActiveView("dossier");
  };

  const handleOpenPocket = useCallback(
    (paths: string[] = [], matterCode?: string, note = "") => {
      setPocketPaths(paths);
      setPocketMatter(matterCode ?? (focusedMatter || undefined));
      setPocketNote(note);
      setPocketOpen(true);
    },
    [focusedMatter]
  );

  const handleOpenQuickCapture = (matterCode?: string) => {
    handleOpenPocket([], matterCode);
  };

  const handleOpenCaseIntake = useCallback((seedText = "") => {
    setCaseIntakeSeedText(seedText);
    setCaseIntakeOpen(true);
  }, []);

  const handleOpenTaskCreate = useCallback(
    (preset?: TaskCreatePreset) => {
      setTaskCreatePreset(
        preset ?? (focusedMatter ? { matterCodes: [focusedMatter], mode: "single" } : null)
      );
      setTaskCreateOpen(true);
    },
    [focusedMatter]
  );

  const handleOpenEventModal = useCallback(
    (opts?: {
      event?: ProcessEvent | null;
      matterCode?: string;
      eventDate?: string;
      rawText?: string;
      filePaths?: string[];
    }) => {
      setEventModalState({
        open: true,
        event: opts?.event ?? null,
        preset: {
          matterCode: opts?.matterCode ?? (focusedMatter || undefined),
          eventDate: opts?.eventDate,
          rawText: opts?.rawText,
          filePaths: opts?.filePaths,
        },
      });
    },
    [focusedMatter]
  );

  const handleToggleQuickTodo = useCallback(
    async (id: number, done: boolean) => {
      const updated = await api.quickTodoToggle(id, done);
      setQuickTodos((prev) => prev.map((t) => (t.id === id ? updated : t)));
      if (done) playCheckChime();
      void refreshWorkbench();
      return updated;
    },
    [refreshWorkbench]
  );

  const handleCreateQuickTodo = useCallback(
    async (title: string, matterCode = "", dueDate = "") => {
      const created = await api.quickTodoCreate(title, matterCode, dueDate);
      setQuickTodos((prev) => [created, ...prev]);
      void refreshWorkbench();
      return created;
    },
    [refreshWorkbench]
  );

  const handleUpdateQuickTodo = useCallback(
    async (id: number, patch: { title?: string; matterCode?: string; dueDate?: string }) => {
      const updated = await api.quickTodoUpdate(id, patch);
      setQuickTodos((prev) => prev.map((t) => (t.id === id ? updated : t)));
      void refreshWorkbench();
      return updated;
    },
    [refreshWorkbench]
  );

  const handleDeleteQuickTodo = useCallback(
    async (id: number) => {
      await api.quickTodoDelete(id);
      setQuickTodos((prev) => prev.filter((t) => t.id !== id));
      void refreshWorkbench();
    },
    [refreshWorkbench]
  );

  const handlePromoteTodoToNode = useCallback(
    async (
      todo: QuickTodo,
      patch?: { status?: string; dueDate?: string; nodeKind?: string }
    ) => {
      const mc = todo.matterCode?.trim() || focusedMatter || matters[0]?.matterCode || "";
      if (!mc) {
        triggerSeal("请先选择所属案件", "待办转为正式节点需要关联案件", "oxblood");
        return;
      }
      const targetDue = patch?.dueDate ?? (todo.dueDate || "");
      const created = await api.createNode({
        matterCode: mc,
        title: todo.title,
        nodeKind: patch?.nodeKind ?? "内部任务",
        dateCertainty: targetDue ? "内部目标" : "预计窗口",
        dueDate: targetDue || undefined,
        status: patch?.status ?? "未开始",
        sourceRef: `轻量待办 #${todo.id}`,
      });
      await handleToggleQuickTodo(todo.id, true);
      markMutated();
      triggerSeal("待办已转为正式节点", `${created.nodeCode} · ${created.title}`, "gold");
      return created;
    },
    [focusedMatter, matters, handleToggleQuickTodo, markMutated, triggerSeal]
  );

  const handlePromoteEventToNode = useCallback(
    async (ev: ProcessEvent, dueDate?: string, nodeKind?: string) => {
      const created = await api.promoteEventToNode(
        ev.id,
        dueDate || ev.eventDate || localTodayYmd(),
        nodeKind || (ev.category === "送达/官文" ? "法定期限" : "内部任务")
      );
      markMutated();
      triggerSeal("已转为正式节点", `${created.nodeCode} · ${created.title}`, "gold");
      return created;
    },
    [markMutated, triggerSeal]
  );

  const handleOpenReports = useCallback((preset?: ReportsOpenPreset) => {
    setReportsPreset(preset ? { ...preset } : null);
    setActiveView("reports");
  }, []);

  const handlePreviewDuckEgg = useCallback(() => {
    playDuckDeliveryChime();
    setPreviewEgg({
      id: `demo-${Date.now()}`,
      taskId: "demo-preview",
      caseNumber: "（2026）示例知民初001号（演示）",
      courtName: "示例知识产权法院",
      docCount: 2,
      savedPaths: [],
      fileNames: ["虚构演示案_开庭传票.pdf", "虚构演示案_举证通知书.pdf"],
    });
  }, []);

  return (
    <div style={{ display: "flex", width: "100%", height: "100%", overflow: "hidden", position: "relative" }}>
      <Sidebar
        activeView={activeView}
        onSelectView={setActiveView}
        collapsed={sidebarCollapsed}
        onToggleCollapse={() => setSidebarCollapsed((v) => !v)}
        theme={theme}
        onChangeTheme={setTheme}
        health={health}
        sandboxMode={Boolean(sandboxStatus?.sandboxMode)}
        onOpenSandbox={() => {
          setSettingsInitialTab("sandbox");
          setSettingsOpen(true);
        }}
        urgentCount={dashboard?.kpis.near14dCount}
        dossierCount={dossierSummary?.totalCount ?? dossierEntries.length}
        updateStatus={updateStatus}
        updateProgress={updateProgress}
        updateInstalling={updateInstalling}
        onInstallUpdate={() => void handleInstallUpdate()}
        onOpenUpdateSettings={() => {
          setSettingsInitialTab("update");
          setSettingsOpen(true);
        }}
        onOpenSettings={() => {
          setSettingsInitialTab("appearance");
          setSettingsOpen(true);
        }}
      />

      {/* Main Content */}
      <div style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", height: "100%" }}>
        {/* Slim Linear-grade Topbar (48px) */}
        <header className="casy-topbar-slim paper-grain-surface">
          <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 0, flex: "1 1 auto" }}>
            <span style={{ fontWeight: 700, fontSize: 14, color: "var(--c-text-heading)", whiteSpace: "nowrap", flexShrink: 0 }}>
              {VIEW_TITLES[activeView]}
            </span>
            <button
              type="button"
              className="btn-secondary"
              style={{
                width: "100%",
                maxWidth: 260,
                minWidth: 0,
                padding: "4px 10px",
                justifyContent: "space-between",
                color: "var(--c-text-secondary)",
                fontSize: 12,
              }}
              onClick={() => setCmdOpen(true)}
            >
              <span style={{ display: "flex", alignItems: "center", gap: 6, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                <Command size={12} style={{ flexShrink: 0 }} />
                <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>搜案号、节点、证据、AI…</span>
              </span>
              <span className="kbd-cap" style={{ flexShrink: 0 }}>⌘K</span>
            </button>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
            <div ref={createMenuRef} style={{ position: "relative", display: "inline-flex" }}>
              <button
                type="button"
                className="btn-primary"
                style={{
                  borderTopRightRadius: 0,
                  borderBottomRightRadius: 0,
                  padding: "5px 11px",
                  fontSize: 12,
                }}
                onClick={() => handleOpenTaskCreate({ mode: "single" })}
                title="新建案件任务 / 粘贴邮件拆多条排期 (⌘N)"
              >
                <ListPlus size={13} /> + 新建 <span className="kbd-cap" style={{ borderColor: "transparent", background: "color-mix(in srgb, var(--c-primary-contrast) 16%, transparent)", color: "inherit" }}>⌘N</span>
              </button>
              <button
                type="button"
                className="btn-primary"
                style={{
                  borderTopLeftRadius: 0,
                  borderBottomLeftRadius: 0,
                  borderLeft: "1px solid color-mix(in srgb, var(--c-primary-contrast) 24%, transparent)",
                  padding: "5px 6px",
                }}
                onClick={() => setCreateMenuOpen((v) => !v)}
                aria-label="更多新建入口"
              >
                <ChevronDown size={13} />
              </button>
              {createMenuOpen && (
                <div
                  className="ui-card casy-popover"
                  data-state="open"
                  style={{
                    position: "absolute",
                    right: 0,
                    top: "calc(100% + 6px)",
                    width: 240,
                    padding: 6,
                    zIndex: 65,
                    boxShadow: "var(--c-shadow-pop)",
                    display: "flex",
                    flexDirection: "column",
                    gap: 2,
                  }}
                >
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ justifyContent: "space-between", padding: "7px 10px", fontSize: 12.5 }}
                    onClick={() => {
                      setCreateMenuOpen(false);
                      handleOpenTaskCreate({ mode: "single" });
                    }}
                  >
                    <span style={{ display: "inline-flex", alignItems: "center", gap: 7 }}><ListPlus size={13} /> 新建排期任务</span>
                    <span className="kbd-cap">⌘N</span>
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ justifyContent: "flex-start", padding: "7px 10px", fontSize: 12.5, gap: 7 }}
                    onClick={() => {
                      setCreateMenuOpen(false);
                      handleOpenTaskCreate({ mode: "extract" });
                    }}
                  >
                    <Sparkles size={13} style={{ color: "var(--c-primary)" }} /> 粘贴通知 / 文本拆多任务
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ justifyContent: "flex-start", padding: "7px 10px", fontSize: 12.5, gap: 7 }}
                    onClick={() => {
                      setCreateMenuOpen(false);
                      handleOpenEventModal();
                    }}
                  >
                    <FileText size={13} style={{ color: "var(--c-accent)" }} /> 记录过程事件
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ justifyContent: "space-between", padding: "7px 10px", fontSize: 12.5 }}
                    onClick={() => {
                      setCreateMenuOpen(false);
                      handleOpenCaseIntake("");
                    }}
                  >
                    <span style={{ display: "inline-flex", alignItems: "center", gap: 7 }}><FolderPlus size={13} /> 新建案件</span>
                    <span className="kbd-cap">⌘⇧N</span>
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ justifyContent: "space-between", padding: "7px 10px", fontSize: 12.5 }}
                    onClick={() => {
                      setCreateMenuOpen(false);
                      handleOpenPocket([]);
                    }}
                  >
                    <span style={{ display: "inline-flex", alignItems: "center", gap: 7 }}><Inbox size={13} /> 大口袋 / 12368</span>
                    <span className="kbd-cap">⌘I</span>
                  </button>
                </div>
              )}
            </div>

            <button
              type="button"
              className="btn-secondary"
              style={{ padding: "5px 9px", fontSize: 12 }}
              onClick={() => handleOpenPocket([])}
              title="大口袋：归档文件 / 随手记 / 12368 取件 (⌘I)"
            >
              <Inbox size={13} /> 大口袋
            </button>
            <div ref={feishuMenuRef} style={{ position: "relative" }}>
              <button
                type="button"
                className="btn-secondary"
                style={{
                  borderColor: feishuDirty ? "var(--c-warning)" : undefined,
                  background: feishuDirty ? "var(--c-warning-light)" : undefined,
                }}
                onClick={() => setFeishuMenuOpen((v) => !v)}
                disabled={syncingFeishu !== null}
                title="飞书多维表双向同步（Pull 拉取 / Push 推送 · 设置）"
              >
                <span
                  style={{
                    width: 7,
                    height: 7,
                    borderRadius: "50%",
                    background: feishuDirty
                      ? "var(--c-warning)"
                      : feishuStatus?.configured
                      ? "var(--c-success)"
                      : "var(--c-border-strong)",
                    display: "inline-block",
                  }}
                />
                {syncingFeishu === "pull" ? <DownloadCloud size={14} /> : <UploadCloud size={14} />}
                {syncingFeishu === "pull"
                  ? "拉取中..."
                  : syncingFeishu === "push"
                  ? "推送中..."
                  : feishuDirty
                  ? "飞书同步 (待推送)"
                  : "飞书同步"}
                <ChevronDown size={12} />
              </button>

              {feishuMenuOpen && (
                <div
                  className="ui-card casy-popover"
                  style={{
                    position: "absolute",
                    right: 0,
                    top: "calc(100% + 6px)",
                    width: 280,
                    padding: 6,
                    zIndex: 60,
                    boxShadow: "var(--c-shadow-pop)",
                    display: "flex",
                    flexDirection: "column",
                    gap: 2,
                  }}
                >
                    <div
                      style={{
                        padding: "6px 10px 8px",
                        borderBottom: "1px solid var(--c-border-light)",
                        display: "flex",
                        justifyContent: "space-between",
                        alignItems: "center",
                        fontSize: 11.5,
                        color: "var(--c-text-secondary)",
                      }}
                    >
                      <span>
                        {feishuStatus?.configured
                          ? feishuStatus.appToken
                            ? "已连接飞书多维表"
                            : "已配应用 · 待绑表"
                          : "未配置飞书连接"}
                      </span>
                      {feishuStatus?.appUrl && (
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: "2px 6px", fontSize: 11 }}
                          onClick={() => {
                            setFeishuMenuOpen(false);
                            void api.dadaduckOpenExternalUrl(feishuStatus.appUrl).catch(() => {});
                          }}
                        >
                          <ExternalLink size={11} /> 打开网页表
                        </button>
                      )}
                    </div>

                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ justifyContent: "flex-start", padding: "8px 10px", textAlign: "left" }}
                      onClick={() => void handleFeishuPull()}
                    >
                      <DownloadCloud size={14} style={{ color: "var(--c-primary)", flexShrink: 0 }} />
                      <div style={{ display: "flex", flexDirection: "column", gap: 1 }}>
                        <span style={{ fontWeight: 600, fontSize: 12.5 }}>从飞书拉取最新台账 (Pull)</span>
                        <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                          {feishuStatus?.lastPullAt
                            ? `上次：${feishuStatus.lastPullAt.slice(0, 16).replace("T", " ")}`
                            : "同步云端案件与节点到本机"}
                        </span>
                      </div>
                    </button>

                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ justifyContent: "flex-start", padding: "8px 10px", textAlign: "left" }}
                      onClick={() => void handleFeishuPush()}
                    >
                      <UploadCloud size={14} style={{ color: "var(--c-primary)", flexShrink: 0 }} />
                      <div style={{ display: "flex", flexDirection: "column", gap: 1 }}>
                        <span style={{ fontWeight: 600, fontSize: 12.5 }}>推送本机改动至飞书 (Push · ⌘⇧S)</span>
                        <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                          {feishuStatus?.lastPushAt
                            ? `上次：${feishuStatus.lastPushAt.slice(0, 16).replace("T", " ")}`
                            : "写入案件、排期节点与联系人"}
                        </span>
                      </div>
                    </button>

                    <button
                      type="button"
                      className="btn-ghost"
                      style={{
                        justifyContent: "flex-start",
                        padding: "8px 10px",
                        borderTop: "1px solid var(--c-border-light)",
                        marginTop: 2,
                      }}
                      onClick={openFeishuSettings}
                    >
                      <Settings size={14} style={{ color: "var(--c-text-secondary)" }} />
                      <span style={{ fontSize: 12.5 }}>飞书连接与密钥设置…</span>
                    </button>
                  </div>
              )}
            </div>
            <button
              type="button"
              className={agentOpen ? "btn-primary" : "btn-secondary"}
              style={{ padding: "5px 10px", fontSize: 12 }}
              onClick={() => setAgentOpen((v) => !v)}
              title="打开/收起右侧 AI 副驾 (⌘J)"
            >
              <Bot size={13} /> AI 副驾 <span className="kbd-cap" style={{ borderColor: "transparent" }}>⌘J</span>
            </button>
            <button
              type="button"
              className="btn-ghost"
              style={{ padding: "5px 7px" }}
              onClick={() => setShortcutsOpen(true)}
              title="全部键盘快捷键 (?)"
              aria-label="快捷键指南"
            >
              <Keyboard size={14} />
            </button>
          </div>
        </header>

        {/* Scrollable Stage */}
        <main
          className="paper-grain-surface"
          style={{
            flex: 1,
            overflowY: "auto",
            padding: "20px 24px 32px",
            background: "var(--c-bg-page)",
          }}
        >
          <div key={activeView} className="casy-view-stage">
            {activeView === "today" && (
              <TodayView
                data={dashboard}
                rhythm={rhythm}
                matters={matters}
                nodes={nodes}
                events={events}
                dossierEntries={dossierEntries}
                dossierSummary={dossierSummary}
                procedureBundles={procedureBundles}
                bootError={bootError}
                sandboxMode={Boolean(sandboxStatus?.sandboxMode)}
                seedingDemo={seedingDemo}
                onSeedDemoData={() => void handleSeedDemoData()}
                onRefresh={refreshWorkbench}
                onMutated={markMutated}
                onUpdateNodeOptimistic={updateNodeOptimistic}
                onOpenMatter={handleOpenMatter}
                onJumpToDossier={(mc) => handleJumpToDossier(mc)}
                onInspectNode={(code) => setInspectingNodeCode(code)}
                onCompleteNode={handleCompleteNodeWithUndo}
                onOpenQuickCapture={handleOpenQuickCapture}
                onOpenCaseIntake={handleOpenCaseIntake}
                onOpenPocket={(paths, mc, note) => handleOpenPocket(paths ?? [], mc, note ?? "")}
                onPullFromFeishu={() => void handleFeishuPull()}
                onSubmittedCourtSms={handleSubmitCourtSms}
                onAskAi={handleAskAi}
                onTriggerSeal={triggerSeal}
                onOpenTaskCreate={handleOpenTaskCreate}
                onOpenEventModal={handleOpenEventModal}
                onOpenReports={handleOpenReports}
              />
            )}
            <Suspense fallback={<div style={{ padding: 28, fontSize: 13, color: "var(--c-text-secondary)" }}>加载工作区…</div>}>
              {activeView === "cases" && (
                <CasesView
                  matters={matters}
                  nodes={nodes}
                  quickTodos={quickTodos}
                  dossierEntries={dossierEntries}
                  procedureBundles={procedureBundles}
                  initialMatterCode={focusedMatter}
                  initialTab={focusedMatterTab}
                  onRefresh={refreshWorkbench}
                  onMutated={markMutated}
                  onUpdateNodeOptimistic={updateNodeOptimistic}
                  onToggleQuickTodo={handleToggleQuickTodo}
                  onCreateQuickTodo={handleCreateQuickTodo}
                  onPromoteTodoToNode={handlePromoteTodoToNode}
                  onPromoteEventToNode={handlePromoteEventToNode}
                  onJumpToDossier={handleJumpToDossier}
                  onInspectNode={(code) => setInspectingNodeCode(code)}
                  onCompleteNode={handleCompleteNodeWithUndo}
                  onOpenQuickCapture={handleOpenQuickCapture}
                  onOpenCaseIntake={handleOpenCaseIntake}
                  onOpenTaskCreate={handleOpenTaskCreate}
                  onOpenPocket={(paths, mc, note) => handleOpenPocket(paths ?? [], mc, note ?? "")}
                  onOpenEventModal={handleOpenEventModal}
                  onAskAi={handleAskAi}
                  onTriggerSeal={triggerSeal}
                />
              )}
              {activeView === "dossier" && (
                <DossierView
                  matters={matters}
                  nodes={nodes}
                  initialMatterFilter={dossierMatterFilter}
                  initialEntryId={dossierEntryTarget}
                  refreshRevision={workbenchRevision}
                  sandboxMode={Boolean(sandboxStatus?.sandboxMode)}
                  seedingMega={seedingDemo}
                  onSeedMegaDossier={() => void handleSeedMegaDossier()}
                  onRefreshWorkbench={refreshWorkbench}
                  onMutated={markMutated}
                  onInspectNode={(code) => setInspectingNodeCode(code)}
                  onAskAi={handleAskAi}
                  onTriggerSeal={triggerSeal}
                  onOpenPocket={(paths, matterCode) =>
                    handleOpenPocket(paths ?? [], matterCode ?? (dossierMatterFilter || undefined))
                  }
                />
              )}
              {activeView === "schedule" && (
                <ScheduleView
                  nodes={nodes}
                  matters={matters}
                  events={events}
                  quickTodos={quickTodos}
                  today={dashboard?.today || localTodayYmd()}
                  initialSubTab={scheduleSubTab}
                  theme={theme}
                  onChangeTheme={setTheme}
                  onRefresh={refreshWorkbench}
                  onMutated={markMutated}
                  onUpdateNodeOptimistic={updateNodeOptimistic}
                  onBatchUpdateNodesOptimistic={batchUpdateNodesOptimistic}
                  onOpenMatter={handleOpenMatter}
                  onInspectNode={(code) => setInspectingNodeCode(code)}
                  onCompleteNode={handleCompleteNodeWithUndo}
                  onOpenQuickCapture={handleOpenQuickCapture}
                  onOpenTaskCreate={handleOpenTaskCreate}
                  onOpenEventModal={handleOpenEventModal}
                  onToggleQuickTodo={handleToggleQuickTodo}
                  onCreateQuickTodo={handleCreateQuickTodo}
                  onUpdateQuickTodo={handleUpdateQuickTodo}
                  onDeleteQuickTodo={handleDeleteQuickTodo}
                  onOpenReports={handleOpenReports}
                  onTriggerSeal={triggerSeal}
                />
              )}
              {activeView === "reports" && (
                <ReportsView
                  matters={matters}
                  nodes={nodes}
                  today={dashboard?.today || localTodayYmd()}
                  preset={reportsPreset}
                  theme={theme}
                  onChangeTheme={setTheme}
                  onTriggerSeal={triggerSeal}
                />
              )}
            </Suspense>
          </div>
        </main>
      </div>

      {/* Right Dockable AI Agent Drawer */}
      <Suspense fallback={null}>
        <AgentDrawer
          open={agentOpen}
          expanded={agentExpanded}
          onToggleExpand={() => setAgentExpanded((v) => !v)}
          onClose={() => setAgentOpen(false)}
          activeMatterContext={focusedMatter}
          pendingPrompt={pendingAiPrompt}
          onConsumePendingPrompt={() => setPendingAiPrompt(null)}
          onWorkbenchMutated={markMutated}
          matters={matters}
          nodes={nodes}
          dossierEntries={dossierEntries}
          onOpenMatter={handleOpenMatter}
          onInspectNode={(code) => setInspectingNodeCode(code)}
          onOpenTaskCreate={handleOpenTaskCreate}
          onOpenReports={handleOpenReports}
          onOpenAiSettings={() => {
            setSettingsInitialTab("ai");
            setSettingsOpen(true);
          }}
        />
      </Suspense>

      <Suspense fallback={null}>
        <CaseIntakeModal
          open={caseIntakeOpen}
          matters={matters}
          initialText={caseIntakeSeedText}
          onClose={() => setCaseIntakeOpen(false)}
          onCreated={(res) => {
            markMutated();
            setFocusedMatter(res.matter.matterCode);
            setActiveView("cases");
          }}
          onTriggerSeal={triggerSeal}
        />
        <SettingsModal
          open={settingsOpen}
          initialTab={settingsInitialTab}
          onClose={() => setSettingsOpen(false)}
          matters={matters}
          theme={theme}
          onChangeTheme={setTheme}
          sandboxStatus={sandboxStatus}
          seedingDemo={seedingDemo}
          onSeedDemoData={handleSeedDemoData}
          onSeedMegaDossier={handleSeedMegaDossier}
          onMutated={markMutated}
          onRefreshWorkbench={() => {
            void refreshWorkbench();
            void refreshFeishuAndHealth();
          }}
          onOpenDuckProfiles={() => setDuckProfilesOpen(true)}
          onPreviewDuckEgg={handlePreviewDuckEgg}
          onTriggerSeal={triggerSeal}
          updateStatus={updateStatus}
          updateProgress={updateProgress}
          updateInstalling={updateInstalling}
          onCheckUpdate={() => checkAppUpdate(true)}
          onInstallUpdate={handleInstallUpdate}
          onUpdateStatusChange={setUpdateStatus}
        />
      </Suspense>

      {/* Global Slide-over Node Inspector Drawer */}
      <Suspense fallback={null}>
        <NodeInspectorDrawer
          node={inspectingNode}
          allNodes={nodes}
          dossierEntries={dossierEntries}
          onClose={() => setInspectingNodeCode(null)}
          onSaved={markMutated}
          onOpenMatter={handleOpenMatter}
          onJumpToDossier={handleJumpToDossier}
          onSelectNode={(code) => setInspectingNodeCode(code)}
          onCompleteWithUndo={(n) => handleCompleteNodeWithUndo(n, "节点详情标记完成")}
          onDeleted={(code) => {
            markMutated();
            triggerSeal("节点已删除", code, "oxblood");
          }}
        />

        <CommandPalette
          open={cmdOpen}
          onClose={() => setCmdOpen(false)}
          matters={matters}
          nodes={nodes}
          dossierEntries={dossierEntries}
          onNavigateView={setActiveView}
          onOpenMatter={handleOpenMatter}
          onInspectNode={(code) => setInspectingNodeCode(code)}
          onOpenPocket={() => handleOpenPocket([])}
          onOpenCaseIntake={() => handleOpenCaseIntake("")}
          onOpenTaskCreate={(mode) => handleOpenTaskCreate({ mode: mode ?? "single" })}
          onOpenEventCreate={() => handleOpenEventModal()}
          onOpenSettings={() => {
            setSettingsInitialTab("appearance");
            setSettingsOpen(true);
          }}
          onOpenAiSettings={() => {
            setSettingsInitialTab("ai");
            setSettingsOpen(true);
          }}
          onOpenReportsTab={() => handleOpenReports({ tab: "pro" })}
          onOpenScheduleTab={(tab) => {
            setScheduleSubTab(tab);
            setActiveView("schedule");
          }}
          onSelectDossierEntry={(id) => {
            setDossierMatterFilter(undefined);
            setDossierEntryTarget(id);
          }}
          onChangeTheme={setTheme}
          onAskAi={(q) => handleAskAi(q)}
          onFeishuPush={() => void handleFeishuPush()}
          onToggleSandbox={() => void handleToggleSandbox()}
        />
      </Suspense>

      {/* Global macOS Native Drag & Drop Overlay */}
      {dragOverWindow && (
        <div
          style={{
            position: "fixed",
            inset: 14,
            zIndex: 105,
            borderRadius: 18,
            border: "2.5px dashed var(--c-primary)",
            background: "color-mix(in srgb, var(--c-bg-elevated) 88%, transparent)",
            backdropFilter: "blur(8px)",
            display: "flex",
            flexDirection: "column",
            alignItems: "center",
            justifyContent: "center",
            gap: 10,
            pointerEvents: "none",
          }}
        >
          <FolderPlus size={44} style={{ color: "var(--c-primary)" }} />
          <div className="font-serif-sc" style={{ fontSize: 22, fontWeight: 600, color: "var(--c-primary)" }}>
            松开鼠标 · 送入 Casy 大口袋
          </div>
          <div style={{ fontSize: 13, color: "var(--c-text-secondary)" }}>
            自动识别案件与文书要素，本地安全保存并支持一键撤回
          </div>
        </div>
      )}

      {/* Drop-Intake Smart Node Recommender Modal */}
      {dropIntake && dropIntake.paths.length > 0 && (
        <div
          onClick={() => setDropIntake(null)}
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 102,
            background: "var(--c-overlay)",
            display: "flex",
            justifyContent: "center",
            alignItems: "center",
            padding: 20,
          }}
        >
          <div
            className="ui-card casy-dialog"
            data-state="open"
            onClick={(e) => e.stopPropagation()}
            style={{
              width: "min(900px, 94vw)",
              maxHeight: "90vh",
              display: "flex",
              flexDirection: "column",
              overflow: "hidden",
            }}
          >
            <div
              style={{
                padding: "12px 16px",
                borderBottom: "1px solid var(--c-border-light)",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 10,
              }}
            >
              <div>
                <strong style={{ fontSize: 14.5 }}>
                  拖入文件已入卷 · 推荐排期节点（共 {dropIntake.paths.length} 份）
                </strong>
                <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginTop: 2 }}>
                  已按文书内容与法定期间规则生成排期建议，可采纳或点击右上角稍后处理
                </div>
              </div>
              <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={() => setDropIntake(null)}>
                <X size={13} /> 稍后处理
              </button>
            </div>
            {dropIntake.paths.length > 1 && (
              <div
                style={{
                  padding: "8px 16px",
                  borderBottom: "1px solid var(--c-border-light)",
                  display: "flex",
                  gap: 6,
                  flexWrap: "wrap",
                  background: "var(--c-bg-page)",
                }}
              >
                {dropIntake.paths.map((p, idx) => {
                  const name = p.split("/").pop() || p;
                  return (
                    <button
                      key={p}
                      type="button"
                      className={idx === dropIntake.activeIdx ? "pill-btn is-active" : "pill-btn"}
                      style={{ fontSize: 11.5, padding: "2px 9px" }}
                      onClick={() => setDropIntake({ ...dropIntake, activeIdx: idx })}
                    >
                      {idx + 1}. {name}
                    </button>
                  );
                })}
              </div>
            )}
            <div style={{ padding: 16, overflowY: "auto" }}>
              <Suspense fallback={<div style={{ padding: 20, fontSize: 12.5, color: "var(--c-text-secondary)" }}>加载推荐引擎…</div>}>
                <NodeRecommendationPanel
                  request={{
                    mode: "dossier_entry",
                    filePath: dropIntake.paths[dropIntake.activeIdx],
                    matterCode: dropIntake.matterCode,
                  }}
                  matters={matters}
                  onClose={() => setDropIntake(null)}
                  onMatterCreated={() => markMutated()}
                  onAdopted={(res) => {
                    markMutated();
                    triggerSeal(
                      `已采纳 ${res.createdNodes.length} 个排期节点`,
                      dropIntake.paths[dropIntake.activeIdx].split("/").pop(),
                      "gold"
                    );
                    if (dropIntake.activeIdx + 1 < dropIntake.paths.length) {
                      setDropIntake({ ...dropIntake, activeIdx: dropIntake.activeIdx + 1 });
                    } else {
                      setDropIntake(null);
                    }
                  }}
                />
              </Suspense>
            </div>
          </div>
        </div>
      )}

      <Suspense fallback={null}>
        <OmniPocketModal
          open={pocketOpen}
          initialPaths={pocketPaths}
          initialNote={pocketNote}
          defaultMatterCode={pocketMatter}
          matters={matters}
          dadaduckRunningCount={dadaduckRunningCount}
          onClose={() => setPocketOpen(false)}
          onMutated={markMutated}
          onRefreshWorkbench={refreshWorkbench}
          onTriggerSeal={triggerSeal}
          onSubmittedCourtSms={handleSubmitCourtSms}
          onOpenRecommenderForCommitted={(filePath, matterCode) => {
            setDropIntake({ paths: [filePath], activeIdx: 0, matterCode });
          }}
          onOpenProfilesPreset={() => setDuckProfilesOpen(true)}
          onOpenTaskCreate={handleOpenTaskCreate}
          onOpenMatter={handleOpenMatter}
        />

        <TaskCreateModal
          open={taskCreateOpen}
          matters={matters}
          preset={taskCreatePreset}
          onClose={() => setTaskCreateOpen(false)}
          onMatterCreated={() => {
            markMutated();
          }}
          onCreated={() => {
            markMutated();
          }}
          onTriggerSeal={triggerSeal}
        />

        <EventRecordModal
          open={eventModalState.open}
          matters={matters}
          initialEvent={eventModalState.event}
          preset={eventModalState.preset}
          onClose={() => setEventModalState({ open: false })}
          onMatterCreated={() => {
            markMutated();
          }}
          onSaved={() => {
            markMutated();
          }}
          onInspectNode={(code) => setInspectingNodeCode(code)}
          onTriggerSeal={triggerSeal}
        />

        <DadaDuckBackgroundHost
          profilesModalOpen={duckProfilesOpen}
          onCloseProfilesModal={() => setDuckProfilesOpen(false)}
          onRunningCountChange={setDadaduckRunningCount}
          onSendDeliveredToPocket={(paths, caseHint) => {
            handleOpenPocket(paths, undefined, caseHint || "");
          }}
        />
      </Suspense>

        <WaxSealToast
        toast={sealToast}
        bottomOffset={previewEgg ? 92 : 24}
        onDismiss={() => setSealToast(null)}
      />
      <ShortcutHelpModal open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
      {previewEgg && (
        <DadaDuckEasterEgg
          delivery={previewEgg}
          onDismiss={() => setPreviewEgg(null)}
          onSendToPocket={() => {
            setPreviewEgg(null);
            handleOpenPocket([]);
          }}
          onOpenOutputDir={() => void api.dadaduckOpenOutputDir().catch(() => {})}
        />
      )}
    </div>
  );
};

export default App;
