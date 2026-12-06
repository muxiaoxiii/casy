import React, { useCallback, useEffect, useMemo, useState } from "react";
import { ListChecks, Plus, RotateCcw } from "lucide-react";
import { FilterPillBar, type FilterToken, type QuickPresetPill } from "../components/FilterPillBar";
import type { TaskCreatePreset } from "../components/TaskCreateModal";
import { WorkflowStudioModal } from "../components/WorkflowStudioModal";
import { CustomSelect, ProjectProgressRing, SegmentedTabs } from "../components/ui/Primitives";
import { api, localTodayYmd } from "../lib/ipc";
import {
  formatShortCaseName,
  isNodeClosed,
  isStatutoryLocked,
  isWaitingOfficial,
  isWbsL2,
} from "../lib/nodeSemantics";
import { useViewMemory } from "../lib/viewMemory";
import type { Matter, NodeItem, ProcessEvent, QuickTodo, ThemeId, WorkspaceSavedView } from "../lib/types";
import type { ReportsOpenPreset } from "./TodayView";
import { ScheduleBoard, type NodeOptimisticPatch } from "./schedule/ScheduleBoard";
import { ScheduleCalendar } from "./schedule/ScheduleCalendar";
import { ScheduleGantt } from "./schedule/ScheduleGantt";
import { ScheduleLedger } from "./schedule/ScheduleLedger";

interface Props {
  nodes: NodeItem[];
  matters: Matter[];
  events?: ProcessEvent[];
  quickTodos?: QuickTodo[];
  today: string;
  initialSubTab?: "board" | "gantt" | "calendar" | "ledger" | "reports";
  theme?: ThemeId;
  onChangeTheme?: (t: ThemeId) => void;
  onRefresh: () => void;
  onMutated: () => void;
  onUpdateNodeOptimistic: (nodeCode: string, patch: NodeOptimisticPatch) => Promise<NodeItem | void>;
  onBatchUpdateNodesOptimistic: (
    nodeCodes: string[],
    patch: { status?: string; reviewStatus?: string; dueDate?: string; clientVisible?: boolean }
  ) => Promise<NodeItem[]>;
  onOpenMatter: (matterCode: string) => void;
  onInspectNode: (nodeCode: string) => void;
  onCompleteNode: (node: NodeItem, note?: string) => void;
  onOpenQuickCapture: (matterCode?: string) => void;
  onOpenTaskCreate?: (preset?: TaskCreatePreset) => void;
  onOpenEventModal?: (opts?: {
    event?: ProcessEvent | null;
    matterCode?: string;
    eventDate?: string;
    rawText?: string;
  }) => void;
  onToggleQuickTodo?: (id: number, done: boolean) => Promise<QuickTodo>;
  onCreateQuickTodo?: (title: string, matterCode?: string, dueDate?: string) => Promise<QuickTodo>;
  onUpdateQuickTodo?: (
    id: number,
    patch: { title?: string; matterCode?: string; dueDate?: string }
  ) => Promise<QuickTodo>;
  onDeleteQuickTodo?: (id: number) => Promise<void>;
  onOpenReports?: (preset: ReportsOpenPreset) => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
}

interface ScheduleFilterSnapshot {
  clientFilter: string;
  matterFilter: string;
  statusFilter: string;
  kindFilter: string;
  certaintyFilter: string;
  timeWindow: "all" | "overdue" | "today" | "7d" | "14d" | "30d" | "unscheduled" | "custom";
  dateFrom: string;
  dateTo: string;
  assigneeFilter: string;
  reviewFilter: string;
  subTab?: "board" | "gantt" | "calendar" | "ledger";
}

const DEFAULT_FILTER_SNAPSHOT: ScheduleFilterSnapshot = {
  clientFilter: "全部",
  matterFilter: "全部",
  statusFilter: "all_open",
  kindFilter: "全部",
  certaintyFilter: "全部",
  timeWindow: "all",
  dateFrom: "",
  dateTo: "",
  assigneeFilter: "全部",
  reviewFilter: "全部",
};

