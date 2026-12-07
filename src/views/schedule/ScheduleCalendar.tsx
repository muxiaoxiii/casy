import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Calendar,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Edit3,
  FileText,
  Lock,
  PanelRightClose,
  PanelRightOpen,
  Plus,
  RotateCcw,
  Sparkles,
  Star,
  Trash2,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { CustomSelect, DeadlineChip } from "../../components/ui/Primitives";
import type { TaskCreatePreset } from "../../components/TaskCreateModal";
import { beginPointerDrag } from "../../lib/dragState";
import { api } from "../../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../../lib/keyboard";
import {
  addCalendarDays,
  formatShortCaseName,
  formatSmartNodeDate,
  isNodeClosed,
  isStatutoryLocked,
} from "../../lib/nodeSemantics";
import { useViewMemory } from "../../lib/viewMemory";
import type { CalendarDayMark, Matter, NodeItem, ProcessEvent, QuickTodo } from "../../lib/types";
import type { NodeOptimisticPatch } from "./ScheduleBoard";
import {
  type CalendarScale,
  accumulateWheelZoom,
  computeCalendarViewportRange,
  shouldAutoCollapseUnscheduled,
  sortCalendarAgendaNodes,
  stepCalendarScale,
} from "./scheduleHelpers";

interface Props {
  nodes: NodeItem[];
  matters: Matter[];
  events?: ProcessEvent[];
  quickTodos?: QuickTodo[];
  today: string;
  matterFilter: string;
  onUpdateNodeOptimistic: (nodeCode: string, patch: NodeOptimisticPatch) => Promise<NodeItem | void>;
  onInspectNode: (nodeCode: string) => void;
  onCompleteNode?: (node: NodeItem, note?: string) => void;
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
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
}

const SCALE_LABELS: Array<{ id: CalendarScale; label: string }> = [
  { id: "year", label: "年" },
  { id: "month", label: "月" },
  { id: "two_week", label: "双周" },
  { id: "week", label: "周" },
  { id: "day", label: "日" },
];

type DragItemState = {
  kind: "node" | "todo";
  id: string;
  title: string;
  x: number;
  y: number;
  hoverYmd: string | null;
  locked: boolean;
};

export const ScheduleCalendar: React.FC<Props> = ({
  nodes,
  matters,
  events = [],
  quickTodos = [],
  today,
  matterFilter,
  onUpdateNodeOptimistic,
  onInspectNode,
  onCompleteNode,
  onOpenTaskCreate,
  onOpenEventModal,
  onToggleQuickTodo,
  onCreateQuickTodo,
  onUpdateQuickTodo,
  onDeleteQuickTodo,
  onTriggerSeal,
}) => {
  const initialDate = useMemo(() => new Date(`${today}T00:00:00`), [today]);
  const [rawCalMode, setCalMode] = useViewMemory<CalendarScale>("schedule.calMode", "month");
  const calMode: CalendarScale = SCALE_LABELS.some((s) => s.id === rawCalMode)
    ? rawCalMode
    : "month";

  const [calYear, setCalYear] = useState(initialDate.getFullYear());
  const [calMonth, setCalMonth] = useState(initialDate.getMonth());
  const [calAnchorYmd, setCalAnchorYmd] = useState(today);
  const [selectedCalDate, setSelectedCalDate] = useState<string | null>(null);
  const [expandedDayYmd, setExpandedDayYmd] = useState<string | null>(null);

  // Layer toggles
  const [showNodesLayer, setShowNodesLayer] = useState(true);
  const [showTodosLayer, setShowTodosLayer] = useState(true);
  const [showEventsLayer, setShowEventsLayer] = useState(true);

  // Companion sidebar & unscheduled pool visibility
  const [companionManualOpen, setCompanionManualOpen] = useState<boolean | null>(null);
  const [unscheduledManualOpen, setUnscheduledManualOpen] = useState<boolean | null>(null);

  // Inline QuickTodo editor modal & Day Workbench inline add
  const [editingTodo, setEditingTodo] = useState<QuickTodo | null>(null);
  const [todoDraftTitle, setTodoDraftTitle] = useState("");
  const [todoDraftDue, setTodoDraftDue] = useState("");
  const [todoDraftMatter, setTodoDraftMatter] = useState("");
  const [dayNewTodoTitle, setDayNewTodoTitle] = useState("");

  const [calendarMarks, setCalendarMarks] = useState<CalendarDayMark[]>([]);
  const prevTodayRef = useRef(today);
  const calendarSurfaceRef = useRef<HTMLDivElement | null>(null);
  const wheelAccRef = useRef(0);
  const lastZoomTsRef = useRef(0);
  const [calDrag, setCalDrag] = useState<DragItemState | null>(null);

  useOverlayEscape(Boolean(editingTodo), () => setEditingTodo(null));
  useOverlayEscape(Boolean(expandedDayYmd) && !editingTodo, () => setExpandedDayYmd(null));

  useEffect(() => {
    if (prevTodayRef.current !== today) {
      const nextDate = new Date(`${today}T00:00:00`);
      if (!Number.isNaN(nextDate.getTime())) {
        setCalYear(nextDate.getFullYear());
        setCalMonth(nextDate.getMonth());
        setCalAnchorYmd(today);
      }
      prevTodayRef.current = today;
    }
  }, [today]);

  // Reset unscheduled pool manual toggle when viewport scale or day selection changes
  useEffect(() => {
    setUnscheduledManualOpen(null);
  }, [calMode, selectedCalDate]);

  // Sync edit form whenever editingTodo opens
  useEffect(() => {
    if (!editingTodo) return;
    setTodoDraftTitle(editingTodo.title);
    setTodoDraftDue(editingTodo.dueDate || "");
    setTodoDraftMatter(editingTodo.matterCode || "");
  }, [editingTodo]);

  // Preserve M2 agenda fallback sort helper invariant
  const agendaFallbackNodes = useMemo(() => sortCalendarAgendaNodes(nodes), [nodes]);

  const matterByCode = useMemo(() => new Map(matters.map((m) => [m.matterCode, m])), [matters]);

  const syncCalendarFocusToYmd = (ymd: string) => {
    const dt = new Date(`${ymd.slice(0, 10)}T00:00:00`);
    if (!Number.isNaN(dt.getTime())) {
      setCalYear(dt.getFullYear());
      setCalMonth(dt.getMonth());
      setCalAnchorYmd(ymd.slice(0, 10));
    }
  };

  const applyScaleTransition = (nextScale: CalendarScale) => {
    if (nextScale === calMode) return;
    const targetYmd = selectedCalDate || calAnchorYmd || today;
    syncCalendarFocusToYmd(targetYmd);
    setCalMode(nextScale);
  };

  // Keep latest refs for non-passive wheel zoom listener
  const zoomStateRef = useRef({
    calMode,
    focusYmd: selectedCalDate || calAnchorYmd || today,
  });
  zoomStateRef.current = {
    calMode,
    focusYmd: selectedCalDate || calAnchorYmd || today,
  };

  useEffect(() => {
    const el = calendarSurfaceRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      const now = Date.now();
      if (now - lastZoomTsRef.current < 220) return;
      const { nextAcc, step } = accumulateWheelZoom(wheelAccRef.current, e.deltaY, 75);
      wheelAccRef.current = nextAcc;
      if (!step) return;
      const cur = zoomStateRef.current;
      const nextScale = stepCalendarScale(cur.calMode, step);
      if (nextScale !== cur.calMode) {
        lastZoomTsRef.current = now;
        const dt = new Date(`${cur.focusYmd.slice(0, 10)}T00:00:00`);
        if (!Number.isNaN(dt.getTime())) {
          setCalYear(dt.getFullYear());
          setCalMonth(dt.getMonth());
          setCalAnchorYmd(cur.focusYmd.slice(0, 10));
        }
        setCalMode(nextScale);
      }
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [setCalMode]);

  const viewportRange = useMemo(
    () =>
      computeCalendarViewportRange(
        calMode,
        { year: calYear, month: calMonth },
        calAnchorYmd || today
      ),
    [calMode, calYear, calMonth, calAnchorYmd, today]
  );

  const calendarCells = useMemo(() => {
    if (calMode === "day") {
      const ymd = (calAnchorYmd || today).slice(0, 10);
      return [{ ymd, dayLabel: ymd }];
    }
    if (calMode === "week" || calMode === "two_week") {
      const count = calMode === "week" ? 7 : 14;
      const cells: Array<{ ymd: string; dayLabel: string }> = [];
      for (let i = 0; i < count; i++) {
        const ymd = addCalendarDays(viewportRange.startYmd, i);
        cells.push({ ymd, dayLabel: ymd.slice(5) });
      }
      return cells;
    }
    if (calMode === "month") {
      const firstDay = new Date(calYear, calMonth, 1);
      const startWeekday = (firstDay.getDay() + 6) % 7;
      const daysInMonth = new Date(calYear, calMonth + 1, 0).getDate();
      const cells: Array<{ ymd: string | null; dayLabel: string }> = [];
      for (let i = 0; i < startWeekday; i++) cells.push({ ymd: null, dayLabel: "" });
      for (let d = 1; d <= daysInMonth; d++) {
        const ymd = `${calYear}-${String(calMonth + 1).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
        cells.push({ ymd, dayLabel: `${d}` });
      }
      return cells;
    }
    return [] as Array<{ ymd: string | null; dayLabel: string }>;
  }, [calMode, calAnchorYmd, today, viewportRange.startYmd, calYear, calMonth]);

  useEffect(() => {
    let active = true;
    api
      .listCalendarMarks(viewportRange.startYmd, viewportRange.endYmd)
      .then((res) => {
        if (active) setCalendarMarks(res);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [viewportRange.startYmd, viewportRange.endYmd]);

  const marksByDate = useMemo(() => {
    const map = new Map<string, CalendarDayMark>();
    for (const m of calendarMarks) map.set(m.date, m);
    return map;
  }, [calendarMarks]);

  const nodesByDate = useMemo(() => {
    const map = new Map<string, NodeItem[]>();
    for (const n of nodes) {
      if (!n.dueDate) continue;
      const arr = map.get(n.dueDate) ?? [];
      arr.push(n);
      map.set(n.dueDate, arr);
    }
    return map;
  }, [nodes]);

  const todosByDate = useMemo(() => {
    const map = new Map<string, QuickTodo[]>();
    for (const t of quickTodos) {
      if (!t.dueDate) continue;
      const arr = map.get(t.dueDate) ?? [];
      arr.push(t);
      map.set(t.dueDate, arr);
    }
    return map;
  }, [quickTodos]);

  const eventsByDate = useMemo(() => {
    const map = new Map<string, ProcessEvent[]>();
    for (const ev of events) {
      if (!ev.eventDate) continue;
      const arr = map.get(ev.eventDate) ?? [];
      arr.push(ev);
      map.set(ev.eventDate, arr);
    }
    return map;
  }, [events]);

  // Scheduled items for the active selection OR current calendar viewport
  const companionStart = selectedCalDate ?? viewportRange.startYmd;
  const companionEnd = selectedCalDate ?? viewportRange.endYmd;

  const companionNodes = useMemo(() => {
    if (!showNodesLayer) return [] as NodeItem[];
    return nodes
      .filter((n) => n.dueDate && n.dueDate >= companionStart && n.dueDate <= companionEnd)
      .slice()
      .sort((a, b) => {
        const d = a.dueDate.localeCompare(b.dueDate);
        if (d !== 0) return d;
        return a.sortOrder - b.sortOrder;
      });
  }, [nodes, showNodesLayer, companionStart, companionEnd]);

  const companionTodos = useMemo(() => {
    if (!showTodosLayer) return [] as QuickTodo[];
    return quickTodos
      .filter((t) => t.dueDate && t.dueDate >= companionStart && t.dueDate <= companionEnd)
      .slice()
      .sort((a, b) => {
        if (a.done !== b.done) return a.done ? 1 : -1;
        return a.dueDate.localeCompare(b.dueDate);
      });
  }, [quickTodos, showTodosLayer, companionStart, companionEnd]);

  const companionEvents = useMemo(() => {
    if (!showEventsLayer) return [] as ProcessEvent[];
    return events
      .filter((ev) => ev.eventDate && ev.eventDate >= companionStart && ev.eventDate <= companionEnd)
      .slice()
      .sort((a, b) => b.eventDate.localeCompare(a.eventDate));
  }, [events, showEventsLayer, companionStart, companionEnd]);

  const scheduledCompanionCount =
    companionNodes.length + companionTodos.length + companionEvents.length;

  // Unscheduled items pool (open nodes without dueDate + open todos without dueDate)
  const unscheduledNodes = useMemo(
    () =>
      showNodesLayer
        ? nodes.filter((n) => !n.dueDate?.trim() && !isNodeClosed(n.status))
        : [],
    [nodes, showNodesLayer]
  );

  const unscheduledTodos = useMemo(
    () =>
      showTodosLayer
        ? quickTodos.filter((t) => !t.dueDate?.trim() && !t.done)
        : [],
    [quickTodos, showTodosLayer]
  );

  const unscheduledCount = unscheduledNodes.length + unscheduledTodos.length;
  const unscheduledCollapsed = shouldAutoCollapseUnscheduled(
    scheduledCompanionCount,
    unscheduledManualOpen
  );

  const companionVisible =
    companionManualOpen !== null
      ? companionManualOpen
      : scheduledCompanionCount > 0 || unscheduledCount > 0 || Boolean(selectedCalDate);

  const handleNavigatePrev = () => {
    if (calMode === "year") {
      setCalYear((y) => y - 1);
      setCalAnchorYmd((a) => `${Number(a.slice(0, 4)) - 1}${a.slice(4)}`);
    } else if (calMode === "day") {
      const next = addCalendarDays(calAnchorYmd || today, -1);
      syncCalendarFocusToYmd(next);
    } else if (calMode === "week") {
      const next = addCalendarDays(calAnchorYmd || today, -7);
      syncCalendarFocusToYmd(next);
    } else if (calMode === "two_week") {
      const next = addCalendarDays(calAnchorYmd || today, -14);
      syncCalendarFocusToYmd(next);
    } else if (calMonth === 0) {
      setCalYear((y) => y - 1);
      setCalMonth(11);
      setCalAnchorYmd(`${calYear - 1}-12-01`);
    } else {
      const nm = calMonth - 1;
      setCalMonth(nm);
      setCalAnchorYmd(`${calYear}-${String(nm + 1).padStart(2, "0")}-01`);
    }
  };

  const handleNavigateNext = () => {
    if (calMode === "year") {
      setCalYear((y) => y + 1);
      setCalAnchorYmd((a) => `${Number(a.slice(0, 4)) + 1}${a.slice(4)}`);
    } else if (calMode === "day") {
      const next = addCalendarDays(calAnchorYmd || today, 1);
      syncCalendarFocusToYmd(next);
    } else if (calMode === "week") {
      const next = addCalendarDays(calAnchorYmd || today, 7);
      syncCalendarFocusToYmd(next);
    } else if (calMode === "two_week") {
      const next = addCalendarDays(calAnchorYmd || today, 14);
      syncCalendarFocusToYmd(next);
    } else if (calMonth === 11) {
      setCalYear((y) => y + 1);
      setCalMonth(0);
      setCalAnchorYmd(`${calYear + 1}-01-01`);
    } else {
      const nm = calMonth + 1;
      setCalMonth(nm);
      setCalAnchorYmd(`${calYear}-${String(nm + 1).padStart(2, "0")}-01`);
    }
  };

  const startNodeDrag = (ev: React.PointerEvent, n: NodeItem) => {
    if (ev.button !== 0) return;
    if ((ev.target as HTMLElement | null)?.closest?.("button, input, textarea, select, a, [role='combobox']")) return;
    ev.stopPropagation();
    const allowOverride = ev.altKey;
    const locked = isStatutoryLocked(n);
    beginPointerDrag({
      startX: ev.clientX,
      startY: ev.clientY,
      hitAttr: "data-cal-ymd",
      onMove: (x, y, hoverYmd) => {
        setCalDrag({
          kind: "node",
          id: n.nodeCode,
          title: n.title,
          x,
          y,
          hoverYmd,
          locked: locked && !allowOverride,
        });
      },
      onCancel: () => setCalDrag(null),
      onDrop: async (targetYmd) => {
        setCalDrag(null);
        if (!targetYmd || targetYmd === n.dueDate) return;
        if (locked && !allowOverride) {
          onTriggerSeal(
            "法定/正式日期已受保护",
            `「${n.title}」为正式日期，请按住 Option(⌥) 键拖放或点开详情抽屉修订`,
            "oxblood"
          );
          return;
        }
        const prevDue = n.dueDate;
        const prevCert = n.dateCertainty;
        try {
          await onUpdateNodeOptimistic(n.nodeCode, {
            dueDate: targetYmd,
            ...(targetYmd && n.dateCertainty === "待通知" ? { dateCertainty: "客户约定" } : {}),
          });
          onTriggerSeal(
            prevDue ? "日历拖拽已改期" : "已排入日历日程",
            `${n.title} → ${targetYmd}`,
            "gold",
            {
              label: "撤回",
              onUndo: () => {
                void (async () => {
                  try {
                    await onUpdateNodeOptimistic(n.nodeCode, {
                      dueDate: prevDue,
                      dateCertainty: prevCert,
                    });
                  } catch {
                    // rollback toast handled in App.tsx
                  }
                })();
              },
            }
          );
        } catch {
          // App.tsx already rolled back and displayed rollback toast
        }
      },
      onClick: () => onInspectNode(n.nodeCode),
    });
  };

  const startTodoDrag = (ev: React.PointerEvent, t: QuickTodo) => {
    if (ev.button !== 0) return;
    if ((ev.target as HTMLElement | null)?.closest?.("button, input, textarea, select, a, [role='combobox']")) return;
    ev.stopPropagation();
    beginPointerDrag({
      startX: ev.clientX,
      startY: ev.clientY,
      hitAttr: "data-cal-ymd",
      onMove: (x, y, hoverYmd) => {
        setCalDrag({
          kind: "todo",
          id: String(t.id),
          title: t.title,
          x,
          y,
          hoverYmd,
          locked: false,
        });
      },
      onCancel: () => setCalDrag(null),
      onDrop: async (targetYmd) => {
        setCalDrag(null);
        if (!targetYmd || targetYmd === t.dueDate || !onUpdateQuickTodo) return;
        const prevDue = t.dueDate;
        try {
          await onUpdateQuickTodo(t.id, { dueDate: targetYmd });
          onTriggerSeal(
            prevDue ? "待办已改期" : "待办已排入日历",
            `${t.title} → ${targetYmd}`,
            "gold",
            {
              label: "撤回",
              onUndo: () => {
                void onUpdateQuickTodo(t.id, { dueDate: prevDue }).catch(() => {});
              },
            }
          );
        } catch (err) {
          onTriggerSeal("更新待办日期失败", String(err), "oxblood");
        }
      },
      onClick: () => setEditingTodo(t),
    });
  };

  const handleSaveTodoEdit = async () => {
    if (!editingTodo || !onUpdateQuickTodo || !todoDraftTitle.trim()) return;
    try {
      await onUpdateQuickTodo(editingTodo.id, {
        title: todoDraftTitle.trim(),
        dueDate: todoDraftDue.trim(),
        matterCode: todoDraftMatter.trim(),
      });
      setEditingTodo(null);
      onTriggerSeal("待办已更新", todoDraftTitle.trim(), "gold");
    } catch (err) {
      onTriggerSeal("保存待办失败", String(err), "oxblood");
    }
  };

  const handleDayQuickTodoAdd = async (targetYmd: string) => {
    if (!dayNewTodoTitle.trim() || !onCreateQuickTodo) return;
    const ttl = dayNewTodoTitle.trim();
    const mc = matterFilter !== "全部" ? matterFilter : "";
    try {
      await onCreateQuickTodo(ttl, mc, targetYmd);
      setDayNewTodoTitle("");
      onTriggerSeal("已记入当日待办", `${targetYmd} · ${ttl}`, "gold");
    } catch (err) {
      onTriggerSeal("新建待办失败", String(err), "oxblood");
    }
  };

  const renderDayWorkbenchContent = (targetYmd: string, inModal = false) => {
    const dayNodes = nodesByDate.get(targetYmd) ?? [];
    const dayTodos = todosByDate.get(targetYmd) ?? [];
    const dayEvents = eventsByDate.get(targetYmd) ?? [];
    const mark = marksByDate.get(targetYmd);
    const defaultMatter = matterFilter !== "全部" ? matterFilter : undefined;

    return (
      <div
        data-cal-ymd={targetYmd}
        style={{
          display: "flex",
          flexDirection: "column",
          gap: 12,
          padding: inModal ? 0 : 12,
          borderRadius: 10,
          border: calDrag?.hoverYmd === targetYmd ? "2px dashed var(--c-primary)" : undefined,
          background: calDrag?.hoverYmd === targetYmd ? "var(--c-bg-selected)" : undefined,
        }}
      >
        {/* Action bar */}
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <span className="font-mono-code" style={{ fontSize: 15, fontWeight: 700, color: "var(--c-primary)" }}>
              {targetYmd}
            </span>
            {targetYmd === today && <span className="dl-chip">今天</span>}
            {mark?.kind === "holiday" && (
              <span className="dl-chip dl-chip--r2">休 · {mark.label}</span>
            )}
            {mark?.kind === "makeup_workday" && (
              <span className="dl-chip">调休上班 · {mark.label}</span>
            )}
          </div>
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            {onOpenTaskCreate && (
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() =>
                  onOpenTaskCreate({
                    dueDate: targetYmd,
                    matterCodes: defaultMatter ? [defaultMatter] : undefined,
                    mode: "single",
                  })
                }
              >
                <Plus size={12} /> 新建排期节点
              </button>
            )}
            {onOpenEventModal && (
              <button
                type="button"
                className="btn-primary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() =>
                  onOpenEventModal({
                    matterCode: defaultMatter,
                    eventDate: targetYmd,
                  })
                }
              >
                <Sparkles size={12} /> 记案件事件 (AI 补充)
              </button>
            )}
          </div>
        </div>

        {/* Inline Quick Todo Creator for targetYmd */}
        {onCreateQuickTodo && (
          <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
            <input
              className="input-token"
              style={{ flex: 1, fontSize: 12.5 }}
              placeholder={`直接新增 ${targetYmd} 随手待办（回车创建）…`}
              value={dayNewTodoTitle}
              onChange={(e) => setDayNewTodoTitle(e.target.value)}
              onKeyDown={(e) => {
                if (isImeComposing(e)) return;
                if (e.key === "Enter") {
                  e.preventDefault();
                  void handleDayQuickTodoAdd(targetYmd);
                }
              }}
            />
            <button
              type="button"
              className="btn-secondary"
              style={{ fontSize: 12, padding: "5px 10px" }}
              disabled={!dayNewTodoTitle.trim()}
              onClick={() => void handleDayQuickTodoAdd(targetYmd)}
            >
              <Plus size={12} /> 加待办
            </button>
          </div>
        )}

        {/* Section 1: Nodes */}
        <div className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 6 }}>
          <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)", display: "flex", justifyContent: "space-between" }}>
            <span>排期节点 ({dayNodes.length})</span>
            <span style={{ fontSize: 11, color: "var(--c-text-muted)", fontWeight: 400 }}>点击编辑详情 · 可拖拽至其他日期</span>
          </div>
          {dayNodes.length === 0 ? (
            <div style={{ fontSize: 11.5, color: "var(--c-text-muted)", padding: "4px 2px" }}>
              当日暂无排期节点（可从右侧「未排日期事项」拖入或点上方新建）
            </div>
          ) : (
            dayNodes.map((n) => {
              const m = matterByCode.get(n.matterCode);
              const closed = isNodeClosed(n.status);
              const locked = isStatutoryLocked(n);
              return (
                <div
                  key={n.id}
                  onPointerDown={(ev) => startNodeDrag(ev, n)}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 8,
                    padding: "6px 9px",
                    borderRadius: 7,
                    background: "var(--c-bg-card)",
                    border: "1px solid var(--c-border-light)",
                    cursor: "pointer",
                    userSelect: "none",
                    WebkitUserSelect: "none",
                  }}
                >
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                      {locked && <Lock size={11} style={{ color: "var(--c-danger)" }} />}
                      <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-primary)" }}>
                        {m ? formatShortCaseName(m) : n.matterCode}
                      </span>
                      <span className="dl-chip" style={{ fontSize: 10 }}>{n.nodeKind}</span>
                      <span style={{ fontSize: 12.5, fontWeight: 600, textDecoration: closed ? "line-through" : undefined }}>
                        {n.title}
                      </span>
                    </div>
                    <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      {formatSmartNodeDate(n).primaryLabel} · {n.status}
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 4, flexShrink: 0 }}>
                    {!closed && onCompleteNode && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "3px 7px", color: "var(--c-success)" }}
                        onClick={(e) => {
                          e.stopPropagation();
                          onCompleteNode(n);
                        }}
                      >
                        <Check size={12} /> 办结
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11, padding: "3px 7px" }}
                      onClick={(e) => {
                        e.stopPropagation();
                        onInspectNode(n.nodeCode);
                      }}
                    >
                      <Edit3 size={12} /> 编辑
                    </button>
                  </div>
                </div>
              );
            })
          )}
        </div>

        {/* Section 2: QuickTodos */}
        <div className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 6 }}>
          <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)" }}>
            随手待办 ({dayTodos.length})
          </div>
          {dayTodos.length === 0 ? (
            <div style={{ fontSize: 11.5, color: "var(--c-text-muted)", padding: "4px 2px" }}>
              当日暂无随手待办
            </div>
          ) : (
            dayTodos.map((t) => (
              <div
                key={t.id}
                onPointerDown={(ev) => startTodoDrag(ev, t)}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 8,
                  padding: "6px 9px",
                  borderRadius: 7,
                  background: "var(--c-bg-card)",
                  border: "1px dashed color-mix(in srgb, var(--c-accent) 42%, var(--c-border))",
                  cursor: "pointer",
                  userSelect: "none",
                  WebkitUserSelect: "none",
                }}
              >
                <div style={{ display: "flex", alignItems: "center", gap: 7, minWidth: 0, flex: 1 }}>
                  <input
                    type="checkbox"
                    checked={t.done}
                    onPointerDown={(e) => e.stopPropagation()}
                    onChange={(e) => {
                      e.stopPropagation();
                      void onToggleQuickTodo?.(t.id, e.target.checked);
                    }}
                  />
                  {t.matterCode && (
                    <span className="font-mono-code" style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-accent)" }}>
                      {t.matterCode}
                    </span>
                  )}
                  <span style={{ fontSize: 12.5, textDecoration: t.done ? "line-through" : undefined }}>
                    {t.title}
                  </span>
                </div>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11, padding: "2px 6px" }}
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={(e) => {
                    e.stopPropagation();
                    setEditingTodo(t);
                  }}
                >
                  <Edit3 size={11} />
                </button>
              </div>
            ))
          )}
        </div>

        {/* Section 3: Process Events */}
        <div className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 6 }}>
          <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)" }}>
            过程事件记录 ({dayEvents.length})
          </div>
          {dayEvents.length === 0 ? (
            <div style={{ fontSize: 11.5, color: "var(--c-text-muted)", padding: "4px 2px" }}>
              当日暂无案件事件纪要（如收到法院送达、快递或沟通记录可点右上「记案件事件」）
            </div>
          ) : (
            dayEvents.map((ev) => (
              <div
                key={ev.id}
                onClick={() => onOpenEventModal?.({ event: ev })}
                style={{
                  display: "flex",
                  flexDirection: "column",
                  gap: 3,
                  padding: "7px 9px",
                  borderRadius: 7,
                  background: "var(--c-bg-card)",
                  border: "1px solid color-mix(in srgb, var(--c-warning) 36%, var(--c-border-light))",
                  cursor: "pointer",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 5, flexWrap: "wrap" }}>
                    <span className="font-mono-code" style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)" }}>
                      {ev.matterCode}
                    </span>
                    <span className="dl-chip" style={{ fontSize: 10 }}>{ev.category}</span>
                    {ev.importance === "key" && <Star size={11} style={{ color: "var(--c-warning)" }} fill="currentColor" />}
                    <span style={{ fontSize: 12.5, fontWeight: 600 }}>{ev.title}</span>
                  </div>
                  <Edit3 size={11} style={{ color: "var(--c-text-muted)", flexShrink: 0 }} />
                </div>
                {ev.detail && (
                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", whiteSpace: "pre-wrap", lineHeight: 1.45 }}>
                    {ev.detail}
                  </div>
                )}
              </div>
            ))
          )}
        </div>
      </div>
    );
  };

  return (
    <div
      className="casy-responsive-2col"
      style={{
        display: "grid",
        gridTemplateColumns: companionVisible ? "minmax(0, 1.55fr) 340px" : "minmax(0, 1fr)",
        gap: 14,
        alignItems: "start",
      }}
    >
      {/* Main Calendar Canvas */}
      <div
        ref={calendarSurfaceRef}
        className="ui-card"
        style={{ padding: 14 }}
        onContextMenu={(e) => {
          if (selectedCalDate) {
            e.preventDefault();
            setSelectedCalDate(null);
          }
        }}
      >
        {/* Top Toolbar: Title + Scale Switcher + Zoom +/- + Layer Toggles + Navigation */}
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            marginBottom: 10,
            flexWrap: "wrap",
            gap: 8,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <Calendar size={16} style={{ color: "var(--c-primary)" }} />
            <span className="font-serif-sc" style={{ fontSize: 18, fontWeight: 700 }}>
              {viewportRange.label}
            </span>
            <div style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
              <button
                type="button"
                className="cal-scale-btn"
                title="缩小视野（年 ← 月 ← 双周 ← 周 ← 日 · 支持双指捏合 / Ctrl+滚轮）"
                disabled={calMode === "year"}
                onClick={() => applyScaleTransition(stepCalendarScale(calMode, "out"))}
              >
                <ZoomOut size={13} />
              </button>
              <div className="seg-tabs" style={{ padding: 2 }}>
                {SCALE_LABELS.map((sc) => (
                  <button
                    key={sc.id}
                    type="button"
                    className={`seg-tab ${calMode === sc.id ? "is-active" : ""}`}
                    style={{ fontSize: 11, padding: "2px 8px" }}
                    onClick={() => applyScaleTransition(sc.id)}
                  >
                    {sc.label}
                  </button>
                ))}
              </div>
              <button
                type="button"
                className="cal-scale-btn"
                title="放大细节（年 → 月 → 双周 → 周 → 日 · 支持双指张开 / Ctrl+滚轮）"
                disabled={calMode === "day"}
                onClick={() => applyScaleTransition(stepCalendarScale(calMode, "in"))}
              >
                <ZoomIn size={13} />
              </button>
            </div>
          </div>

          <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
            {/* Layer Chips */}
            <button
              type="button"
              className={showNodesLayer ? "pill-btn is-active" : "pill-btn"}
              style={{ fontSize: 10.5, padding: "2px 7px" }}
              onClick={() => setShowNodesLayer((v) => !v)}
            >
              排期
            </button>
            <button
              type="button"
              className={showTodosLayer ? "pill-btn is-active" : "pill-btn"}
              style={{ fontSize: 10.5, padding: "2px 7px" }}
              onClick={() => setShowTodosLayer((v) => !v)}
            >
              待办
            </button>
            <button
              type="button"
              className={showEventsLayer ? "pill-btn is-active" : "pill-btn"}
              style={{ fontSize: 10.5, padding: "2px 7px" }}
              onClick={() => setShowEventsLayer((v) => !v)}
            >
              事件
            </button>
            {onOpenEventModal && (
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11, padding: "3px 8px" }}
                onClick={() =>
                  onOpenEventModal({
                    matterCode: matterFilter !== "全部" ? matterFilter : undefined,
                    eventDate: selectedCalDate || calAnchorYmd || today,
                  })
                }
                title="记录过程事件（支持 AI 整理）"
              >
                <FileText size={11} /> + 记事件
              </button>
            )}

            <button
              type="button"
              className="btn-secondary"
              style={{ padding: "4px 8px" }}
              onClick={handleNavigatePrev}
              aria-label="上一周期"
            >
              <ChevronLeft size={14} />
            </button>
            <button
              type="button"
              className="btn-secondary"
              style={{ fontSize: 12 }}
              onClick={() => {
                syncCalendarFocusToYmd(today);
              }}
            >
              今天
            </button>
            <button
              type="button"
              className="btn-secondary"
              style={{ padding: "4px 8px" }}
              onClick={handleNavigateNext}
              aria-label="下一周期"
            >
              <ChevronRight size={14} />
            </button>
            {!companionVisible && (
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 8px" }}
                onClick={() => setCompanionManualOpen(true)}
                title="展开右侧清单与未排日期事项"
              >
                <PanelRightOpen size={13} /> 清单 ({scheduledCompanionCount})
              </button>
            )}
          </div>
        </div>

        {/* Subtle interaction hint line */}
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 8,
            flexWrap: "wrap",
            fontSize: 11,
            color: "var(--c-text-secondary)",
            marginBottom: 8,
          }}
        >
          <span>
            双指捏合 / Ctrl+滚轮缩放视图 · 左键选某天 · 右键取消选中恢复视图清单 · 双击某天展开编辑当天
          </span>
          {selectedCalDate && (
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 11, padding: "1px 7px", color: "var(--c-primary)" }}
              onClick={() => setSelectedCalDate(null)}
            >
              <RotateCcw size={10} /> 已选 {selectedCalDate}（右键/点此恢复当前视图列表）
            </button>
          )}
        </div>

        {/* YEAR VIEW */}
        {calMode === "year" && (
          <div className="cal-year-grid">
            {Array.from({ length: 12 }, (_, mIdx) => {
              const firstDay = new Date(calYear, mIdx, 1);
              const startWd = (firstDay.getDay() + 6) % 7;
              const daysCount = new Date(calYear, mIdx + 1, 0).getDate();
              const mm = String(mIdx + 1).padStart(2, "0");
              const monthCells: Array<{ ymd: string | null; d: number }> = [];
              for (let i = 0; i < startWd; i++) monthCells.push({ ymd: null, d: 0 });
              for (let d = 1; d <= daysCount; d++) {
                monthCells.push({ ymd: `${calYear}-${mm}-${String(d).padStart(2, "0")}`, d });
              }
              return (
                <div key={mIdx} className="cal-mini-month">
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      cursor: "pointer",
                    }}
                    onDoubleClick={() => {
                      setCalMonth(mIdx);
                      setCalAnchorYmd(`${calYear}-${mm}-01`);
                      setCalMode("month");
                    }}
                  >
                    <strong style={{ fontSize: 12.5, color: mIdx === calMonth ? "var(--c-primary)" : "var(--c-text-heading)" }}>
                      {mIdx + 1} 月
                    </strong>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 10.5, padding: "1px 6px" }}
                      onClick={() => {
                        setCalMonth(mIdx);
                        setCalAnchorYmd(`${calYear}-${mm}-01`);
                        setCalMode("month");
                      }}
                    >
                      进入月视图
                    </button>
                  </div>
                  <div className="cal-mini-days-grid">
                    {["一", "二", "三", "四", "五", "六", "日"].map((w) => (
                      <div key={w} style={{ textAlign: "center", fontSize: 9.5, color: "var(--c-text-muted)" }}>
                        {w}
                      </div>
                    ))}
                    {monthCells.map((cell, ci) => {
                      if (!cell.ymd) return <div key={ci} />;
                      const dayNodes = showNodesLayer ? nodesByDate.get(cell.ymd) ?? [] : [];
                      const dayTodos = showTodosLayer ? todosByDate.get(cell.ymd) ?? [] : [];
                      const dayEvents = showEventsLayer ? eventsByDate.get(cell.ymd) ?? [] : [];
                      const mark = marksByDate.get(cell.ymd);
                      const isToday = cell.ymd === today;
                      const isSel = cell.ymd === selectedCalDate;
                      const isHover = calDrag?.hoverYmd === cell.ymd;
                      const hasStatutory = dayNodes.some((n) => isStatutoryLocked(n) && !isNodeClosed(n.status));
                      return (
                        <div
                          key={cell.ymd}
                          data-cal-ymd={cell.ymd}
                          className={`cal-mini-day ${isSel ? "is-selected" : ""}`}
                          onClick={() => {
                            setSelectedCalDate(cell.ymd!);
                            syncCalendarFocusToYmd(cell.ymd!);
                          }}
                          onDoubleClick={() => setExpandedDayYmd(cell.ymd!)}
                          title={`${cell.ymd} · 排期 ${dayNodes.length} · 待办 ${dayTodos.length} · 事件 ${dayEvents.length}`}
                          style={{
                            border: isHover
                              ? "1.5px dashed var(--c-primary)"
                              : isToday
                              ? "1px solid var(--c-primary)"
                              : undefined,
                            background: isHover
                              ? "var(--c-bg-selected)"
                              : mark?.kind === "holiday"
                              ? "var(--c-danger-light)"
                              : undefined,
                            color: isToday ? "var(--c-primary)" : undefined,
                          }}
                        >
                          <span className="tabular-nums">{cell.d}</span>
                          <span style={{ display: "inline-flex", gap: 2, height: 5, alignItems: "center" }}>
                            {dayNodes.length > 0 && (
                              <span
                                style={{
                                  width: 4,
                                  height: 4,
                                  borderRadius: "50%",
                                  background: hasStatutory ? "var(--c-danger)" : "var(--c-primary)",
                                }}
                              />
                            )}
                            {dayTodos.length > 0 && (
                              <span
                                style={{
                                  width: 4,
                                  height: 4,
                                  borderRadius: "50%",
                                  background: "var(--c-accent)",
                                }}
                              />
                            )}
                            {dayEvents.length > 0 && (
                              <span
                                style={{
                                  width: 4,
                                  height: 4,
                                  borderRadius: "50%",
                                  background: "var(--c-warning)",
                                }}
                              />
                            )}
                          </span>
                        </div>
                      );
                    })}
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {/* DAY VIEW */}
        {calMode === "day" && renderDayWorkbenchContent((calAnchorYmd || today).slice(0, 10), false)}

        {/* MONTH / TWO_WEEK / WEEK GRID */}
        {(calMode === "month" || calMode === "two_week" || calMode === "week") && (
          <div style={{ display: "grid", gridTemplateColumns: "repeat(7, minmax(0, 1fr))", gap: 5 }}>
            {["一", "二", "三", "四", "五", "六", "日"].map((w) => (
              <div
                key={w}
                style={{
                  textAlign: "center",
                  fontSize: 11.5,
                  color: "var(--c-text-secondary)",
                  paddingBottom: 4,
                  fontWeight: 700,
                }}
              >
                周{w}
              </div>
            ))}
            {calendarCells.map((cell, idx) => {
              const minCellHeight = calMode === "month" ? 124 : calMode === "two_week" ? 185 : 240;
              if (!cell.ymd) {
                return <div key={idx} style={{ minHeight: minCellHeight }} />;
              }
              const dayNodes = showNodesLayer ? nodesByDate.get(cell.ymd) ?? [] : [];
              const dayTodos = showTodosLayer ? todosByDate.get(cell.ymd) ?? [] : [];
              const dayEvents = showEventsLayer ? eventsByDate.get(cell.ymd) ?? [] : [];
              const mark = marksByDate.get(cell.ymd);
              const isToday = cell.ymd === today;
              const isSelected = cell.ymd === selectedCalDate;
              const isHoverDrop = calDrag?.hoverYmd === cell.ymd;
              const maxShow = calMode === "week" ? 10 : calMode === "two_week" ? 7 : 4;

              // Interleave priority display up to maxShow
              const combined: Array<
                | { kind: "node"; item: NodeItem }
                | { kind: "todo"; item: QuickTodo }
                | { kind: "event"; item: ProcessEvent }
              > = [
                ...dayNodes.map((item) => ({ kind: "node" as const, item })),
                ...dayTodos.map((item) => ({ kind: "todo" as const, item })),
                ...dayEvents.map((item) => ({ kind: "event" as const, item })),
              ];

              return (
                <div
                  key={cell.ymd}
                  data-cal-ymd={cell.ymd}
                  onClick={() => {
                    setSelectedCalDate(cell.ymd!);
                    syncCalendarFocusToYmd(cell.ymd!);
                  }}
                  onDoubleClick={(ev) => {
                    ev.stopPropagation();
                    setExpandedDayYmd(cell.ymd!);
                  }}
                  style={{
                    minWidth: 0,
                    minHeight: minCellHeight,
                    borderRadius: 9,
                    padding: 6,
                    border: isHoverDrop
                      ? "2px dashed var(--c-primary)"
                      : isSelected || isToday
                      ? "1.5px solid var(--c-primary)"
                      : "1px solid var(--c-border-light)",
                    background: isHoverDrop
                      ? "var(--c-bg-selected)"
                      : isSelected
                      ? "color-mix(in srgb, var(--c-primary-light) 70%, var(--c-bg-page))"
                      : isToday
                      ? "var(--c-primary-light)"
                      : mark?.kind === "holiday"
                      ? "var(--c-holiday-stripe)"
                      : mark?.kind === "makeup_workday"
                      ? "var(--c-makeup-stripe)"
                      : "var(--c-bg-page)",
                    display: "flex",
                    flexDirection: "column",
                    gap: 4,
                    cursor: "pointer",
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 4, minWidth: 0 }}>
                      <span
                        className="tabular-nums"
                        style={{
                          fontSize: 12,
                          fontWeight: isToday || isSelected ? 700 : 600,
                          color: isToday || isSelected ? "var(--c-primary)" : "var(--c-text-secondary)",
                        }}
                      >
                        {cell.dayLabel}
                      </span>
                      {mark?.kind === "holiday" && (
                        <span
                          style={{
                            fontSize: 9.5,
                            fontWeight: 700,
                            color: "var(--c-danger)",
                            background: "var(--c-danger-light)",
                            borderRadius: 4,
                            padding: "0 4px",
                            whiteSpace: "nowrap",
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                          }}
                        >
                          休·{mark.label}
                        </span>
                      )}
                      {mark?.kind === "makeup_workday" && (
                        <span
                          style={{
                            fontSize: 9.5,
                            fontWeight: 700,
                            color: "var(--c-waiting)",
                            background: "var(--c-waiting-light)",
                            borderRadius: 4,
                            padding: "0 4px",
                            whiteSpace: "nowrap",
                          }}
                        >
                          班
                        </span>
                      )}
                    </div>
                    {onOpenTaskCreate && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: "0 3px", fontSize: 11 }}
                        title={`在 ${cell.ymd} 新建任务（双击格子可展开编辑当天）`}
                        onClick={(ev) => {
                          ev.stopPropagation();
                          onOpenTaskCreate({
                            dueDate: cell.ymd!,
                            matterCodes: matterFilter !== "全部" ? [matterFilter] : undefined,
                            mode: "single",
                          });
                        }}
                      >
                        <Plus size={11} />
                      </button>
                    )}
                  </div>

                  {combined.slice(0, maxShow).map((entry) => {
                    if (entry.kind === "node") {
                      const n = entry.item;
                      const m = matterByCode.get(n.matterCode);
                      const shortClient = m?.clientGroup || n.clientGroup || n.matterCode;
                      const closed = isNodeClosed(n.status);
                      const locked = isStatutoryLocked(n);
                      return (
                        <div
                          key={`node-${n.id}`}
                          onPointerDown={(ev) => startNodeDrag(ev, n)}
                          onDoubleClick={(ev) => ev.stopPropagation()}
                          title={`[排期节点·${shortClient}] ${n.title} (${n.status}) · 点击改详情`}
                          style={{
                            borderRadius: 5,
                            padding: "3px 5px",
                            background: closed
                              ? "var(--c-bg-subtle)"
                              : locked
                              ? "var(--c-danger-light)"
                              : "var(--c-bg-card)",
                            border: "1px solid var(--c-border-light)",
                            color: closed
                              ? "var(--c-text-secondary)"
                              : locked
                              ? "var(--c-danger)"
                              : "var(--c-text-heading)",
                            textDecoration: closed ? "line-through" : undefined,
                            fontSize: 11,
                            lineHeight: 1.3,
                            cursor: "grab",
                            userSelect: "none",
                            WebkitUserSelect: "none",
                            opacity:
                              calDrag?.kind === "node" && calDrag.id === n.nodeCode ? 0.45 : 1,
                          }}
                        >
                          <div
                            style={{
                              display: "flex",
                              alignItems: "center",
                              gap: 3,
                              fontWeight: 700,
                              fontSize: 9.5,
                              opacity: 0.85,
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                          >
                            {locked && <Lock size={9} />}
                            <span>{shortClient}</span>
                          </div>
                          <div style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                            {n.title}
                          </div>
                        </div>
                      );
                    }

                    if (entry.kind === "todo") {
                      const t = entry.item;
                      return (
                        <div
                          key={`todo-${t.id}`}
                          className="cal-pill-todo"
                          onPointerDown={(ev) => startTodoDrag(ev, t)}
                          onDoubleClick={(ev) => ev.stopPropagation()}
                          title={`[随手待办] ${t.title} · 点击编辑 / 拖拽改期`}
                          style={{
                            textDecoration: t.done ? "line-through" : undefined,
                            opacity:
                              calDrag?.kind === "todo" && calDrag.id === String(t.id)
                                ? 0.45
                                : t.done
                                ? 0.65
                                : 1,
                          }}
                        >
                          <input
                            type="checkbox"
                            checked={t.done}
                            onPointerDown={(ev) => ev.stopPropagation()}
                            onChange={(ev) => {
                              ev.stopPropagation();
                              void onToggleQuickTodo?.(t.id, ev.target.checked);
                            }}
                          />
                          <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", flex: 1 }}>
                            {t.title}
                          </span>
                        </div>
                      );
                    }

                    const evItem = entry.item;
                    return (
                      <div
                        key={`ev-${evItem.id}`}
                        className="cal-pill-event"
                        onClick={(ev) => {
                          ev.stopPropagation();
                          onOpenEventModal?.({ event: evItem });
                        }}
                        onDoubleClick={(ev) => ev.stopPropagation()}
                        title={`[过程事件·${evItem.category}] ${evItem.matterCode} ${evItem.title} · 点击查看/编辑`}
                      >
                        <FileText size={10} style={{ flexShrink: 0, color: "var(--c-warning)" }} />
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", flex: 1 }}>
                          {evItem.title}
                        </span>
                      </div>
                    );
                  })}

                  {combined.length > maxShow && (
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{
                        fontSize: 10.5,
                        color: "var(--c-primary)",
                        fontWeight: 600,
                        padding: "1px 4px",
                        alignSelf: "flex-start",
                      }}
                      title={`展开编辑 ${cell.ymd} 全部 ${combined.length} 项`}
                      onClick={(ev) => {
                        ev.stopPropagation();
                        setSelectedCalDate(cell.ymd!);
                        setExpandedDayYmd(cell.ymd!);
                      }}
                    >
                      +{combined.length - maxShow} 项展开
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Right Viewport-Driven Companion List + Smart Unscheduled Pool */}
      {companionVisible && (
        <div
          className="ui-card"
          style={{ overflow: "hidden", display: "flex", flexDirection: "column" }}
          onContextMenu={(e) => {
            if (selectedCalDate) {
              e.preventDefault();
              setSelectedCalDate(null);
            }
          }}
        >
          <div
            style={{
              padding: "11px 14px",
              borderBottom: "1px solid var(--c-border-light)",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: 6,
              flexWrap: "wrap",
            }}
          >
            <div style={{ minWidth: 0 }}>
              <strong style={{ fontSize: 13.5 }}>
                {selectedCalDate
                  ? `${selectedCalDate} 当日 (${scheduledCompanionCount})`
                  : `${viewportRange.label} (${scheduledCompanionCount})`}
              </strong>
              <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                {selectedCalDate ? "右键可取消选中恢复当前视图清单" : "随当前日历视野自动联动"}
              </div>
            </div>
            <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
              {selectedCalDate && onOpenTaskCreate && (
                <button
                  type="button"
                  className="btn-primary"
                  style={{ fontSize: 11, padding: "3px 8px" }}
                  onClick={() =>
                    onOpenTaskCreate({
                      dueDate: selectedCalDate,
                      matterCodes: matterFilter !== "全部" ? [matterFilter] : undefined,
                      mode: "single",
                    })
                  }
                >
                  <Plus size={11} /> 排期
                </button>
              )}
              {selectedCalDate && (
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11, padding: "3px 6px" }}
                  onClick={() => setExpandedDayYmd(selectedCalDate)}
                  title="展开当日日程编辑"
                >
                  展开
                </button>
              )}
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: "3px 5px" }}
                title="暂时收起右侧清单"
                onClick={() => setCompanionManualOpen(false)}
              >
                <PanelRightClose size={13} />
              </button>
            </div>
          </div>

          {/* Scheduled Companion Items */}
          <div className="ui-hairline-list" style={{ maxHeight: "48vh", overflowY: "auto" }}>
            {scheduledCompanionCount === 0 ? (
              <div style={{ padding: "18px 14px", textAlign: "center", fontSize: 12, color: "var(--c-text-secondary)" }}>
                {selectedCalDate
                  ? `${selectedCalDate} 暂无已排日程或事件（可直接从下方未排事项拖入格子）`
                  : `${viewportRange.label} 视野内暂无已排事项`}
              </div>
            ) : (
              <>
                {companionNodes.map((n) => {
                  const m = matterByCode.get(n.matterCode);
                  return (
                    <div
                      key={`cn-${n.id}`}
                      className="ui-hairline-row"
                      style={{ cursor: "pointer", userSelect: "none", WebkitUserSelect: "none" }}
                      onPointerDown={(ev) => startNodeDrag(ev, n)}
                      onClick={() => onInspectNode(n.nodeCode)}
                    >
                      <div style={{ minWidth: 0, width: "100%" }}>
                        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                          <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-primary)" }}>
                            {m ? formatShortCaseName(m) : n.matterCode}
                          </span>
                          <DeadlineChip
                            daysRemaining={n.daysRemaining}
                            status={n.status}
                            needsReview={n.needsReview}
                            dateCertainty={n.dateCertainty}
                            dueDate={n.dueDate}
                            windowLabel={n.windowLabel}
                          />
                        </div>
                        <div style={{ fontSize: 12.5, fontWeight: 600, marginTop: 3 }}>{n.title}</div>
                        <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 2 }}>
                          {formatSmartNodeDate(n).primaryLabel} · {n.status}
                        </div>
                      </div>
                    </div>
                  );
                })}

                {companionTodos.map((t) => (
                  <div
                    key={`ct-${t.id}`}
                    className="ui-hairline-row"
                    style={{ cursor: "pointer", userSelect: "none", WebkitUserSelect: "none" }}
                    onPointerDown={(ev) => startTodoDrag(ev, t)}
                    onClick={() => setEditingTodo(t)}
                  >
                    <div style={{ display: "flex", alignItems: "center", gap: 8, width: "100%" }}>
                      <input
                        type="checkbox"
                        checked={t.done}
                        onPointerDown={(e) => e.stopPropagation()}
                        onChange={(e) => {
                          e.stopPropagation();
                          void onToggleQuickTodo?.(t.id, e.target.checked);
                        }}
                      />
                      <div style={{ minWidth: 0, flex: 1 }}>
                        <div style={{ fontSize: 12.5, fontWeight: 600, textDecoration: t.done ? "line-through" : undefined }}>
                          {t.title}
                        </div>
                        <div className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                          随手待办 · {t.dueDate} {t.matterCode ? `· ${t.matterCode}` : ""}
                        </div>
                      </div>
                    </div>
                  </div>
                ))}

                {companionEvents.map((ev) => (
                  <div
                    key={`ce-${ev.id}`}
                    className="ui-hairline-row"
                    style={{ cursor: "pointer" }}
                    onClick={() => onOpenEventModal?.({ event: ev })}
                  >
                    <div style={{ minWidth: 0, width: "100%" }}>
                      <div style={{ display: "flex", alignItems: "center", gap: 5, flexWrap: "wrap" }}>
                        <span className="font-mono-code" style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)" }}>
                          {ev.matterCode}
                        </span>
                        <span className="dl-chip" style={{ fontSize: 10 }}>{ev.category}</span>
                        {ev.importance === "key" && <Star size={10} style={{ color: "var(--c-warning)" }} fill="currentColor" />}
                      </div>
                      <div style={{ fontSize: 12.5, fontWeight: 600, marginTop: 2 }}>{ev.title}</div>
                      <div className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                        过程事件 · {ev.eventDate}
                      </div>
                    </div>
                  </div>
                ))}
              </>
            )}
          </div>

          {/* Unscheduled Pool (Hidden/Collapsed when scheduled items exist unless toggled, auto-shown when 0 scheduled) */}
          <div className="cal-unscheduled-box">
            <button
              type="button"
              className="btn-ghost"
              style={{
                width: "100%",
                justifyContent: "space-between",
                padding: "9px 14px",
                fontSize: 12,
                fontWeight: 700,
                borderRadius: 0,
              }}
              onClick={() => setUnscheduledManualOpen(unscheduledCollapsed)}
            >
              <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                {unscheduledCollapsed ? <ChevronRight size={13} /> : <ChevronDown size={13} />}
                未排日期事项 ({unscheduledCount})
              </span>
              <span style={{ fontSize: 10.5, fontWeight: 400, color: "var(--c-text-secondary)" }}>
                {unscheduledCollapsed ? "当前有已排项·点此展开" : "拖拽至左侧日期格排期"}
              </span>
            </button>

            {!unscheduledCollapsed && (
              <div className="ui-hairline-list" style={{ maxHeight: "30vh", overflowY: "auto", borderTop: "1px solid var(--c-border-light)" }}>
                {unscheduledCount === 0 ? (
                  <div style={{ padding: "10px 14px", fontSize: 11.5, color: "var(--c-text-muted)", textAlign: "center" }}>
                    暂无未排日期的节点或待办（近期 14 日待办 {agendaFallbackNodes.length} 项均已明确日期）
                  </div>
                ) : (
                  <>
                    {unscheduledNodes.map((n) => {
                      const m = matterByCode.get(n.matterCode);
                      return (
                        <div
                          key={`un-${n.id}`}
                          className="ui-hairline-row"
                          style={{ cursor: "grab", userSelect: "none", WebkitUserSelect: "none" }}
                          onPointerDown={(ev) => startNodeDrag(ev, n)}
                          onClick={() => onInspectNode(n.nodeCode)}
                          title="拖拽到日历任意一天排期，或点击修改详情"
                        >
                          <div style={{ minWidth: 0, width: "100%" }}>
                            <div style={{ display: "flex", alignItems: "center", gap: 5, flexWrap: "wrap" }}>
                              <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)" }}>
                                {m ? formatShortCaseName(m) : n.matterCode}
                              </span>
                              <span className="dl-chip" style={{ fontSize: 10 }}>{n.dateCertainty || "待定"}</span>
                            </div>
                            <div style={{ fontSize: 12.5, fontWeight: 600, marginTop: 2 }}>{n.title}</div>
                          </div>
                        </div>
                      );
                    })}
                    {unscheduledTodos.map((t) => (
                      <div
                        key={`ut-${t.id}`}
                        className="ui-hairline-row"
                        style={{ cursor: "grab", userSelect: "none", WebkitUserSelect: "none" }}
                        onPointerDown={(ev) => startTodoDrag(ev, t)}
                        onClick={() => setEditingTodo(t)}
                        title="拖拽到日历任意一天排期，或点击编辑待办"
                      >
                        <div style={{ display: "flex", alignItems: "center", gap: 8, width: "100%" }}>
                          <input
                            type="checkbox"
                            checked={t.done}
                            onPointerDown={(e) => e.stopPropagation()}
                            onChange={(e) => {
                              e.stopPropagation();
                              void onToggleQuickTodo?.(t.id, e.target.checked);
                            }}
                          />
                          <div style={{ minWidth: 0, flex: 1 }}>
                            <div style={{ fontSize: 12.5, fontWeight: 600 }}>{t.title}</div>
                            <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                              未排期随手待办 {t.matterCode ? `· ${t.matterCode}` : ""}
                            </div>
                          </div>
                        </div>
                      </div>
                    ))}
                  </>
                )}
              </div>
            )}
          </div>
        </div>
      )}

      {/* Double-Click Expanded Day Workbench Modal */}
      {expandedDayYmd && (
        <div
          className="casy-modal-backdrop"
          data-state="open"
          onClick={() => setExpandedDayYmd(null)}
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 92,
            background: "var(--c-overlay)",
            display: "flex",
            justifyContent: "center",
            alignItems: "center",
            padding: 18,
          }}
        >
          <div
            className="ui-card casy-dialog"
            data-state="open"
            onClick={(e) => e.stopPropagation()}
            style={{
              width: "min(760px, 94vw)",
              maxHeight: "88vh",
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
                gap: 8,
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                <strong style={{ fontSize: 14.5 }}>当日日程编辑 · {expandedDayYmd}</strong>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ padding: "2px 6px" }}
                  onClick={() => setExpandedDayYmd((d) => (d ? addCalendarDays(d, -1) : null))}
                  title="前一天"
                >
                  <ChevronLeft size={14} />
                </button>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ padding: "2px 6px" }}
                  onClick={() => setExpandedDayYmd((d) => (d ? addCalendarDays(d, 1) : null))}
                  title="后一天"
                >
                  <ChevronRight size={14} />
                </button>
              </div>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: 4 }}
                onClick={() => setExpandedDayYmd(null)}
                aria-label="关闭当日编辑"
              >
                <X size={15} />
              </button>
            </div>
            <div style={{ padding: 16, overflowY: "auto" }}>
              {renderDayWorkbenchContent(expandedDayYmd, true)}
            </div>
          </div>
        </div>
      )}

      {/* QuickTodo Inline Edit Modal */}
      {editingTodo && (
        <div
          className="casy-modal-backdrop"
          data-state="open"
          onClick={() => setEditingTodo(null)}
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 98,
            background: "var(--c-overlay)",
            display: "flex",
            justifyContent: "center",
            alignItems: "center",
            padding: 18,
          }}
        >
          <div
            className="ui-card casy-dialog"
            data-state="open"
            onClick={(e) => e.stopPropagation()}
            style={{ width: "min(440px, 92vw)", padding: 16, display: "flex", flexDirection: "column", gap: 11 }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong style={{ fontSize: 14 }}>编辑随手待办</strong>
              <button type="button" className="btn-ghost" style={{ padding: 4 }} onClick={() => setEditingTodo(null)}>
                <X size={14} />
              </button>
            </div>
            <input
              className="input-token"
              value={todoDraftTitle}
              onChange={(e) => setTodoDraftTitle(e.target.value)}
              placeholder="待办内容"
              onKeyDown={(e) => {
                if (isImeComposing(e)) return;
                if (e.key === "Enter") {
                  e.preventDefault();
                  void handleSaveTodoEdit();
                }
              }}
            />
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
              <input
                type="date"
                className="input-token font-mono-code"
                value={todoDraftDue}
                onChange={(e) => setTodoDraftDue(e.target.value)}
              />
              <CustomSelect
                width="100%"
                value={todoDraftMatter}
                onChange={setTodoDraftMatter}
                options={[
                  { value: "", label: "不关联特定案件" },
                  ...matters.map((m) => ({ value: m.matterCode, label: m.matterCode })),
                ]}
              />
            </div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
              {onDeleteQuickTodo ? (
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ color: "var(--c-danger)", fontSize: 12 }}
                  onClick={() => {
                    const id = editingTodo.id;
                    setEditingTodo(null);
                    void onDeleteQuickTodo(id).then(() =>
                      onTriggerSeal("随手待办已删除", editingTodo.title, "oxblood")
                    );
                  }}
                >
                  <Trash2 size={12} /> 删除
                </button>
              ) : (
                <span />
              )}
              <div style={{ display: "flex", gap: 8 }}>
                <button type="button" className="btn-secondary" onClick={() => setEditingTodo(null)}>
                  取消
                </button>
                <button type="button" className="btn-primary" disabled={!todoDraftTitle.trim()} onClick={() => void handleSaveTodoEdit()}>
                  保存
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Pointer Drag Ghost */}
      {calDrag && (
        <div
          style={{
            position: "fixed",
            left: calDrag.x + 12,
            top: calDrag.y + 12,
            zIndex: 145,
            pointerEvents: "none",
            padding: "6px 11px",
            borderRadius: 8,
            background: "var(--c-bg-elevated)",
            border: `1.5px solid ${calDrag.locked ? "var(--c-danger)" : "var(--c-primary)"}`,
            boxShadow: "var(--c-shadow-pop)",
            fontSize: 11.5,
            fontWeight: 700,
          }}
        >
          {calDrag.locked && "🔒 "}
          {calDrag.title}
          {calDrag.hoverYmd && (
            <span
              className="font-mono-code"
              style={{ marginLeft: 8, color: calDrag.locked ? "var(--c-danger)" : "var(--c-primary)" }}
            >
              {calDrag.locked ? "受保护(按住⌥改期)" : `→ ${calDrag.hoverYmd}`}
            </span>
          )}
        </div>
      )}
    </div>
  );
};