const STATUS_OPTIONS = ["未开始", "进行中", "待召开", "待核验", "待通知", "待客户确认", "已完成", "已取消"];
const REVIEW_OPTIONS = ["✅ 已核对", "🔍 待人工核对", "⚠️ 期限待核", "⚪ 历史留痕"];

function orderNodesWithHierarchy(list: NodeItem[]): Array<{ node: NodeItem; depth: number }> {
  const byId = new Map(list.map((n) => [n.id, n]));
  const childrenByParent = new Map<number, NodeItem[]>();
  const top: NodeItem[] = [];

  for (const n of list) {
    if (n.parentId && byId.has(n.parentId) && isWbsL2(n)) {
      const arr = childrenByParent.get(n.parentId) ?? [];
      arr.push(n);
      childrenByParent.set(n.parentId, arr);
    } else {
      top.push(n);
    }
  }

  const ordered: Array<{ node: NodeItem; depth: number }> = [];
  for (const t of top) {
    ordered.push({ node: t, depth: isWbsL2(t) ? 1 : 0 });
    const kids = childrenByParent.get(t.id) ?? [];
    for (const k of kids) ordered.push({ node: k, depth: 1 });
  }
  return ordered;
}

export const ScheduleView: React.FC<Props> = ({
  nodes,
  matters,
  events,
  quickTodos,
  today,
  initialSubTab,
  onMutated,
  onUpdateNodeOptimistic,
  onBatchUpdateNodesOptimistic,
  onOpenMatter,
  onInspectNode,
  onCompleteNode,
  onOpenQuickCapture,
  onOpenTaskCreate,
  onOpenEventModal,
  onToggleQuickTodo,
  onCreateQuickTodo,
  onUpdateQuickTodo,
  onDeleteQuickTodo,
  onOpenReports,
  onTriggerSeal,
}) => {
  const safeToday = today || localTodayYmd();
  const [fallbackEvents, setFallbackEvents] = useState<ProcessEvent[]>([]);
  const [fallbackTodos, setFallbackTodos] = useState<QuickTodo[]>([]);

  useEffect(() => {
    if (events !== undefined) return;
    let active = true;
    api
      .listEvents(undefined, 150)
      .then((res) => {
        if (active) setFallbackEvents(res);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [events]);

  useEffect(() => {
    if (quickTodos !== undefined) return;
    let active = true;
    api
      .quickTodoList(false)
      .then((res) => {
        if (active) setFallbackTodos(res);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [quickTodos]);

  const resolvedEvents = events ?? fallbackEvents;
  const resolvedQuickTodos = quickTodos ?? fallbackTodos;
  const [subTab, setSubTab] = useViewMemory<"board" | "gantt" | "calendar" | "ledger">(
    "schedule.subTab",
    initialSubTab && initialSubTab !== "reports" ? initialSubTab : "board"
  );
  const [workflowModalOpen, setWorkflowModalOpen] = useState(false);
  const [workflowModalTab, setWorkflowModalTab] = useState<"apply" | "editor" | "calculator">("apply");

  useEffect(() => {
    if (initialSubTab === "reports") {
      onOpenReports?.({ tab: "pro" });
    } else if (initialSubTab) {
      setSubTab(initialSubTab);
    }
  }, [initialSubTab, onOpenReports, setSubTab]);

  // ── Combinable Filters Persisted in ViewMemory + Saved Views ──
  const [search, setSearch] = useState("");
  const [filters, setFilters] = useViewMemory<ScheduleFilterSnapshot>(
    "schedule.filters",
    DEFAULT_FILTER_SNAPSHOT
  );
  const [savedViews, setSavedViews] = useState<WorkspaceSavedView[]>([]);
  const [activeSavedViewId, setActiveSavedViewId] = useState<number | null>(null);
  const [statutoryOnly, setStatutoryOnly] = useState(false);

  const loadSavedViews = useCallback(() => {
    api
      .savedViewList("schedule")
      .then(setSavedViews)
      .catch(() => {});
  }, []);

  useEffect(() => {
    loadSavedViews();
  }, [loadSavedViews]);

  const matterByCode = useMemo(() => new Map(matters.map((m) => [m.matterCode, m])), [matters]);
  const clientGroups = useMemo(
    () => ["全部", ...Array.from(new Set(matters.map((m) => m.clientGroup).filter(Boolean)))],
    [matters]
  );
  const assigneeOptions = useMemo(
    () => ["全部", ...Array.from(new Set(nodes.map((n) => n.assignee.trim()).filter(Boolean)))],
    [nodes]
  );

  const activeSavedView = useMemo(
    () => savedViews.find((v) => v.id === activeSavedViewId) ?? null,
    [savedViews, activeSavedViewId]
  );

  const currentSnapshotJson = useMemo(
    () => JSON.stringify({ ...filters, subTab }),
    [filters, subTab]
  );
  const savedViewDirty = Boolean(activeSavedView && activeSavedView.stateJson !== currentSnapshotJson);

  const resetFilters = () => {
    setSearch("");
    setFilters(DEFAULT_FILTER_SNAPSHOT);
    setStatutoryOnly(false);
    setActiveSavedViewId(null);
  };

  const filteredNodes = useMemo(() => {
    const q = search.trim().toLowerCase();
    return nodes.filter((n) => {
      if (statutoryOnly && !isStatutoryLocked(n)) return false;
      if (filters.clientFilter !== "全部" && n.clientGroup !== filters.clientFilter) return false;
      if (filters.matterFilter !== "全部" && n.matterCode !== filters.matterFilter) return false;

      if (filters.statusFilter === "all_open") {
        if (subTab !== "board" && isNodeClosed(n.status)) return false;
      } else if (filters.statusFilter !== "all") {
        if (n.status !== filters.statusFilter) return false;
      }

      if (filters.kindFilter !== "全部" && n.nodeKind !== filters.kindFilter) return false;
      if (filters.certaintyFilter !== "全部" && n.dateCertainty !== filters.certaintyFilter) return false;
      if (filters.assigneeFilter !== "全部" && n.assignee.trim() !== filters.assigneeFilter) return false;
      if (filters.reviewFilter !== "全部" && n.reviewStatus !== filters.reviewFilter) return false;

      if (filters.timeWindow !== "all") {
        if (filters.timeWindow === "overdue") {
          if (isNodeClosed(n.status) || isWaitingOfficial(n) || !n.isOverdue) return false;
        } else if (filters.timeWindow === "today") {
          if (n.dueDate !== safeToday) return false;
        } else if (
          filters.timeWindow === "7d" ||
          filters.timeWindow === "14d" ||
          filters.timeWindow === "30d"
        ) {
          const lim = filters.timeWindow === "7d" ? 7 : filters.timeWindow === "14d" ? 14 : 30;
          if (
            isWaitingOfficial(n) ||
            n.daysRemaining === null ||
            n.daysRemaining === undefined ||
            n.daysRemaining > lim
          ) {
            return false;
          }
        } else if (filters.timeWindow === "unscheduled") {
          if (n.dueDate && !isWaitingOfficial(n)) return false;
        } else if (filters.timeWindow === "custom") {
          if (filters.dateFrom && (!n.dueDate || n.dueDate < filters.dateFrom)) return false;
          if (filters.dateTo && (!n.dueDate || n.dueDate > filters.dateTo)) return false;
        }
      }

      if (q) {
        const m = matterByCode.get(n.matterCode);
        const hay = `${n.nodeCode} ${n.matterCode} ${n.clientGroup} ${m?.title ?? ""} ${n.title} ${n.nextAction} ${n.sourceRef} ${n.windowLabel}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [nodes, search, filters, statutoryOnly, subTab, safeToday, matterByCode]);

  const filteredEvents = useMemo(() => {
    const q = search.trim().toLowerCase();
    return resolvedEvents.filter((ev) => {
      if (filters.matterFilter !== "全部" && ev.matterCode !== filters.matterFilter) return false;
      if (filters.clientFilter !== "全部") {
        const m = matterByCode.get(ev.matterCode);
        if (!m || m.clientGroup !== filters.clientFilter) return false;
      }
      if (q) {
        const m = matterByCode.get(ev.matterCode);
        const hay = `${ev.matterCode} ${m?.title ?? ""} ${ev.category} ${ev.title} ${ev.detail}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [resolvedEvents, filters.matterFilter, filters.clientFilter, search, matterByCode]);

  const filteredQuickTodos = useMemo(() => {
    const q = search.trim().toLowerCase();
    return resolvedQuickTodos.filter((qt) => {
      if (filters.matterFilter !== "全部" && qt.matterCode !== filters.matterFilter) return false;
      if (filters.clientFilter !== "全部") {
        if (!qt.matterCode) return false;
        const m = matterByCode.get(qt.matterCode);
        if (!m || m.clientGroup !== filters.clientFilter) return false;
      }
      if (q) {
        const hay = `${qt.title} ${qt.matterCode} ${qt.dueDate}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [resolvedQuickTodos, filters.matterFilter, filters.clientFilter, search, matterByCode]);

  const handleCreateEvent = useCallback(
    (opts?: { matterCode?: string; eventDate?: string; rawText?: string }) => {
      if (onOpenEventModal) {
        onOpenEventModal(opts);
      } else {
        onOpenQuickCapture(opts?.matterCode);
      }
    },
    [onOpenEventModal, onOpenQuickCapture]
  );

  const handleInspectEvent = useCallback(
    (ev: ProcessEvent) => {
      if (onOpenEventModal) {
        onOpenEventModal({
          event: ev,
          matterCode: ev.matterCode,
          eventDate: ev.eventDate,
        });
      } else {
        onOpenMatter(ev.matterCode);
      }
    },
    [onOpenEventModal, onOpenMatter]
  );

  const handlePromoteEventToNode = useCallback(
    async (ev: ProcessEvent, dueDate?: string, nodeKind?: string) => {
      const created = await api.promoteEventToNode(
        ev.id,
        dueDate || ev.eventDate || safeToday,
        nodeKind || (ev.category === "送达/官文" ? "法定期限" : "内部任务")
      );
      onMutated();
      onTriggerSeal("已转为正式节点", `${created.nodeCode} · ${created.title}`, "gold");
      return created;
    },
    [safeToday, onMutated, onTriggerSeal]
  );

  const handleToggleQuickTodo = useCallback(
    async (id: number, done: boolean) => {
      if (onToggleQuickTodo) {
        return onToggleQuickTodo(id, done);
      }
      const updated = await api.quickTodoToggle(id, done);
      setFallbackTodos((prev) => prev.map((t) => (t.id === id ? updated : t)));
      onMutated();
      return updated;
    },
    [onToggleQuickTodo, onMutated]
  );

  const handleCreateQuickTodo = useCallback(
    async (title: string, matterCode?: string, dueDate?: string) => {
      if (onCreateQuickTodo) {
        return onCreateQuickTodo(title, matterCode, dueDate);
      }
      const created = await api.quickTodoCreate(title, matterCode, dueDate);
      setFallbackTodos((prev) => [created, ...prev]);
      onMutated();
      return created;
    },
    [onCreateQuickTodo, onMutated]
  );

  const handlePromoteTodoToNode = useCallback(
    async (
      todo: QuickTodo,
      targetStatusOrPatch?: string | { status?: string; dueDate?: string; nodeKind?: string }
    ) => {
      const patch =
        typeof targetStatusOrPatch === "string"
          ? { status: targetStatusOrPatch }
          : targetStatusOrPatch;
      const mc =
        todo.matterCode?.trim() ||
        (filters.matterFilter !== "全部" ? filters.matterFilter : matters[0]?.matterCode || "");
      if (!mc) {
        onTriggerSeal("请先选择所属案件", "待办转为正式节点需要关联案件", "oxblood");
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
      onMutated();
      onTriggerSeal("待办已转为正式节点", `${created.nodeCode} · ${created.title}`, "gold");
      return created;
    },
    [filters.matterFilter, matters, handleToggleQuickTodo, onMutated, onTriggerSeal]
  );

  const handleCreateNode = useCallback(
    async (input: {
      matterCode: string;
      title: string;
      nodeKind?: string;
      dateCertainty?: string;
      startDate?: string;
      dueDate?: string;
    }) => {
      const created = await api.createNode(input);
      onMutated();
      return created;
    },
    [onMutated]
  );

  const metrics = useMemo(() => {
    const total = filteredNodes.length;
    const done = filteredNodes.filter((n) => isNodeClosed(n.status)).length;
    const overdue = filteredNodes.filter((n) => !isNodeClosed(n.status) && !isWaitingOfficial(n) && n.isOverdue).length;
    const pct = total > 0 ? Math.round((done / total) * 100) : 0;
    return { total, done, overdue, pct };
  }, [filteredNodes]);

  const tokens: FilterToken[] = [];
  if (filters.clientFilter !== "全部") {
    tokens.push({
      id: "client",
      label: `客户: ${filters.clientFilter}`,
      onRemove: () => setFilters((p) => ({ ...p, clientFilter: "全部", matterFilter: "全部" })),
    });
  }
  if (filters.matterFilter !== "全部") {
    const m = matterByCode.get(filters.matterFilter);
    tokens.push({
      id: "matter",
      label: `案件: ${m ? formatShortCaseName(m) : filters.matterFilter}`,
      onRemove: () => setFilters((p) => ({ ...p, matterFilter: "全部" })),
    });
  }
  if (filters.statusFilter !== "all_open") {
    tokens.push({
      id: "status",
      label: `状态: ${filters.statusFilter === "all" ? "含已完结" : filters.statusFilter}`,
      onRemove: () => setFilters((p) => ({ ...p, statusFilter: "all_open" })),
    });
  }
  if (filters.timeWindow !== "all") {
    tokens.push({
      id: "window",
      label: `时间: ${filters.timeWindow}`,
      onRemove: () => setFilters((p) => ({ ...p, timeWindow: "all", dateFrom: "", dateTo: "" })),
    });
  }
  if (filters.kindFilter !== "全部") {
    tokens.push({
      id: "kind",
      label: `性质: ${filters.kindFilter}`,
      onRemove: () => setFilters((p) => ({ ...p, kindFilter: "全部" })),
    });
  }
  if (filters.certaintyFilter !== "全部") {
    tokens.push({
      id: "cert",
      label: `确定性: ${filters.certaintyFilter}`,
      onRemove: () => setFilters((p) => ({ ...p, certaintyFilter: "全部" })),
    });
  }
  if (filters.reviewFilter !== "全部") {
    tokens.push({
      id: "review",
      label: `核对: ${filters.reviewFilter}`,
      onRemove: () => setFilters((p) => ({ ...p, reviewFilter: "全部" })),
    });
  }
  if (filters.assigneeFilter !== "全部") {
    tokens.push({
      id: "assignee",
      label: `承办: ${filters.assigneeFilter}`,
      onRemove: () => setFilters((p) => ({ ...p, assigneeFilter: "全部" })),
    });
  }
  if (statutoryOnly) {
    tokens.push({
      id: "stat",
      label: "仅法定/正式日期",
      onRemove: () => setStatutoryOnly(false),
    });
  }

  const quickPresets: QuickPresetPill[] = [
    {
      id: "default_open",
      label: "在途全部",
      active:
        !activeSavedViewId &&
        !statutoryOnly &&
        filters.timeWindow === "all" &&
        filters.reviewFilter === "全部" &&
        filters.statusFilter === "all_open",
      onClick: resetFilters,
    },
    {
      id: "near_7d",
      label: "🔥 7日临期",
      active: filters.timeWindow === "7d" && !statutoryOnly,
      onClick: () => {
        setActiveSavedViewId(null);
        setStatutoryOnly(false);
        setFilters((p) => ({ ...p, timeWindow: p.timeWindow === "7d" ? "all" : "7d" }));
      },
    },
    {
      id: "statutory_locked",
      label: "⚖️ 法定绝限",
      active: statutoryOnly,
      onClick: () => {
        setActiveSavedViewId(null);
        setStatutoryOnly((v) => !v);
      },
    },
    {
      id: "needs_review",
      label: "🔍 待核对",
      active: filters.reviewFilter === "🔍 待人工核对",
      onClick: () => {
        setActiveSavedViewId(null);
        setFilters((p) => ({
          ...p,
          reviewFilter: p.reviewFilter === "🔍 待人工核对" ? "全部" : "🔍 待人工核对",
        }));
      },
    },
  ];

  const isEmptyMatch = filteredNodes.length === 0;

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 11 }}>
      {/* Slim Header + SubTab Switcher + Workflow Studio Button */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
        <SegmentedTabs
          value={subTab}
          onChange={setSubTab}
          items={[
            { id: "board", label: "看板", count: filteredNodes.filter((n) => !isNodeClosed(n.status)).length },
            { id: "gantt", label: "甘特排期" },
            { id: "calendar", label: "节假日历" },
            { id: "ledger", label: "排期台账", count: filteredNodes.length },
          ]}
        />

        <div style={{ display: "flex", gap: 7, alignItems: "center", flexWrap: "wrap" }}>
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 12 }}
            onClick={() => {
              setWorkflowModalTab("apply");
              setWorkflowModalOpen(true);
            }}
          >
            <ListChecks size={13} /> 程序模板 / 期限精算
          </button>
          <button
            type="button"
            className="btn-primary"
            style={{ fontSize: 12 }}
            onClick={() =>
              onOpenTaskCreate
                ? onOpenTaskCreate({
                    matterCodes: filters.matterFilter !== "全部" ? [filters.matterFilter] : undefined,
                    mode: "single",
                  })
                : onOpenQuickCapture()
            }
          >
            <Plus size={13} /> 新建排期
          </button>
        </div>
      </div>

      {/* Tokenized Compact Filter Bar + Saved Views */}
      <FilterPillBar
        search={search}
        onSearchChange={setSearch}
        searchPlaceholder="搜任务、客户、案名、要点…"
        quickPresets={quickPresets}
        savedViews={savedViews}
        activeSavedViewId={activeSavedViewId}
        savedViewDirty={savedViewDirty}
        onApplySavedView={(sv) => {
          try {
            const parsed = JSON.parse(sv.stateJson) as Partial<ScheduleFilterSnapshot>;
            setFilters({ ...DEFAULT_FILTER_SNAPSHOT, ...parsed });
            if (parsed.subTab) setSubTab(parsed.subTab);
            setActiveSavedViewId(sv.id);
          } catch {
            // ignore corrupt snapshot
          }
        }}
        onSaveCurrentView={async (name) => {
          try {
            const saved = await api.savedViewUpsert("schedule", name, currentSnapshotJson);
            await loadSavedViews();
            setActiveSavedViewId(saved.id);
            onTriggerSeal("已保存自定义视图", saved.name, "gold");
          } catch (err) {
            onTriggerSeal("保存自定义视图失败", String(err), "oxblood");
          }
        }}
        onDeleteSavedView={async (id) => {
          try {
            await api.savedViewDelete(id);
            if (activeSavedViewId === id) setActiveSavedViewId(null);
            await loadSavedViews();
          } catch (err) {
            onTriggerSeal("删除自定义视图失败", String(err), "oxblood");
          }
        }}
        tokens={tokens}
        onResetAll={resetFilters}
        popoverContent={
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>客户群</div>
              <CustomSelect
                compact
                width="100%"
                value={filters.clientFilter}
                onChange={(v) => setFilters((p) => ({ ...p, clientFilter: v, matterFilter: "全部" }))}
                options={clientGroups.map((cg) => ({ value: cg, label: cg === "全部" ? "全部客户" : cg }))}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>案件</div>
              <CustomSelect
                compact
                width="100%"
                value={filters.matterFilter}
                onChange={(v) => setFilters((p) => ({ ...p, matterFilter: v }))}
                options={[
                  { value: "全部", label: "全部案件" },
                  ...matters
                    .filter((m) => filters.clientFilter === "全部" || m.clientGroup === filters.clientFilter)
                    .map((m) => ({
                      value: m.matterCode,
                      label: formatShortCaseName(m),
                      sublabel: m.matterCode,
                    })),
                ]}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>状态</div>
              <CustomSelect
                compact
                width="100%"
                value={filters.statusFilter}
                onChange={(v) => setFilters((p) => ({ ...p, statusFilter: v }))}
                options={[
                  { value: "all_open", label: "在途状态（含看板已完成）" },
                  { value: "all", label: "全部状态" },
                  ...STATUS_OPTIONS.map((s) => ({ value: s, label: s })),
                ]}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>时间窗口</div>
              <CustomSelect
                compact
                width="100%"
                value={filters.timeWindow}
                onChange={(v) =>
                  setFilters((p) => ({ ...p, timeWindow: v as ScheduleFilterSnapshot["timeWindow"] }))
                }
                options={[
                  { value: "all", label: "全部时间窗口" },
                  { value: "overdue", label: "🔥 已逾期" },
                  { value: "today", label: "📌 今日到期" },
                  { value: "7d", label: "⚡ 7 日内" },
                  { value: "14d", label: "📅 14 日内" },
                  { value: "30d", label: "🗓 30 日内" },
                  { value: "unscheduled", label: "⏳ 待通知 / 无定日" },
                  { value: "custom", label: "自定义范围…" },
                ]}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>任务性质</div>
              <CustomSelect
                compact
                width="100%"
                value={filters.kindFilter}
                onChange={(v) => setFilters((p) => ({ ...p, kindFilter: v }))}
                options={[
                  { value: "全部", label: "全部性质" },
                  ...["法定期限", "开庭/口审", "待客户决策", "待澄清事项", "内部任务", "工作包/阶段(WP)", "WBS工作项"].map((k) => ({
                    value: k,
                    label: k,
                  })),
                ]}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>日期确定性</div>
              <CustomSelect
                compact
                width="100%"
                value={filters.certaintyFilter}
                onChange={(v) => setFilters((p) => ({ ...p, certaintyFilter: v }))}
                options={[
                  { value: "全部", label: "全部确定性" },
                  ...["正式日期", "客户约定", "内部目标", "预计窗口", "期限待核", "待通知"].map((c) => ({
                    value: c,
                    label: c,
                  })),
                ]}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>人工核对</div>
              <CustomSelect
                compact
                width="100%"
                value={filters.reviewFilter}
                onChange={(v) => setFilters((p) => ({ ...p, reviewFilter: v }))}
                options={[
                  { value: "全部", label: "全部核对状态" },
                  ...REVIEW_OPTIONS.map((r) => ({ value: r, label: r })),
                ]}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>承办人</div>
              <CustomSelect
                compact
                width="100%"
                value={filters.assigneeFilter}
                onChange={(v) => setFilters((p) => ({ ...p, assigneeFilter: v }))}
                options={assigneeOptions.map((a) => ({ value: a, label: a === "全部" ? "全部责任人" : a }))}
              />
            </div>
            {filters.timeWindow === "custom" && (
              <div style={{ gridColumn: "1 / -1", display: "flex", gap: 6, alignItems: "center", fontSize: 11.5 }}>
                <span>截止范围：</span>
                <input
                  type="date"
                  className="input-token font-mono-code"
                  style={{ fontSize: 11.5 }}
                  value={filters.dateFrom}
                  onChange={(e) => setFilters((p) => ({ ...p, dateFrom: e.target.value }))}
                />
                <span>至</span>
                <input
                  type="date"
                  className="input-token font-mono-code"
                  style={{ fontSize: 11.5 }}
                  value={filters.dateTo}
                  onChange={(e) => setFilters((p) => ({ ...p, dateTo: e.target.value }))}
                />
              </div>
            )}
          </div>
        }
        rightAccessory={
          <div style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 11.5, color: "var(--c-text-secondary)" }}>
            <ProjectProgressRing pct={metrics.pct} size={16} />
            <span className="tabular-nums">
              <strong>{metrics.total}</strong> 项 · 完结 {metrics.done}
              {metrics.overdue > 0 ? ` · 逾期 ${metrics.overdue}` : ""}
            </span>
          </div>
        }
      />

      {/* Contextual Empty State (Twenty / Plane style) */}
      {isEmptyMatch && subTab !== "ledger" && subTab !== "calendar" ? (
        <div className="ui-card" style={{ padding: "40px 20px", textAlign: "center", display: "flex", flexDirection: "column", alignItems: "center", gap: 10 }}>
          <div style={{ fontSize: 14, fontWeight: 700, color: "var(--c-text-heading)" }}>
            当前筛选条件下暂无排期节点
          </div>
          <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
            可重置筛选条件，或按当前案件新建排期
          </div>
          <div style={{ display: "flex", gap: 8, marginTop: 4 }}>
            <button type="button" className="btn-secondary" onClick={resetFilters}>
              <RotateCcw size={12} /> 清空全部筛选条件
            </button>
            {onOpenTaskCreate && (
              <button
                type="button"
                className="btn-primary"
                onClick={() =>
                  onOpenTaskCreate({
                    matterCodes: filters.matterFilter !== "全部" ? [filters.matterFilter] : undefined,
                    mode: "single",
                  })
                }
              >
                <Plus size={12} /> 按当前条件新建任务
              </button>
            )}
          </div>
        </div>
      ) : (
        <>
          {subTab === "board" && (
            <ScheduleBoard
              nodes={filteredNodes}
              matters={matters}
              matterFilter={filters.matterFilter}
              quickTodos={filteredQuickTodos}
              onToggleQuickTodo={handleToggleQuickTodo}
              onCreateQuickTodo={handleCreateQuickTodo}
              onPromoteTodoToNode={handlePromoteTodoToNode}
              onUpdateNodeOptimistic={onUpdateNodeOptimistic}
              onCompleteNode={onCompleteNode}
              onInspectNode={onInspectNode}
              onOpenTaskCreate={onOpenTaskCreate}
              onMutated={onMutated}
              onTriggerSeal={onTriggerSeal}
            />
          )}
          {subTab === "gantt" && (
            <ScheduleGantt
              nodes={filteredNodes}
              matters={matters}
              today={safeToday}
              orderNodes={orderNodesWithHierarchy}
              onUpdateNodeOptimistic={onUpdateNodeOptimistic}
              onInspectNode={onInspectNode}
              onTriggerSeal={onTriggerSeal}
              events={filteredEvents}
              onCreateEvent={handleCreateEvent}
              onInspectEvent={handleInspectEvent}
              onPromoteEventToNode={handlePromoteEventToNode}
              onCreateNode={handleCreateNode}
            />
          )}
          {subTab === "calendar" && (
            <ScheduleCalendar
              nodes={filteredNodes}
              matters={matters}
              events={filteredEvents}
              quickTodos={filteredQuickTodos}
              today={safeToday}
              matterFilter={filters.matterFilter}
              onUpdateNodeOptimistic={onUpdateNodeOptimistic}
              onInspectNode={onInspectNode}
              onCompleteNode={onCompleteNode}
              onOpenTaskCreate={onOpenTaskCreate}
              onOpenEventModal={onOpenEventModal}
              onToggleQuickTodo={onToggleQuickTodo}
              onCreateQuickTodo={onCreateQuickTodo}
              onUpdateQuickTodo={onUpdateQuickTodo}
              onDeleteQuickTodo={onDeleteQuickTodo}
              onTriggerSeal={onTriggerSeal}
            />
          )}
          {subTab === "ledger" && (
            <ScheduleLedger
              nodes={filteredNodes}
              matters={matters}
              orderNodes={orderNodesWithHierarchy}
              onUpdateNodeOptimistic={onUpdateNodeOptimistic}
              onBatchUpdateNodesOptimistic={onBatchUpdateNodesOptimistic}
              onOpenMatter={onOpenMatter}
              onInspectNode={onInspectNode}
              onOpenReports={onOpenReports}
              onMutated={onMutated}
              onTriggerSeal={onTriggerSeal}
            />
          )}
        </>
      )}

      <WorkflowStudioModal
        open={workflowModalOpen}
        initialTab={workflowModalTab}
        matters={matters}
        defaultMatterCode={filters.matterFilter !== "全部" ? filters.matterFilter : undefined}
        onClose={() => setWorkflowModalOpen(false)}
        onMutated={onMutated}
        onTriggerSeal={onTriggerSeal}
      />
    </div>
  );
};
