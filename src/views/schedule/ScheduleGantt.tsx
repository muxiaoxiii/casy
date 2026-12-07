import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  CalendarPlus,
  ChevronDown,
  ChevronRight,
  Crosshair,
  Diamond,
  Edit3,
  GitCommitHorizontal,
  GripVertical,
  Lock,
  PanelLeftClose,
  PanelLeftOpen,
  Plus,
  Sparkles,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { AiPreviewFillCard } from "../../components/AiPreviewFillCard";
import { CustomSelect, LinearStatusGlyph } from "../../components/ui/Primitives";
import { buildFallbackEventDraftPreview } from "../../lib/aiPreviewFallback";
import {
  COMPANION_HIT_ATTRS,
  formatCompanionSummaryLabel,
  shouldAutoCollapseCompanionPool,
} from "../../lib/companionPool";
import { acquireDragSelectionLock, beginPointerDrag, setInternalDragActive } from "../../lib/dragState";
import { api } from "../../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../../lib/keyboard";
import {
  addCalendarDays,
  formatShortCaseName,
  isNodeClosed,
  isStatutoryLocked,
  isWaitingOfficial,
  isWbsL1,
  isWbsL2,
} from "../../lib/nodeSemantics";
import { computeAnchoredScrollLeft, useContinuousWheelZoom } from "../../lib/useWheelZoom";
import { useViewMemory } from "../../lib/viewMemory";
import type {
  CalendarDayMark,
  EventAiDraftPreview,
  Matter,
  NodeDependency,
  NodeItem,
  ProcessEvent,
} from "../../lib/types";
import type { NodeOptimisticPatch } from "./ScheduleBoard";
import { canInlineEditDueDate, isDependencyViolated, isNodeDateProtected } from "./scheduleHelpers";

interface Props {
  nodes: NodeItem[];
  matters: Matter[];
  today: string;
  orderNodes: (list: NodeItem[]) => Array<{ node: NodeItem; depth: number }>;
  onUpdateNodeOptimistic: (nodeCode: string, patch: NodeOptimisticPatch) => Promise<NodeItem | void>;
  onInspectNode: (nodeCode: string) => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
  events?: ProcessEvent[];
  onCreateEvent?: (opts?: { matterCode?: string; eventDate?: string; rawText?: string }) => void;
  onInspectEvent?: (ev: ProcessEvent) => void;
  onPromoteEventToNode?: (
    ev: ProcessEvent,
    dueDate?: string,
    nodeKind?: string
  ) => Promise<NodeItem | void> | void;
  onCreateNode?: (input: {
    matterCode: string;
    title: string;
    nodeKind?: string;
    dateCertainty?: string;
    startDate?: string;
    dueDate?: string;
  }) => Promise<NodeItem | void> | void;
}

const LEFT_COL_WIDTH = 300;
const NODE_KIND_OPTIONS = [
  "内部任务",
  "法定期限",
  "开庭/口审",
  "待客户决策",
  "待澄清事项",
  "WBS工作项",
];

function parseMs(ymd: string): number | null {
  if (!ymd || ymd.length < 10) return null;
  const ms = Date.parse(`${ymd.slice(0, 10)}T00:00:00Z`);
  return Number.isNaN(ms) ? null : ms;
}

function clampCoord(val: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, val));
}

export const ScheduleGantt: React.FC<Props> = ({
  nodes,
  matters,
  today,
  orderNodes,
  onUpdateNodeOptimistic,
  onInspectNode,
  onTriggerSeal,
  events = [],
  onCreateEvent,
  onInspectEvent,
  onPromoteEventToNode,
  onCreateNode,
}) => {
  const [pxPerDay, setPxPerDay] = useViewMemory<number>("schedule.ganttPxPerDay", 16);
  const [collapseL2, setCollapseL2] = useViewMemory<boolean>("schedule.ganttCollapseL2", false);
  const [showEvents, setShowEvents] = useViewMemory<boolean>("schedule.ganttShowEvents", true);
  const [leftCollapsed, setLeftCollapsed] = useViewMemory<boolean>("schedule.gantt.leftCollapsed", false);
  const [onlyKeyEvents, setOnlyKeyEvents] = useState(false);

  const [ganttRangeDaysBack, setGanttRangeDaysBack] = useState<number>(21);
  const [ganttRangeDaysForward, setGanttRangeDaysForward] = useState<number>(120);
  const [extraDaysBack, setExtraDaysBack] = useState<number>(0);
  const [extraDaysForward, setExtraDaysForward] = useState<number>(0);
  const [leftEdgeHint, setLeftEdgeHint] = useState<boolean>(false);
  const [calendarMarks, setCalendarMarks] = useState<CalendarDayMark[]>([]);
  const [dependencies, setDependencies] = useState<NodeDependency[]>([]);
  const [presetScrollTick, setPresetScrollTick] = useState(0);
  const ganttScrollRef = useRef<HTMLDivElement | null>(null);

  const historyUnlockedRef = useRef(false);
  const leftArmedAtRef = useRef(0);
  const lastLeftEdgeWheelRef = useRef(0);
  const pendingPrependPxRef = useRef(0);
  const lastExtendAtRef = useRef(0);
  const leftHintTimerRef = useRef<number | null>(null);
  const pxPerDayRef = useRef(pxPerDay);
  pxPerDayRef.current = pxPerDay;

  const leftColWidth = leftCollapsed ? 0 : LEFT_COL_WIDTH;

  // Case dependency-chain focus (left-click to focus, right-click to restore global)
  const [focusedMatterCode, setFocusedMatterCode] = useState<string | null>(null);

  // Left-side unscheduled companion pool
  const [manualUnscheduledOpen, setManualUnscheduledOpen] = useState<boolean | null>(null);
  const [unscheduledDrag, setUnscheduledDrag] = useState<{
    node: NodeItem;
    clientX: number;
    clientY: number;
    hoverYmd: string | null;
    altKey: boolean;
  } | null>(null);
  const dragAltKeyRef = useRef(false);

  // Bar drag preview
  const [barPreview, setBarPreview] = useState<{
    nodeCode: string;
    startDate: string;
    dueDate: string;
    isInternalTrack: boolean;
    lockedDueDate: string;
    clientX: number;
    clientY: number;
  } | null>(null);

  // ProcessEvent diamond popover
  const [eventPopover, setEventPopover] = useState<{
    event: ProcessEvent;
    x: number;
    y: number;
  } | null>(null);
  const [promotingEventId, setPromotingEventId] = useState<number | null>(null);

  // Double-click inline bar editor
  const [editingBarNode, setEditingBarNode] = useState<{
    node: NodeItem;
    title: string;
    startDate: string;
    dueDate: string;
    overrideLock: boolean;
    x: number;
    y: number;
  } | null>(null);
  const [savingInlineBar, setSavingInlineBar] = useState(false);

  // Compact header AI quick-add node
  const [quickAddOpen, setQuickAddOpen] = useState(false);
  const [quickAddRaw, setQuickAddRaw] = useState("");
  const [quickAddMatter, setQuickAddMatter] = useState("");
  const [quickAddDate, setQuickAddDate] = useState(today);
  const [quickAddLoading, setQuickAddLoading] = useState(false);
  const [quickAddPreview, setQuickAddPreview] = useState<EventAiDraftPreview | null>(null);
  const [quickAddDraftTitle, setQuickAddDraftTitle] = useState("");
  const [quickAddDraftDue, setQuickAddDraftDue] = useState("");
  const [quickAddDraftKind, setQuickAddDraftKind] = useState("内部任务");
  const [quickAddSaving, setQuickAddSaving] = useState(false);
  const [localCreatedNodes, setLocalCreatedNodes] = useState<NodeItem[]>([]);

  useOverlayEscape(Boolean(eventPopover), () => setEventPopover(null));
  useOverlayEscape(Boolean(editingBarNode), () => setEditingBarNode(null));
  useOverlayEscape(quickAddOpen && !eventPopover && !editingBarNode, () => setQuickAddOpen(false));

  // Merge optimistically created local nodes until parent props refresh
  const mergedNodes = useMemo(() => {
    if (localCreatedNodes.length === 0) return nodes;
    const existing = new Set(nodes.map((n) => n.nodeCode));
    const extras = localCreatedNodes.filter((n) => !existing.has(n.nodeCode));
    return extras.length > 0 ? [...nodes, ...extras] : nodes;
  }, [nodes, localCreatedNodes]);

  useEffect(() => {
    if (localCreatedNodes.length === 0) return;
    const existing = new Set(nodes.map((n) => n.nodeCode));
    setLocalCreatedNodes((prev) => {
      const next = prev.filter((n) => !existing.has(n.nodeCode));
      return next.length === prev.length ? prev : next;
    });
  }, [nodes, localCreatedNodes.length]);

  useEffect(() => {
    if (!quickAddMatter && matters.length > 0) {
      setQuickAddMatter(focusedMatterCode || matters[0].matterCode);
    }
  }, [quickAddMatter, matters, focusedMatterCode]);

  // Non-passive cursor-anchored continuous wheel zoom (Ctrl/Cmd + Wheel or trackpad pinch)
  useContinuousWheelZoom({
    containerRef: ganttScrollRef,
    value: pxPerDay,
    min: 4,
    max: 48,
    step: 2,
    onChange: setPxPerDay,
    onZoomAnchor: ({ clientX, prevValue, nextValue }) => {
      const el = ganttScrollRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      el.scrollLeft = computeAnchoredScrollLeft({
        prevScrollLeft: el.scrollLeft,
        containerLeft: rect.left,
        clientX,
        stickyLeftWidth: leftColWidth,
        prevValue,
        nextValue,
      });
    },
  });

  const totalDaysBack = ganttRangeDaysBack + extraDaysBack;
  const totalDaysForward = ganttRangeDaysForward + extraDaysForward;

  const matterByCode = useMemo(() => new Map(matters.map((m) => [m.matterCode, m])), [matters]);
  const ganttStartYmd = useMemo(() => addCalendarDays(today, -totalDaysBack), [today, totalDaysBack]);
  const ganttEndYmd = useMemo(() => addCalendarDays(today, totalDaysForward), [today, totalDaysForward]);
  const ganttTotalDays = totalDaysBack + totalDaysForward + 1;
  const ganttWidthPx = Math.max(820, ganttTotalDays * pxPerDay);
  const ganttStartMs = parseMs(ganttStartYmd) ?? Date.now();
  const isMacroMode = pxPerDay <= 10;
  const zoomTierLabel = pxPerDay <= 10 ? "全景案期" : pxPerDay >= 25 ? "日览详图" : "周览控制";

  const clearLeftHintTimer = useCallback(() => {
    if (leftHintTimerRef.current !== null) {
      window.clearTimeout(leftHintTimerRef.current);
      leftHintTimerRef.current = null;
    }
  }, []);

  const resetTimelineExtensions = useCallback(() => {
    setExtraDaysBack(0);
    setExtraDaysForward(0);
    historyUnlockedRef.current = false;
    leftArmedAtRef.current = 0;
    lastLeftEdgeWheelRef.current = 0;
    pendingPrependPxRef.current = 0;
    lastExtendAtRef.current = 0;
    clearLeftHintTimer();
    setLeftEdgeHint(false);
  }, [clearLeftHintTimer]);

  const expandPastHistory = useCallback(() => {
    const currentPx = pxPerDayRef.current;
    const chunkDays = currentPx <= 10 ? 120 : 60;
    historyUnlockedRef.current = true;
    lastExtendAtRef.current = Date.now();
    clearLeftHintTimer();
    setLeftEdgeHint(false);
    pendingPrependPxRef.current += chunkDays * currentPx;
    setExtraDaysBack((d) => d + chunkDays);
  }, [clearLeftHintTimer]);

  useEffect(() => {
    return () => {
      clearLeftHintTimer();
    };
  }, [clearLeftHintTimer]);

  useLayoutEffect(() => {
    if (pendingPrependPxRef.current > 0 && ganttScrollRef.current) {
      ganttScrollRef.current.scrollLeft += pendingPrependPxRef.current;
      pendingPrependPxRef.current = 0;
    }
  }, [extraDaysBack, pxPerDay]);

  useEffect(() => {
    const el = ganttScrollRef.current;
    if (!el) return;

    const handleLeftDetentWheel = (e: WheelEvent) => {
      if (e.ctrlKey || e.metaKey) return;
      const dx =
        Math.abs(e.deltaX) >= Math.abs(e.deltaY)
          ? e.deltaX
          : e.shiftKey
          ? e.deltaY
          : 0;
      if (dx >= -6 || el.scrollLeft > 4) return;

      const now = Date.now();
      if (!historyUnlockedRef.current) {
        if (now - leftArmedAtRef.current > 2600) {
          leftArmedAtRef.current = now;
          lastLeftEdgeWheelRef.current = now;
          setLeftEdgeHint(true);
          clearLeftHintTimer();
          leftHintTimerRef.current = window.setTimeout(() => {
            setLeftEdgeHint(false);
            leftHintTimerRef.current = null;
          }, 2400);
          return;
        }
        const sinceLastWheel = now - lastLeftEdgeWheelRef.current;
        lastLeftEdgeWheelRef.current = now;
        if (sinceLastWheel >= 300) {
          expandPastHistory();
        }
      } else if (now - lastExtendAtRef.current > 250) {
        lastExtendAtRef.current = now;
        expandPastHistory();
      }
    };

    el.addEventListener("wheel", handleLeftDetentWheel, { passive: true });
    return () => {
      el.removeEventListener("wheel", handleLeftDetentWheel);
    };
  }, [clearLeftHintTimer, expandPastHistory]);

  useEffect(() => {
    let active = true;
    api
      .listCalendarMarks(ganttStartYmd, ganttEndYmd)
      .then((res) => {
        if (active) setCalendarMarks(res);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [ganttStartYmd, ganttEndYmd]);

  useEffect(() => {
    let active = true;
    api
      .nodeDepList()
      .then((res) => {
        if (active) setDependencies(res);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [nodes]);

  const marksByDate = useMemo(() => {
    const map = new Map<string, CalendarDayMark>();
    for (const m of calendarMarks) map.set(m.date, m);
    return map;
  }, [calendarMarks]);

  const scopedNodes = useMemo(() => {
    const base = focusedMatterCode
      ? mergedNodes.filter((n) => n.matterCode === focusedMatterCode)
      : mergedNodes;
    if (!collapseL2) return base;
    return base.filter((n) => !isWbsL2(n));
  }, [mergedNodes, focusedMatterCode, collapseL2]);

  const scheduledNodes = useMemo(() => {
    return scopedNodes.filter((n) => Boolean(n.dueDate));
  }, [scopedNodes]);

  const unscheduledNodes = useMemo(() => {
    return scopedNodes.filter((n) => !n.dueDate && !isNodeClosed(n.status));
  }, [scopedNodes]);

  const isUnscheduledCollapsed = shouldAutoCollapseCompanionPool(
    scheduledNodes.length,
    manualUnscheduledOpen
  );

  const ganttRows = useMemo(() => {
    return orderNodes(scheduledNodes);
  }, [scheduledNodes, orderNodes]);

  // Macro case campaign aggregation (pxPerDay <= 10)
  const macroCampaignRows = useMemo(() => {
    if (!isMacroMode) return [];
    const byMatter = new Map<string, NodeItem[]>();
    for (const n of scheduledNodes) {
      const list = byMatter.get(n.matterCode) ?? [];
      list.push(n);
      byMatter.set(n.matterCode, list);
    }
    const rows: Array<{
      matterCode: string;
      matter?: Matter;
      shortCase: string;
      earliestStart: string;
      furthestDue: string;
      openCount: number;
      overdueCount: number;
      totalCount: number;
      statusLabel: string;
    }> = [];

    for (const [mc, list] of byMatter.entries()) {
      let earliestStart = "9999-12-31";
      let furthestDue = "0000-01-01";
      let openCount = 0;
      let overdueCount = 0;
      for (const n of list) {
        const s = n.internalDraftStart || n.startDate || n.dueDate || today;
        const d = n.dueDate || n.startDate || today;
        if (s < earliestStart) earliestStart = s;
        if (d > furthestDue) furthestDue = d;
        if (!isNodeClosed(n.status)) {
          openCount += 1;
          if (!isWaitingOfficial(n) && n.isOverdue) overdueCount += 1;
        }
      }
      const m = matterByCode.get(mc);
      const statusLabel =
        overdueCount > 0
          ? `逾期 ${overdueCount}`
          : openCount > 0
          ? m?.healthStatus || "推进中"
          : "已完结";
      rows.push({
        matterCode: mc,
        matter: m,
        shortCase: m ? formatShortCaseName(m) : mc,
        earliestStart: earliestStart === "9999-12-31" ? today : earliestStart,
        furthestDue: furthestDue === "0000-01-01" ? today : furthestDue,
        openCount,
        overdueCount,
        totalCount: list.length,
        statusLabel,
      });
    }
    return rows.sort((a, b) => a.earliestStart.localeCompare(b.earliestStart));
  }, [isMacroMode, scheduledNodes, matterByCode, today]);

  // ProcessEvents within visible timeline range
  const eventsInRange = useMemo(() => {
    if (!events || events.length === 0) return [];
    return events
      .filter((ev) => {
        if (focusedMatterCode && ev.matterCode !== focusedMatterCode) return false;
        if (onlyKeyEvents && ev.importance !== "key") return false;
        const ymd = (ev.eventDate || "").slice(0, 10);
        return Boolean(ymd && ymd >= ganttStartYmd && ymd <= ganttEndYmd);
      })
      .sort((a, b) => a.eventDate.localeCompare(b.eventDate));
  }, [events, focusedMatterCode, onlyKeyEvents, ganttStartYmd, ganttEndYmd]);

  const ganttDayHeaders = useMemo(() => {
    const months: Array<{ label: string; leftPx: number; widthPx: number }> = [];
    const ticks: Array<{ ymd: string; label: string; leftPx: number; mark?: CalendarDayMark; isMonday: boolean }> = [];
    const allDays: Array<{ ymd: string; leftPx: number }> = [];
    let curMonth = "";
    let monthStartIdx = 0;

    for (let i = 0; i < ganttTotalDays; i++) {
      const ymd = addCalendarDays(ganttStartYmd, i);
      allDays.push({ ymd, leftPx: i * pxPerDay });
      const ym = ymd.slice(0, 7);
      if (ym !== curMonth) {
        if (curMonth) {
          months.push({
            label: curMonth,
            leftPx: monthStartIdx * pxPerDay,
            widthPx: (i - monthStartIdx) * pxPerDay,
          });
        }
        curMonth = ym;
        monthStartIdx = i;
      }
      const d = new Date(`${ymd}T00:00:00Z`);
      const dow = d.getUTCDay();
      const dayNum = Number(ymd.slice(8, 10));
      const isMonday = dow === 1;
      const mark = marksByDate.get(ymd);
      const showTick =
        pxPerDay >= 24 ||
        (pxPerDay >= 12 && (isMonday || dayNum === 1)) ||
        (pxPerDay < 12 && dayNum === 1);
      if (showTick || (pxPerDay >= 10 && mark)) {
        ticks.push({
          ymd,
          label: showTick ? (pxPerDay >= 24 ? ymd.slice(8, 10) : ymd.slice(5)) : "",
          leftPx: i * pxPerDay,
          mark,
          isMonday,
        });
      }
    }
    if (curMonth) {
      months.push({
        label: curMonth,
        leftPx: monthStartIdx * pxPerDay,
        widthPx: (ganttTotalDays - monthStartIdx) * pxPerDay,
      });
    }
    return { months, ticks, allDays };
  }, [ganttStartYmd, ganttTotalDays, pxPerDay, marksByDate]);

  const latestTodayAnchorRef = useRef(0);
  latestTodayAnchorRef.current = Math.max(
    0,
    totalDaysBack * pxPerDay - Math.round(pxPerDay * 3)
  );

  const scrollGanttToToday = () => {
    const hadExtraRange = extraDaysBack !== 0 || extraDaysForward !== 0;
    resetTimelineExtensions();
    if (hadExtraRange) {
      setPresetScrollTick((t) => t + 1);
      return;
    }
    const el = ganttScrollRef.current;
    if (!el) return;
    el.scrollTo({
      left: Math.max(0, totalDaysBack * pxPerDay - Math.round(pxPerDay * 3)),
      behavior: "smooth",
    });
  };

  useEffect(() => {
    const t = window.setTimeout(() => {
      const el = ganttScrollRef.current;
      if (!el) return;
      el.scrollTo({ left: latestTodayAnchorRef.current, behavior: "smooth" });
    }, 60);
    return () => window.clearTimeout(t);
  }, [presetScrollTick]);

  const handleGanttScroll = (e: React.UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    const now = Date.now();
    if (
      el.scrollWidth - (el.scrollLeft + el.clientWidth) < 260 &&
      now - lastExtendAtRef.current > 250
    ) {
      lastExtendAtRef.current = now;
      const chunkDays = pxPerDay <= 10 ? 120 : 60;
      setExtraDaysForward((d) => d + chunkDays);
    }
  };

  const ROW_H = pxPerDay > 10 ? 54 : 46;

  const rowGeometryByCode = useMemo(() => {
    const map = new Map<
      string,
      { rowIdx: number; cy: number; startX: number; dueX: number; dueDate: string; rawDueDate: string }
    >();
    ganttRows.forEach(({ node: n }, rowIdx) => {
      const sYmd = n.internalDraftStart || n.startDate || n.dueDate || today;
      const dYmd = n.dueDate || n.startDate || today;
      const sMs = parseMs(sYmd) ?? ganttStartMs;
      const dMs = parseMs(dYmd) ?? sMs;
      const startX = ((Math.min(sMs, dMs) - ganttStartMs) / 86400_000) * pxPerDay;
      const dueX = ((Math.max(sMs, dMs) - ganttStartMs) / 86400_000 + 1) * pxPerDay;
      map.set(n.nodeCode, {
        rowIdx,
        cy: rowIdx * ROW_H + ROW_H / 2,
        startX,
        dueX,
        dueDate: dYmd,
        rawDueDate: n.dueDate || "",
      });
    });
    return map;
  }, [ganttRows, ganttStartMs, pxPerDay, today, ROW_H]);

  const startUnscheduledPointerDrag = (e: React.PointerEvent, n: NodeItem) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    dragAltKeyRef.current = e.altKey;

    const onKeyTrack = (ke: KeyboardEvent) => {
      dragAltKeyRef.current = ke.altKey;
    };
    const onMoveTrack = (pe: PointerEvent) => {
      dragAltKeyRef.current = pe.altKey;
    };
    window.addEventListener("keydown", onKeyTrack);
    window.addEventListener("keyup", onKeyTrack);
    window.addEventListener("pointermove", onMoveTrack);

    const stopAltTrack = () => {
      window.removeEventListener("keydown", onKeyTrack);
      window.removeEventListener("keyup", onKeyTrack);
      window.removeEventListener("pointermove", onMoveTrack);
    };

    beginPointerDrag({
      startX: e.clientX,
      startY: e.clientY,
      hitAttr: COMPANION_HIT_ATTRS.ganttYmd,
      onMove: (clientX, clientY, targetValue) => {
        setUnscheduledDrag({
          node: n,
          clientX,
          clientY,
          hoverYmd: targetValue,
          altKey: dragAltKeyRef.current,
        });
      },
      onClick: () => {
        stopAltTrack();
        setUnscheduledDrag(null);
        onInspectNode(n.nodeCode);
      },
      onCancel: () => {
        stopAltTrack();
        setUnscheduledDrag(null);
      },
      onDrop: async (targetYmd) => {
        stopAltTrack();
        const altOverride = dragAltKeyRef.current;
        setUnscheduledDrag(null);
        if (!targetYmd) return;

        const protectedDate = isStatutoryLocked(n) || isNodeDateProtected(n);
        if (protectedDate && !altOverride) {
          onTriggerSeal(
            "法定绝限默认锁定",
            "如需调整正式或法定期限，请按住 ⌥ (Option) 拖动",
            "oxblood"
          );
          return;
        }

        const prevStart = n.startDate;
        const prevDue = n.dueDate;
        const prevCertainty = n.dateCertainty;
        try {
          await onUpdateNodeOptimistic(n.nodeCode, {
            startDate: n.startDate || targetYmd,
            dueDate: targetYmd,
            ...(n.dateCertainty === "待通知" || !n.dateCertainty ? { dateCertainty: "内部目标" } : {}),
          });
          onTriggerSeal(
            protectedDate && altOverride ? "已解锁安排正式/法定期限" : "已安排节点排期",
            `${n.title} · 截止 ${targetYmd}`,
            protectedDate ? "oxblood" : "gold",
            {
              label: "撤回",
              onUndo: () => {
                void (async () => {
                  try {
                    await onUpdateNodeOptimistic(n.nodeCode, {
                      startDate: prevStart,
                      dueDate: prevDue,
                      dateCertainty: prevCertainty,
                    });
                  } catch {
                    // handled in App.tsx
                  }
                })();
              },
            }
          );
        } catch {
          // rollback toast handled in App.tsx
        }
      },
    });
  };

  const startGanttPointerDrag = (
    e: React.PointerEvent,
    n: NodeItem,
    mode: "move" | "resize-start" | "resize-end"
  ) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    const locked = isStatutoryLocked(n) || isNodeDateProtected(n);
    const forceStatutoryOverride = e.altKey;
    const editingInternalTrack = locked && !forceStatutoryOverride;

    const startX = e.clientX;
    const origDue = n.dueDate || n.startDate || today;
    const origStart = editingInternalTrack
      ? n.internalDraftStart || n.startDate || addCalendarDays(origDue, -7)
      : n.startDate || n.dueDate || today;
    const origInternalEnd = editingInternalTrack ? n.sendClientDate || origDue : origDue;

    let moved = false;
    let latestStart = origStart;
    let latestEnd = origInternalEnd;
    const selLock = acquireDragSelectionLock();

    const handleMove = (ev: PointerEvent) => {
      const dx = ev.clientX - startX;
      if (!moved && Math.abs(dx) < 5) return;
      if (!moved) {
        moved = true;
        setInternalDragActive(true);
        selLock.activateGrabbing();
      }
      ev.preventDefault();
      const deltaDays = Math.round(dx / pxPerDay);
      if (mode === "move") {
        latestStart = addCalendarDays(origStart, deltaDays);
        latestEnd = addCalendarDays(origInternalEnd, deltaDays);
      } else if (mode === "resize-start") {
        const cand = addCalendarDays(origStart, deltaDays);
        latestStart = cand <= origInternalEnd ? cand : origInternalEnd;
        latestEnd = origInternalEnd;
      } else {
        const cand = addCalendarDays(origInternalEnd, deltaDays);
        latestStart = origStart;
        latestEnd = cand >= origStart ? cand : origStart;
      }
      if (editingInternalTrack && origDue) {
        if (latestEnd > origDue) {
          latestEnd = origDue;
        }
        if (latestStart > latestEnd) {
          latestStart = latestEnd;
        }
      }
      setBarPreview({
        nodeCode: n.nodeCode,
        startDate: latestStart,
        dueDate: latestEnd,
        isInternalTrack: editingInternalTrack,
        lockedDueDate: origDue,
        clientX: ev.clientX,
        clientY: ev.clientY,
      });
    };

    const cleanup = (didDrag: boolean) => {
      window.removeEventListener("pointermove", handleMove);
      window.removeEventListener("pointerup", handleUp);
      window.removeEventListener("pointercancel", handleCancel);
      setInternalDragActive(false);
      selLock.release(didDrag);
      setBarPreview(null);
    };

    const handleUp = async () => {
      const didDrag = moved;
      cleanup(didDrag);
      if (!didDrag) {
        onInspectNode(n.nodeCode);
        return;
      }
      if (editingInternalTrack) {
        if (latestStart === n.internalDraftStart && latestEnd === n.sendClientDate) return;
        const prevDraft = n.internalDraftStart;
        const prevSend = n.sendClientDate;
        try {
          await onUpdateNodeOptimistic(n.nodeCode, {
            internalDraftStart: latestStart,
            sendClientDate: latestEnd,
          });
          onTriggerSeal(
            "已调整准备期窗口（法定绝限保持锁定）",
            `${n.title} · 准备期 ${latestStart} → ${latestEnd} · 绝限 ${origDue}`,
            "gold",
            {
              label: "撤回",
              onUndo: () => {
                void (async () => {
                  try {
                    await onUpdateNodeOptimistic(n.nodeCode, {
                      internalDraftStart: prevDraft,
                      sendClientDate: prevSend,
                    });
                  } catch {
                    // handled in App.tsx
                  }
                })();
              },
            }
          );
        } catch {
          // rollback toast handled in App.tsx
        }
      } else {
        if (latestStart === n.startDate && latestEnd === n.dueDate) return;
        const prevStart = n.startDate;
        const prevDue = n.dueDate;
        const prevCertainty = n.dateCertainty;
        try {
          await onUpdateNodeOptimistic(n.nodeCode, {
            startDate: latestStart,
            dueDate: latestEnd,
            ...(latestEnd && n.dateCertainty === "待通知" ? { dateCertainty: "客户约定" } : {}),
          });
          onTriggerSeal(
            forceStatutoryOverride && locked ? "已解锁改期正式/法定期限" : "甘特排期已调整",
            `${n.title} · ${latestStart} → ${latestEnd}`,
            locked ? "oxblood" : "gold",
            {
              label: "撤回日期调整",
              onUndo: () => {
                void (async () => {
                  try {
                    await onUpdateNodeOptimistic(n.nodeCode, {
                      startDate: prevStart,
                      dueDate: prevDue,
                      dateCertainty: prevCertainty,
                    });
                  } catch {
                    // handled in App.tsx
                  }
                })();
              },
            }
          );
        } catch {
          // rollback toast handled in App.tsx
        }
      }
    };

    const handleCancel = () => cleanup(moved);

    window.addEventListener("pointermove", handleMove, { passive: false });
    window.addEventListener("pointerup", handleUp);
    window.addEventListener("pointercancel", handleCancel);
  };

  const openInlineBarEditor = (n: NodeItem, e: React.MouseEvent) => {
    const winW = typeof window !== "undefined" ? window.innerWidth : 1200;
    const winH = typeof window !== "undefined" ? window.innerHeight : 800;
    setEventPopover(null);
    setEditingBarNode({
      node: n,
      title: n.title,
      startDate: n.startDate || n.dueDate || today,
      dueDate: n.dueDate || n.startDate || today,
      overrideLock: false,
      x: clampCoord(e.clientX, 16, winW - 340),
      y: clampCoord(e.clientY + 10, 16, winH - 280),
    });
  };

  const handleSaveInlineBar = async () => {
    if (!editingBarNode || savingInlineBar) return;
    const { node, title, startDate, dueDate, overrideLock } = editingBarNode;
    const trimmedTitle = title.trim();
    if (!trimmedTitle) {
      onTriggerSeal("节点标题不能为空", undefined, "oxblood");
      return;
    }

    const dueChanged = dueDate !== (node.dueDate || "");
    if (dueChanged && !canInlineEditDueDate(node, overrideLock)) {
      onTriggerSeal(
        "法定绝限默认锁定",
        "修改法定或正式日期前，请先勾选“解锁本次期限调整”",
        "oxblood"
      );
      return;
    }

    setSavingInlineBar(true);
    try {
      await onUpdateNodeOptimistic(node.nodeCode, {
        title: trimmedTitle,
        startDate,
        dueDate,
      });
      setEditingBarNode(null);
      onTriggerSeal("节点已更新", `${trimmedTitle} · ${dueDate || "未定日"}`, "gold");
    } catch {
      // rollback toast handled in App.tsx
    } finally {
      setSavingInlineBar(false);
    }
  };

  const handleGenerateQuickNodePreview = async () => {
    const raw = quickAddRaw.trim();
    if (!raw) {
      onTriggerSeal("请先输入节点描述", "输入简短安排后再整理预览", "oxblood");
      return;
    }
    const mc = quickAddMatter || focusedMatterCode || matters[0]?.matterCode || "";
    const m = matterByCode.get(mc);
    setQuickAddLoading(true);
    try {
      const pv = await api.enrichEventDraftAi({
        matterCode: mc,
        rawText: raw,
        eventDate: quickAddDate || today,
      });
      setQuickAddPreview(pv);
    } catch {
      setQuickAddPreview(
        buildFallbackEventDraftPreview({
          matterCode: mc,
          rawText: raw,
          eventDate: quickAddDate || today,
          matterTitle: m?.title ?? "",
        })
      );
    } finally {
      setQuickAddLoading(false);
    }
  };

  const handleAdoptQuickNodePreview = () => {
    if (!quickAddPreview) return;
    const nextTitle =
      quickAddPreview.suggestedNodeTitle || quickAddPreview.title || quickAddRaw.trim();
    const nextDue = quickAddPreview.suggestedDueDate || quickAddDate || "";
    const nextKind =
      quickAddPreview.category === "送达/官文"
        ? "法定期限"
        : quickAddPreview.category === "庭审纪要"
        ? "开庭/口审"
        : "内部任务";
    setQuickAddDraftTitle(nextTitle);
    setQuickAddDraftDue(nextDue);
    setQuickAddDraftKind(nextKind);
    if (quickAddPreview.matterCode) {
      setQuickAddMatter(quickAddPreview.matterCode);
    }
  };

  const handleConfirmCreateQuickNode = async () => {
    const mc = quickAddMatter || focusedMatterCode || matters[0]?.matterCode || "";
    const ttl = quickAddDraftTitle.trim() || quickAddRaw.trim();
    if (!mc || !ttl) {
      onTriggerSeal("请完善案件与节点名称", undefined, "oxblood");
      return;
    }
    setQuickAddSaving(true);
    try {
      const due = quickAddDraftDue.trim();
      const payload = {
        matterCode: mc,
        title: ttl,
        nodeKind: quickAddDraftKind,
        dateCertainty: due ? "内部目标" : "预计窗口",
        startDate: today,
        dueDate: due || undefined,
      };
      if (onCreateNode) {
        await onCreateNode(payload);
      } else {
        const created = await api.createNode(payload);
        setLocalCreatedNodes((prev) => [created, ...prev]);
      }
      onTriggerSeal("已创建排期节点", `${mc} · ${ttl}`, "gold");
      setQuickAddRaw("");
      setQuickAddPreview(null);
      setQuickAddDraftTitle("");
      setQuickAddDraftDue("");
      setQuickAddOpen(false);
    } catch (err) {
      onTriggerSeal("创建节点失败", String(err), "oxblood");
    } finally {
      setQuickAddSaving(false);
    }
  };

  const handlePromoteEvent = async (ev: ProcessEvent) => {
    if (promotingEventId !== null) return;
    setPromotingEventId(ev.id);
    try {
      if (onPromoteEventToNode) {
        await onPromoteEventToNode(ev);
      } else {
        const created = await api.promoteEventToNode(
          ev.id,
          ev.eventDate || today,
          ev.category === "送达/官文" ? "法定期限" : "内部任务"
        );
        setLocalCreatedNodes((prev) => [created, ...prev]);
        onTriggerSeal("已转为正式节点", `${created.nodeCode} · ${created.title}`, "gold");
      }
      setEventPopover(null);
    } catch (err) {
      onTriggerSeal("转为正式节点失败", String(err), "oxblood");
    } finally {
      setPromotingEventId(null);
    }
  };

  const focusedMatterObj = focusedMatterCode ? matterByCode.get(focusedMatterCode) : undefined;

  return (
    <>
      {/* Toolbar */}
      <div
        className="ui-card"
        style={{
          padding: "9px 14px",
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          flexWrap: "wrap",
          gap: 10,
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
          <button
            type="button"
            className="btn-secondary"
            style={{ padding: "4px 8px" }}
            onClick={() => setPxPerDay((p) => Math.max(4, p - 4))}
            title="缩小时间刻度"
          >
            <ZoomOut size={13} />
          </button>
          <input
            type="range"
            min={4}
            max={48}
            step={1}
            value={pxPerDay}
            onChange={(e) => setPxPerDay(Number(e.target.value))}
            style={{ width: 88, accentColor: "var(--c-primary)" }}
            aria-label="甘特图时间缩放"
          />
          <button
            type="button"
            className="btn-secondary"
            style={{ padding: "4px 8px" }}
            onClick={() => setPxPerDay((p) => Math.min(48, p + 4))}
            title="放大时间刻度"
          >
            <ZoomIn size={13} />
          </button>
          <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", minWidth: 50 }}>
            {pxPerDay}px/天
          </span>

          {[
            { id: "macro", px: 6, label: "全景", back: 30, fwd: 240, active: pxPerDay <= 10 },
            { id: "week", px: 18, label: "周览", back: 14, fwd: 90, active: pxPerDay > 10 && pxPerDay < 25 },
            { id: "day", px: 34, label: "日览", back: 7, fwd: 45, active: pxPerDay >= 25 },
          ].map((preset) => (
            <button
              key={preset.id}
              type="button"
              className={preset.active ? "pill-btn is-active" : "pill-btn"}
              style={{ fontSize: 11 }}
              onClick={() => {
                setPxPerDay(preset.px);
                setGanttRangeDaysBack(preset.back);
                setGanttRangeDaysForward(preset.fwd);
                resetTimelineExtensions();
                setPresetScrollTick((t) => t + 1);
              }}
            >
              {preset.label}
            </button>
          ))}

          <span className="dl-chip" style={{ fontSize: 10.5 }}>
            {zoomTierLabel}
          </span>

          <button type="button" className="btn-secondary" style={{ fontSize: 11.5 }} onClick={scrollGanttToToday}>
            <Crosshair size={12} /> 定位今天
          </button>

          {extraDaysBack === 0 && (
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 11.5 }}
              onClick={expandPastHistory}
              title="展开更早历史排期（也可在时间轴最左端向左滑两次）"
            >
              ← 历史
            </button>
          )}

          <button
            type="button"
            className={leftCollapsed ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11.5 }}
            onClick={() => setLeftCollapsed((v) => !v)}
            title={leftCollapsed ? "展开左侧案件与任务列表" : "收起左侧任务列表"}
          >
            {leftCollapsed ? (
              <>
                <PanelLeftOpen size={13} /> 展开任务列表 ({ganttRows.length})
              </>
            ) : (
              <>
                <PanelLeftClose size={13} /> 收起列表
              </>
            )}
          </button>

          <button
            type="button"
            className={quickAddOpen ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11.5 }}
            onClick={() => setQuickAddOpen((v) => !v)}
          >
            <Plus size={12} /> 快速节点
          </button>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 11, color: "var(--c-text-secondary)", flexWrap: "wrap" }}>
          {focusedMatterCode && (
            <button
              type="button"
              className="filter-token-chip"
              style={{ cursor: "pointer" }}
              onClick={() => setFocusedMatterCode(null)}
              title="点击或右键画布复原全局视图"
            >
              聚焦案件：{focusedMatterObj ? formatShortCaseName(focusedMatterObj) : focusedMatterCode}
              <X size={11} />
            </button>
          )}
          <button
            type="button"
            className={showEvents ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11, padding: "3px 9px" }}
            onClick={() => setShowEvents((v) => !v)}
            title="显示或隐藏过程事件时间锚点"
          >
            <Diamond size={10} /> 过程事件 ({eventsInRange.length})
          </button>
          {onCreateEvent && (
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 11, padding: "2px 7px" }}
              onClick={() =>
                onCreateEvent({
                  matterCode: focusedMatterCode || undefined,
                  eventDate: today,
                })
              }
              title="新增过程事件记录"
            >
              + 记事件
            </button>
          )}
          {showEvents && events.length > 0 && (
            <label style={{ display: "inline-flex", alignItems: "center", gap: 4, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={onlyKeyEvents}
                onChange={(e) => setOnlyKeyEvents(e.target.checked)}
              />
              仅关键
            </label>
          )}
          <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
            <Lock size={11} style={{ color: "var(--c-danger)" }} /> 法定绝限默认锁定（⌥+拖动调整）
          </span>
          <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
            <GitCommitHorizontal size={12} /> 依赖连线 {dependencies.length}
          </span>
          <label style={{ display: "flex", alignItems: "center", gap: 4, cursor: "pointer" }}>
            <input type="checkbox" checked={collapseL2} onChange={(e) => setCollapseL2(e.target.checked)} />
            折叠 L2 子项
          </label>
        </div>
      </div>

      {/* Compact AI Preview-then-Fill Quick Add Panel */}
      {quickAddOpen && (
        <div
          className="ui-card"
          style={{ padding: "12px 14px", display: "flex", flexDirection: "column", gap: 10 }}
        >
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 12.5, fontWeight: 700, color: "var(--c-text-heading)" }}>
              <CalendarPlus size={14} style={{ color: "var(--c-primary)" }} />
              快速新建排期节点
            </div>
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 11 }}
              onClick={() => setQuickAddOpen(false)}
            >
              <X size={13} /> 收起
            </button>
          </div>

          <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
            <CustomSelect
              compact
              width={210}
              value={quickAddMatter}
              onChange={setQuickAddMatter}
              placeholder="选择案件"
              options={matters.map((m) => ({
                value: m.matterCode,
                label: formatShortCaseName(m),
                sublabel: m.matterCode,
              }))}
            />
            <input
              type="text"
              className="input-token"
              style={{ flex: "1 1 240px", fontSize: 12.5 }}
              placeholder="简短描述节点事项，如：12/22 提交补充证据并向客户确认…"
              value={quickAddRaw}
              onChange={(e) => setQuickAddRaw(e.target.value)}
              onKeyDown={(e) => {
                if (isImeComposing(e)) return;
                if (e.key === "Enter") {
                  e.preventDefault();
                  void handleGenerateQuickNodePreview();
                }
              }}
            />
            <input
              type="date"
              className="input-token font-mono-code"
              style={{ fontSize: 12 }}
              value={quickAddDate}
              onChange={(e) => setQuickAddDate(e.target.value)}
            />
            <button
              type="button"
              className="btn-secondary"
              style={{ fontSize: 12 }}
              disabled={quickAddLoading}
              onClick={() => void handleGenerateQuickNodePreview()}
            >
              <Sparkles size={13} /> {quickAddLoading ? "整理中…" : "整理预览"}
            </button>
            {onCreateEvent && (
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 11.5 }}
                onClick={() => {
                  onCreateEvent({
                    matterCode: quickAddMatter || undefined,
                    eventDate: quickAddDate || undefined,
                    rawText: quickAddRaw.trim() || undefined,
                  });
                }}
              >
                记为过程事件
              </button>
            )}
          </div>

          {quickAddPreview && (
            <AiPreviewFillCard
              title="排期节点建议"
              aiUsed={quickAddPreview.aiUsed}
              chips={[
                { label: quickAddPreview.category || "内部任务" },
                ...(quickAddPreview.importance === "key" ? [{ label: "关键事项", tone: "warning" as const }] : []),
              ]}
              fields={[
                {
                  label: "节点标题",
                  value: quickAddPreview.suggestedNodeTitle || quickAddPreview.title,
                },
                {
                  label: "建议日期",
                  value: quickAddPreview.suggestedDueDate || quickAddPreview.eventDate || "未定日",
                  mono: true,
                },
                { label: "补充说明", value: quickAddPreview.detail },
              ]}
              adoptLabel="采纳填入"
              loading={quickAddLoading}
              onAdopt={handleAdoptQuickNodePreview}
              onRegenerate={() => void handleGenerateQuickNodePreview()}
              onDismiss={() => setQuickAddPreview(null)}
            />
          )}

          {(quickAddDraftTitle || quickAddPreview) && (
            <div
              style={{
                display: "flex",
                gap: 8,
                flexWrap: "wrap",
                alignItems: "center",
                paddingTop: 6,
                borderTop: "1px solid var(--c-border-light)",
              }}
            >
              <input
                type="text"
                className="input-token"
                style={{ flex: "1 1 220px", fontSize: 12.5 }}
                placeholder="正式节点标题"
                value={quickAddDraftTitle}
                onChange={(e) => setQuickAddDraftTitle(e.target.value)}
                onKeyDown={(e) => {
                  if (isImeComposing(e)) return;
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void handleConfirmCreateQuickNode();
                  }
                }}
              />
              <CustomSelect
                compact
                width={136}
                value={quickAddDraftKind}
                onChange={setQuickAddDraftKind}
                options={NODE_KIND_OPTIONS.map((k) => ({ value: k, label: k }))}
              />
              <input
                type="date"
                className="input-token font-mono-code"
                style={{ fontSize: 12 }}
                value={quickAddDraftDue}
                onChange={(e) => setQuickAddDraftDue(e.target.value)}
              />
              <button
                type="button"
                className="btn-primary"
                style={{ fontSize: 12 }}
                disabled={quickAddSaving}
                onClick={() => void handleConfirmCreateQuickNode()}
              >
                {quickAddSaving ? "保存中…" : "确认创建节点"}
              </button>
            </div>
          )}
        </div>
      )}

      {/* Main Gantt Card with Left-Side Unscheduled Slots + Timeline */}
      <div
        className="ui-card"
        style={{ overflow: "hidden", display: "flex", flexDirection: "column" }}
        onContextMenu={(e) => {
          e.preventDefault();
          if (focusedMatterCode) {
            setFocusedMatterCode(null);
          }
        }}
      >
        {/* Collapsed Single-Line Bar (~36px) when Unscheduled Companion Pool is folded (hidden when 0) */}
        {unscheduledNodes.length > 0 && isUnscheduledCollapsed && (
          <div className="companion-pool-tray" style={{ border: 0, borderBottom: "1px solid var(--c-border-light)", borderRadius: 0 }}>
            <button
              type="button"
              className="companion-pool-header"
              onClick={() => setManualUnscheduledOpen(true)}
            >
              <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                <ChevronRight size={14} />
                <span>
                  {formatCompanionSummaryLabel(
                    "待排期节点",
                    unscheduledNodes.length,
                    true,
                    "当前均已排定日期"
                  )}
                </span>
              </span>
              <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                展开左侧待排卡槽
              </span>
            </button>
          </div>
        )}

        <div style={{ display: "flex", minHeight: 0, width: "100%" }}>
          {/* Expanded Left-Side Unscheduled Dashed Slots Drawer (hidden when 0) */}
          {unscheduledNodes.length > 0 && !isUnscheduledCollapsed && (
            <aside
              style={{
                width: 244,
                flexShrink: 0,
                borderRight: "1px solid var(--c-border)",
                background: "color-mix(in srgb, var(--c-bg-subtle) 65%, var(--c-bg-card))",
                display: "flex",
                flexDirection: "column",
                maxHeight: "64vh",
              }}
            >
              <button
                type="button"
                className="companion-pool-header"
                style={{ borderBottom: "1px solid var(--c-border-light)" }}
                onClick={() => setManualUnscheduledOpen(false)}
              >
                <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                  <ChevronDown size={14} />
                  <span>待排期节点 ({unscheduledNodes.length})</span>
                </span>
                <span style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>收起</span>
              </button>

              <div
                className="companion-pool-body scroll-stack"
                style={{ overflowY: "auto", flex: 1, borderTop: 0 }}
              >
                {unscheduledNodes.length === 0 ? (
                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", padding: "8px 4px" }}>
                    暂无未定日节点
                  </div>
                ) : (
                  unscheduledNodes.map((n) => {
                    const m = matterByCode.get(n.matterCode);
                    const locked = isStatutoryLocked(n) || isNodeDateProtected(n);
                    return (
                      <div
                        key={n.nodeCode}
                        className="gantt-unscheduled-slot"
                        onPointerDown={(ev) => startUnscheduledPointerDrag(ev, n)}
                        title={
                          locked
                            ? `${n.title} · 法定绝限锁定（按住 ⌥ 拖到时间轴定日）`
                            : `拖到右侧时间轴日期列安排截止日`
                        }
                      >
                        <div style={{ display: "flex", alignItems: "center", gap: 5, minWidth: 0 }}>
                          <GripVertical size={12} style={{ color: "var(--c-text-secondary)", flexShrink: 0 }} />
                          {locked && <Lock size={10} style={{ color: "var(--c-danger)", flexShrink: 0 }} />}
                          <div style={{ minWidth: 0 }}>
                            <div style={{ fontSize: 10, fontWeight: 700, color: "var(--c-primary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {m ? formatShortCaseName(m) : n.matterCode}
                            </div>
                            <div style={{ fontSize: 11.5, fontWeight: 600, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {n.title}
                            </div>
                          </div>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            </aside>
          )}

          {/* Scrollable Gantt Surface (non-passive useContinuousWheelZoom attached to ganttScrollRef) */}
          <div style={{ flex: 1, minWidth: 0, position: "relative", display: "flex" }}>
            {leftEdgeHint && (
              <div
                style={{
                  position: "absolute",
                  left: leftColWidth + 12,
                  top: 50,
                  zIndex: 35,
                  display: "inline-flex",
                  alignItems: "center",
                  gap: 8,
                  padding: "5px 10px",
                  borderRadius: 999,
                  background: "var(--c-bg-elevated)",
                  border: "1px solid var(--c-border-strong)",
                  boxShadow: "var(--c-shadow-pop)",
                  fontSize: 11.5,
                  color: "var(--c-text-heading)",
                  pointerEvents: "auto",
                }}
              >
                <span>已到近期起点 · 再向左滑一次展开更早历史</span>
                <button
                  type="button"
                  className="pill-btn is-active"
                  style={{ fontSize: 10.5, padding: "2px 8px" }}
                  onClick={expandPastHistory}
                >
                  ← 展开更早
                </button>
              </div>
            )}
            <div
              ref={ganttScrollRef}
              onScroll={handleGanttScroll}
              style={{
                flex: 1,
                minWidth: 0,
                overflowX: "auto",
                overflowY: "auto",
                maxHeight: "64vh",
                position: "relative",
              }}
            >
              <div style={{ width: leftColWidth + ganttWidthPx, position: "relative" }}>
                {/* Sticky Header */}
                <div
                  style={{
                    display: "flex",
                    position: "sticky",
                    top: 0,
                    zIndex: 20,
                    background: "var(--c-bg-subtle)",
                    borderBottom: "1px solid var(--c-border)",
                  }}
                >
                  {!leftCollapsed && (
                    <div
                      style={{
                        width: leftColWidth,
                        flexShrink: 0,
                        position: "sticky",
                        left: 0,
                        zIndex: 25,
                        background: "var(--c-bg-subtle)",
                        padding: "10px 12px",
                        borderRight: "1px solid var(--c-border)",
                        fontSize: 11.5,
                        fontWeight: 700,
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 6,
                      }}
                    >
                      <span>
                        {isMacroMode
                          ? `案件全景 (${macroCampaignRows.length})`
                          : `案件 · 排期任务 (${ganttRows.length})`}
                      </span>
                      <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                        {focusedMatterCode && (
                          <span style={{ fontSize: 10, fontWeight: 500, color: "var(--c-text-secondary)" }}>
                            右键复原
                          </span>
                        )}
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: "2px 4px", lineHeight: 1 }}
                          onClick={() => setLeftCollapsed(true)}
                          title="收起左侧任务列表"
                          aria-label="收起左侧任务列表"
                        >
                          <PanelLeftClose size={13} />
                        </button>
                      </div>
                    </div>
                  )}
                  <div style={{ width: ganttWidthPx, height: 42, position: "relative" }}>
                    {ganttDayHeaders.months.map((m) => (
                      <div
                        key={m.label}
                        title={m.label}
                        style={{
                          position: "absolute",
                          left: m.leftPx,
                          width: m.widthPx,
                          top: 0,
                          height: 19,
                          borderLeft: "1px solid var(--c-border)",
                          paddingLeft: 6,
                          fontSize: 11,
                          fontWeight: 700,
                          color: "var(--c-text-heading)",
                          lineHeight: "19px",
                          overflow: "hidden",
                          whiteSpace: "nowrap",
                        }}
                      >
                        {m.widthPx < 36
                          ? ""
                          : m.widthPx < 70
                          ? `${Number(m.label.slice(5))}月`
                          : m.label}
                      </div>
                    ))}
                    {ganttDayHeaders.ticks.map((t) => (
                      <div
                        key={t.ymd}
                        style={{
                          position: "absolute",
                          left: t.leftPx,
                          width: pxPerDay,
                          top: 19,
                          height: 23,
                          borderLeft: t.isMonday ? "1px solid var(--c-border)" : "1px solid var(--c-border-light)",
                          background:
                            t.mark?.kind === "holiday"
                              ? "var(--c-holiday-stripe)"
                              : t.mark?.kind === "makeup_workday"
                              ? "var(--c-makeup-stripe)"
                              : undefined,
                          paddingLeft: 3,
                          fontSize: 10,
                          color: t.mark?.kind === "holiday" ? "var(--c-danger)" : "var(--c-text-secondary)",
                          lineHeight: "22px",
                          whiteSpace: "nowrap",
                        }}
                        title={t.mark ? `${t.ymd} ${t.mark.label}` : t.ymd}
                      >
                        {t.label}
                      </div>
                    ))}
                    <div
                      style={{
                        position: "absolute",
                        left: totalDaysBack * pxPerDay,
                        top: 2,
                        transform: "translateX(-50%)",
                        padding: "1px 5px",
                        borderRadius: 4,
                        background: "var(--c-danger)",
                        color: "var(--c-on-solid)",
                        fontSize: 10,
                        fontWeight: 700,
                        zIndex: 5,
                      }}
                    >
                      今天
                    </div>
                  </div>
                </div>

                {/* Key Process-Event ◆ Anchor Strip (hidden when empty) */}
                {showEvents && eventsInRange.length > 0 && (
                  <div
                    style={{
                      display: "flex",
                      height: 28,
                      borderBottom: "1px solid var(--c-border)",
                      background: "color-mix(in srgb, var(--c-warning-light) 25%, var(--c-bg-page))",
                      position: "relative",
                      zIndex: 12,
                    }}
                  >
                    {!leftCollapsed && (
                      <div
                        style={{
                          width: leftColWidth,
                          flexShrink: 0,
                          position: "sticky",
                          left: 0,
                          zIndex: 15,
                          background: "var(--c-bg-subtle)",
                          borderRight: "1px solid var(--c-border)",
                          padding: "0 12px",
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          fontSize: 11,
                          color: "var(--c-text-secondary)",
                        }}
                      >
                        <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                          <Diamond size={10} style={{ color: "var(--c-warning)" }} /> 过程事件锚点 ({eventsInRange.length})
                        </span>
                        {onCreateEvent && (
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ fontSize: 10.5, padding: "1px 5px" }}
                            onClick={() =>
                              onCreateEvent({
                                matterCode: focusedMatterCode || undefined,
                                eventDate: today,
                              })
                            }
                          >
                            + 记录
                          </button>
                        )}
                      </div>
                    )}
                  <div style={{ width: ganttWidthPx, height: 28, position: "relative" }}>
                    {eventsInRange.map((ev, idx) => {
                      const evMs = parseMs(ev.eventDate);
                      if (evMs === null) return null;
                      const leftPx = ((evMs - ganttStartMs) / 86400_000) * pxPerDay + pxPerDay * 0.5;
                      const isKey = ev.importance === "key";
                      const staggerY = idx % 2 === 0 ? "50%" : "44%";
                      return (
                        <button
                          key={ev.id}
                          type="button"
                          className="gantt-event-pin"
                          style={{
                            left: leftPx,
                            top: staggerY,
                            borderColor: isKey ? "var(--c-danger)" : undefined,
                            color: isKey ? "var(--c-danger)" : undefined,
                          }}
                          title={`${ev.eventDate} · ${ev.category} · ${ev.title}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            const winW = typeof window !== "undefined" ? window.innerWidth : 1200;
                            const winH = typeof window !== "undefined" ? window.innerHeight : 800;
                            setEditingBarNode(null);
                            setEventPopover({
                              event: ev,
                              x: clampCoord(e.clientX, 16, winW - 310),
                              y: clampCoord(e.clientY + 12, 16, winH - 220),
                            });
                          }}
                        >
                          ◆
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              {/* Body Container with Day Drop Columns, Holiday Stripes & Dependency Overlay */}
              <div style={{ position: "relative" }}>
                {/* Timeline Day Columns (`data-gantt-ymd`) for unscheduled drag-to-schedule */}
                <div
                  style={{
                    position: "absolute",
                    left: leftColWidth,
                    top: 0,
                    bottom: 0,
                    width: ganttWidthPx,
                    zIndex: 2,
                  }}
                >
                  {ganttDayHeaders.allDays.map((day) => {
                    const isHoverTarget = unscheduledDrag?.hoverYmd === day.ymd;
                    return (
                      <div
                        key={day.ymd}
                        data-gantt-ymd={day.ymd}
                        style={{
                          position: "absolute",
                          left: day.leftPx,
                          width: Math.max(2, pxPerDay),
                          top: 0,
                          bottom: 0,
                          background: isHoverTarget
                            ? "color-mix(in srgb, var(--c-primary) 20%, transparent)"
                            : undefined,
                          borderLeft: isHoverTarget ? "1px solid var(--c-primary)" : undefined,
                        }}
                      />
                    );
                  })}
                </div>

                {/* Vertical holiday/makeup stripes behind bars */}
                <div
                  style={{
                    position: "absolute",
                    left: leftColWidth,
                    top: 0,
                    bottom: 0,
                    width: ganttWidthPx,
                    pointerEvents: "none",
                    zIndex: 1,
                  }}
                >
                  {calendarMarks.map((mark) => {
                    const ms = parseMs(mark.date);
                    if (ms === null) return null;
                    const leftPx = ((ms - ganttStartMs) / 86400_000) * pxPerDay;
                    if (leftPx < 0 || leftPx > ganttWidthPx) return null;
                    if (mark.kind === "weekend" && pxPerDay < 10) return null;
                    return (
                      <div
                        key={mark.date}
                        style={{
                          position: "absolute",
                          left: leftPx,
                          width: Math.max(2, pxPerDay),
                          top: 0,
                          bottom: 0,
                          background:
                            mark.kind === "holiday"
                              ? "var(--c-holiday-stripe)"
                              : mark.kind === "makeup_workday"
                              ? "var(--c-makeup-stripe)"
                              : "color-mix(in srgb, var(--c-bg-subtle) 35%, transparent)",
                        }}
                      />
                    );
                  })}
                  <div
                    style={{
                      position: "absolute",
                      left: totalDaysBack * pxPerDay,
                      top: 0,
                      bottom: 0,
                      width: 1.5,
                      background: "var(--c-danger)",
                      opacity: 0.45,
                    }}
                  />
                </div>

                {/* Dependency Bezier Overlay (Week / Day modes) */}
                {!isMacroMode && dependencies.length > 0 && ganttRows.length > 0 && (
                  <svg
                    width={ganttWidthPx}
                    height={ganttRows.length * ROW_H}
                    style={{
                      position: "absolute",
                      left: leftColWidth,
                      top: 0,
                      pointerEvents: "none",
                      zIndex: 3,
                    }}
                  >
                    {dependencies.map((dep) => {
                      const a = rowGeometryByCode.get(dep.fromNodeCode);
                      const b = rowGeometryByCode.get(dep.toNodeCode);
                      if (!a || !b) return null;
                      const violated = isDependencyViolated(a.rawDueDate, b.rawDueDate);
                      const x1 = a.dueX;
                      const y1 = a.cy;
                      const x2 = b.startX;
                      const y2 = b.cy;
                      const dx = Math.max(18, Math.abs(x2 - x1) * 0.45);
                      const d = `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`;
                      const tip = `${dep.fromNodeCode} (${a.rawDueDate || "未定日"}) → ${dep.toNodeCode} (${b.rawDueDate || "未定日"})${
                        violated ? " · 前置截止晚于后续节点" : " · 前置依赖正常"
                      }`;
                      return (
                        <path
                          key={`${dep.fromNodeCode}->${dep.toNodeCode}`}
                          d={d}
                          fill="none"
                          stroke={violated ? "var(--c-danger)" : "var(--c-border-strong)"}
                          strokeWidth={violated ? 1.8 : 1.3}
                          strokeDasharray={violated ? undefined : "4 3"}
                          opacity={0.85}
                          style={{ pointerEvents: "stroke", cursor: "help" }}
                        >
                          <title>{tip}</title>
                        </path>
                      );
                    })}
                  </svg>
                )}

                {/* Empty Timeline Hint */}
                {((isMacroMode && macroCampaignRows.length === 0) ||
                  (!isMacroMode && ganttRows.length === 0)) && (
                  <div
                    style={{
                      padding: "28px 20px",
                      fontSize: 12.5,
                      color: "var(--c-text-secondary)",
                      paddingLeft: leftColWidth + 20,
                    }}
                  >
                    {unscheduledNodes.length > 0
                      ? "当前无已设截止日期的排期节点，可从左侧待排卡槽直接拖入时间轴定日。"
                      : "当前无已设截止日期的排期节点，可点击上方“+ 快速节点”新增排期。"}
                  </div>
                )}

                {/* Macro Aggregation Rows: Case Campaign Span Bars (pxPerDay <= 10) */}
                {isMacroMode &&
                  macroCampaignRows.map((row) => {
                    const sMs = parseMs(row.earliestStart) ?? ganttStartMs;
                    const eMs = parseMs(row.furthestDue) ?? sMs;
                    const leftPx = ((Math.min(sMs, eMs) - ganttStartMs) / 86400_000) * pxPerDay;
                    const spanDays = Math.max(1, Math.round(Math.abs(eMs - sMs) / 86400_000) + 1);
                    const widthPx = Math.max(Math.max(pxPerDay, 64), spanDays * pxPerDay);
                    const isFocused = focusedMatterCode === row.matterCode;

                    return (
                      <div
                        key={row.matterCode}
                        style={{
                          display: "flex",
                          height: ROW_H,
                          borderBottom: "1px solid var(--c-border-light)",
                          background: isFocused ? "var(--c-bg-selected)" : "transparent",
                        }}
                      >
                        {!leftCollapsed && (
                          <button
                            type="button"
                            onClick={() =>
                              setFocusedMatterCode((prev) =>
                                prev === row.matterCode ? null : row.matterCode
                              )
                            }
                            title="点击聚焦单案依赖链 · 右键复原全局"
                            style={{
                              width: leftColWidth,
                              flexShrink: 0,
                              position: "sticky",
                              left: 0,
                              zIndex: 10,
                              background: isFocused ? "var(--c-bg-selected)" : "var(--c-bg-elevated)",
                              border: 0,
                              borderRight: "1px solid var(--c-border)",
                              padding: "6px 12px",
                              textAlign: "left",
                              cursor: "pointer",
                              display: "flex",
                              alignItems: "center",
                              justifyContent: "space-between",
                              gap: 8,
                            }}
                          >
                            <div style={{ minWidth: 0 }}>
                              <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                                {row.shortCase}
                              </div>
                              <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)", marginTop: 1 }}>
                                在途 {row.openCount} / {row.totalCount} · {row.earliestStart.slice(5)} → {row.furthestDue.slice(5)}
                              </div>
                            </div>
                            <span
                              className={row.overdueCount > 0 ? "dl-chip dl-chip--r1" : "dl-chip"}
                              style={{ fontSize: 10, flexShrink: 0 }}
                            >
                              {row.statusLabel}
                            </span>
                          </button>
                        )}

                        <div style={{ width: ganttWidthPx, height: ROW_H, position: "relative", zIndex: 4 }}>
                          <div
                            className="gantt-campaign-bar"
                            style={{
                              left: leftPx,
                              width: widthPx,
                              top: "50%",
                              transform: "translateY(-50%)",
                              borderColor:
                                row.overdueCount > 0 ? "var(--c-danger)" : undefined,
                            }}
                            title={`${row.shortCase} · 跨度 ${row.earliestStart} → ${row.furthestDue} · 在途 ${row.openCount} 项（单击聚焦 / 双击展开周览）`}
                            onClick={() =>
                              setFocusedMatterCode((prev) =>
                                prev === row.matterCode ? null : row.matterCode
                              )
                            }
                            onDoubleClick={(e) => {
                              e.stopPropagation();
                              setFocusedMatterCode(row.matterCode);
                              setPxPerDay(18);
                            }}
                          >
                            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {row.shortCase}
                            </span>
                            <span className="font-mono-code" style={{ fontSize: 10, color: "var(--c-text-secondary)", flexShrink: 0 }}>
                              {row.openCount} 项 · {row.statusLabel}
                            </span>
                          </div>
                        </div>
                      </div>
                    );
                  })}

                {/* Week / Day Zoom Rows: Individual Node Bars + Internal Control Segments */}
                {!isMacroMode &&
                  ganttRows.map(({ node: n, depth }) => {
                    const m = matterByCode.get(n.matterCode);
                    const shortCase = m ? formatShortCaseName(m) : n.matterCode;
                    const locked = isStatutoryLocked(n);
                    const preview = barPreview?.nodeCode === n.nodeCode ? barPreview : null;

                    const prepStart = preview?.isInternalTrack
                      ? preview.startDate
                      : n.internalDraftStart || n.startDate || n.dueDate || today;
                    const prepEnd = preview?.isInternalTrack
                      ? preview.dueDate
                      : n.sendClientDate || n.dueDate || prepStart;
                    const statDue =
                      preview && !preview.isInternalTrack
                        ? preview.dueDate
                        : n.dueDate || n.startDate || today;
                    const barStartYmd = locked
                      ? prepStart
                      : preview?.startDate || n.startDate || n.dueDate || today;
                    const barEndYmd = locked ? prepEnd : statDue;

                    const sMs = parseMs(barStartYmd) ?? ganttStartMs;
                    const eMs = parseMs(barEndYmd) ?? sMs;
                    const dueMs = parseMs(statDue) ?? eMs;
                    const leftPx = ((Math.min(sMs, eMs) - ganttStartMs) / 86400_000) * pxPerDay;
                    const spanDays = Math.max(1, Math.round(Math.abs(eMs - sMs) / 86400_000) + 1);
                    const barWidthPx = Math.max(pxPerDay, spanDays * pxPerDay);
                    const pinLeftPx = ((dueMs - ganttStartMs) / 86400_000) * pxPerDay;

                    const waiting = isWaitingOfficial(n);
                    const overdue = !isNodeClosed(n.status) && !waiting && Boolean(n.isOverdue);
                    const l1 = isWbsL1(n);
                    const estLabelWidth = n.title.length * 12 + (overdue ? 44 : 18);
                    const showTitleOutside = locked || barWidthPx < Math.min(240, estLabelWidth);
                    const showOverdueChipInside =
                      overdue && (!showTitleOutside || (!locked && barWidthPx >= 42));
                    const diamondCenterX = locked && statDue ? pinLeftPx + pxPerDay * 0.5 : -Infinity;
                    const outsideLabelLeftPx =
                      locked && statDue && diamondCenterX >= leftPx + barWidthPx
                        ? Math.max(leftPx + barWidthPx + 10, diamondCenterX + 10)
                        : locked && statDue && diamondCenterX + 8 >= leftPx + barWidthPx
                        ? leftPx + barWidthPx + 10
                        : leftPx + barWidthPx + 8;
                    const color = waiting
                      ? "var(--c-waiting)"
                      : overdue || locked
                      ? "var(--c-danger)"
                      : n.dateCertainty === "客户约定"
                      ? "var(--c-waiting)"
                      : "var(--c-primary)";

                    // Internal control segments: 初稿 → 复核 → 发客户 → 法定绝限
                    const hasInternalControls = Boolean(
                      n.internalDraftStart || n.internalReviewDate || n.sendClientDate
                    );
                    const calcSegRect = (startYmd?: string, endYmd?: string) => {
                      if (!startYmd) return null;
                      const sm = parseMs(startYmd);
                      if (sm === null) return null;
                      const em = parseMs(endYmd || startYmd) ?? sm;
                      const l = ((Math.min(sm, em) - ganttStartMs) / 86400_000) * pxPerDay;
                      const days = Math.max(1, Math.round(Math.abs(em - sm) / 86400_000));
                      return { left: l, width: Math.max(pxPerDay, days * pxPerDay) };
                    };

                    const draftSeg = hasInternalControls
                      ? calcSegRect(
                          n.internalDraftStart,
                          n.internalReviewDate || n.sendClientDate || n.dueDate
                        )
                      : null;
                    const reviewSeg = hasInternalControls
                      ? calcSegRect(n.internalReviewDate, n.sendClientDate || n.dueDate)
                      : null;
                    const clientSeg = hasInternalControls
                      ? calcSegRect(n.sendClientDate, n.dueDate)
                      : null;
                    const dueSeg = hasInternalControls && n.dueDate
                      ? calcSegRect(n.dueDate, n.dueDate)
                      : null;

                    return (
                      <div
                        key={n.id}
                        style={{
                          display: "flex",
                          height: ROW_H,
                          borderBottom: "1px solid var(--c-border-light)",
                          background: l1
                            ? "color-mix(in srgb, var(--c-bg-subtle) 45%, transparent)"
                            : "transparent",
                        }}
                      >
                        {!leftCollapsed && (
                          <div
                            onClick={() => onInspectNode(n.nodeCode)}
                            role="button"
                            tabIndex={0}
                            onKeyDown={(e) => {
                              if (isImeComposing(e)) return;
                              if (e.key === "Enter" || e.key === " ") {
                                e.preventDefault();
                                onInspectNode(n.nodeCode);
                              }
                            }}
                            style={{
                              width: leftColWidth,
                              flexShrink: 0,
                              position: "sticky",
                              left: 0,
                              zIndex: 10,
                              background: "var(--c-bg-elevated)",
                              border: 0,
                              borderRight: "1px solid var(--c-border)",
                              padding: "5px 10px",
                              paddingLeft: depth > 0 ? 24 : 10,
                              textAlign: "left",
                              cursor: "pointer",
                              display: "flex",
                              flexDirection: "column",
                              justifyContent: "center",
                            }}
                          >
                            <div style={{ display: "flex", alignItems: "center", gap: 5, minWidth: 0 }}>
                              <LinearStatusGlyph status={n.status} size={12} />
                              {locked && <Lock size={10} style={{ color: "var(--c-danger)", flexShrink: 0 }} />}
                              {overdue && (
                                <span
                                  className="dl-chip dl-chip--r1"
                                  style={{ fontSize: 9.5, padding: "0 4px", lineHeight: "14px", flexShrink: 0 }}
                                >
                                  逾期
                                </span>
                              )}
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  setFocusedMatterCode((prev) =>
                                    prev === n.matterCode ? null : n.matterCode
                                  );
                                }}
                                title="点击聚焦此案依赖链（右键空白处复原）"
                                style={{
                                  border: 0,
                                  background:
                                    focusedMatterCode === n.matterCode
                                      ? "var(--c-primary-light)"
                                      : "transparent",
                                  padding: "0 3px",
                                  borderRadius: 4,
                                  fontSize: 10.5,
                                  fontWeight: 700,
                                  color: "var(--c-primary)",
                                  overflow: "hidden",
                                  textOverflow: "ellipsis",
                                  whiteSpace: "nowrap",
                                  minWidth: 0,
                                  cursor: "pointer",
                                }}
                              >
                                {shortCase}
                              </button>
                              <span
                                className="font-mono-code"
                                style={{
                                  fontSize: 10,
                                  color: overdue ? "var(--c-danger)" : "var(--c-text-secondary)",
                                  marginLeft: "auto",
                                  whiteSpace: "nowrap",
                                  flexShrink: 0,
                                  fontVariantNumeric: "tabular-nums",
                                }}
                              >
                                {(n.dueDate || n.startDate || "").slice(5)}
                              </span>
                            </div>
                            <div
                              style={{
                                fontSize: 12,
                                fontWeight: 600,
                                color: "var(--c-text-heading)",
                                overflow: "hidden",
                                textOverflow: "ellipsis",
                                whiteSpace: "nowrap",
                                marginTop: 2,
                                lineHeight: "18px",
                                minHeight: 18,
                                paddingBottom: 1,
                              }}
                            >
                              {n.title}
                            </div>
                          </div>
                        )}

                        <div style={{ width: ganttWidthPx, height: ROW_H, position: "relative", zIndex: 4 }}>
                          {/* Internal Control Segments (初稿 → 复核 → 发客户 → 法定绝限) */}
                          {draftSeg && (
                            <div
                              className="gantt-ctrl-seg gantt-ctrl-seg--draft"
                              style={{ left: draftSeg.left, width: draftSeg.width }}
                              title={`初稿期：${n.internalDraftStart}`}
                            >
                              {draftSeg.width >= 26 ? "初稿" : ""}
                            </div>
                          )}
                          {reviewSeg && (
                            <div
                              className="gantt-ctrl-seg gantt-ctrl-seg--review"
                              style={{ left: reviewSeg.left, width: reviewSeg.width }}
                              title={`复核日：${n.internalReviewDate}`}
                            >
                              {reviewSeg.width >= 26 ? "复核" : ""}
                            </div>
                          )}
                          {clientSeg && (
                            <div
                              className="gantt-ctrl-seg gantt-ctrl-seg--client"
                              style={{ left: clientSeg.left, width: clientSeg.width }}
                              title={`发客户日：${n.sendClientDate}`}
                            >
                              {clientSeg.width >= 32 ? "发客户" : ""}
                            </div>
                          )}
                          {dueSeg && (
                            <div
                              className="gantt-ctrl-seg gantt-ctrl-seg--due"
                              style={{ left: dueSeg.left, width: Math.max(dueSeg.width, 28) }}
                              title={`${locked ? "法定绝限" : "截止日"}：${n.dueDate}`}
                            >
                              {locked ? "法定绝限" : "截止"}
                            </div>
                          )}

                          {/* Draggable Task Bar (Double-click for inline editor) */}
                          <div
                            onPointerDown={(ev) => startGanttPointerDrag(ev, n, "move")}
                            onDoubleClick={(ev) => {
                              ev.stopPropagation();
                              openInlineBarEditor(n, ev);
                            }}
                            title={
                              locked
                                ? `法定/正式绝限：${statDue}（已锁定）；准备窗：${barStartYmd} → ${barEndYmd}（⌥+拖动调整绝限 · 双击快编）`
                                : `${shortCase} · ${n.title} (${barStartYmd} → ${barEndYmd}) · 双击快编`
                            }
                            style={{
                              position: "absolute",
                              left: leftPx,
                              width: barWidthPx,
                              top: hasInternalControls ? 24 : "50%",
                              transform: hasInternalControls ? undefined : "translateY(-50%)",
                              height: hasInternalControls ? 17 : l1 ? 22 : 18,
                              borderRadius: 5,
                              background: waiting
                                ? "var(--c-bg-elevated)"
                                : locked
                                ? "var(--c-primary-light)"
                                : color,
                              border: waiting
                                ? `1.5px dashed ${color}`
                                : locked
                                ? `1.5px solid ${color}`
                                : preview
                                ? "1.5px solid var(--c-on-solid)"
                                : "none",
                              color: waiting || locked ? color : "var(--c-on-solid)",
                              cursor: "grab",
                              display: "flex",
                              alignItems: "center",
                              paddingInline: 7,
                              fontSize: 10.5,
                              fontWeight: 600,
                              userSelect: "none",
                              WebkitUserSelect: "none",
                              boxShadow: preview ? "var(--c-shadow-pop)" : undefined,
                            }}
                          >
                            <span
                              onPointerDown={(ev) => startGanttPointerDrag(ev, n, "resize-start")}
                              title="拖动调整开始日期"
                              style={{ position: "absolute", left: 0, top: 0, bottom: 0, width: 7, cursor: "ew-resize" }}
                            />
                            <span
                              style={{
                                overflow: "hidden",
                                textOverflow: "ellipsis",
                                whiteSpace: "nowrap",
                                pointerEvents: "none",
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 4,
                              }}
                            >
                              {showOverdueChipInside && (
                                <span
                                  style={{
                                    fontSize: 9.5,
                                    fontWeight: 700,
                                    padding: "0 4px",
                                    borderRadius: 3,
                                    background: locked ? "var(--c-danger)" : "rgba(0,0,0,0.22)",
                                    color: "var(--c-on-solid)",
                                    flexShrink: 0,
                                  }}
                                >
                                  逾期
                                </span>
                              )}
                              {!showTitleOutside && <span>{n.title}</span>}
                            </span>
                            <span
                              onPointerDown={(ev) => startGanttPointerDrag(ev, n, "resize-end")}
                              title="拖动调整截止日期"
                              style={{ position: "absolute", right: 0, top: 0, bottom: 0, width: 7, cursor: "ew-resize" }}
                            />
                          </div>

                          {/* External Right-Side Label for Narrow & Hollow-Locked Bars */}
                          {showTitleOutside && (
                            <div
                              style={{
                                position: "absolute",
                                left: outsideLabelLeftPx,
                                top: hasInternalControls ? 24 : "50%",
                                transform: hasInternalControls ? undefined : "translateY(-50%)",
                                height: hasInternalControls ? 17 : l1 ? 22 : 18,
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 5,
                                whiteSpace: "nowrap",
                                pointerEvents: "none",
                                zIndex: 5,
                              }}
                            >
                              {overdue && !showOverdueChipInside && (
                                <span
                                  className="dl-chip dl-chip--r1"
                                  style={{ fontSize: 9.5, padding: "0 4px", lineHeight: "14px" }}
                                >
                                  逾期
                                </span>
                              )}
                              <span
                                style={{
                                  fontSize: 11.5,
                                  fontWeight: 600,
                                  color: "var(--c-text-heading)",
                                  padding: "1px 6px",
                                  borderRadius: 4,
                                  background: "color-mix(in srgb, var(--c-bg-card) 86%, transparent)",
                                }}
                              >
                                {n.title}
                              </span>
                            </div>
                          )}

                          {/* Statutory Deadline Pin Marker */}
                          {locked && statDue && (
                            <div
                              onClick={() => onInspectNode(n.nodeCode)}
                              title={`法定/正式绝限日期：${statDue}`}
                              style={{
                                position: "absolute",
                                left: pinLeftPx + pxPerDay * 0.5 - 6,
                                top: hasInternalControls ? 32 : "50%",
                                transform: "translateY(-50%) rotate(45deg)",
                                width: 11,
                                height: 11,
                                borderRadius: 2,
                                background: "var(--c-danger)",
                                border: "1.5px solid var(--c-bg-elevated)",
                                cursor: "pointer",
                                zIndex: 6,
                              }}
                            />
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>

      {/* Bar Drag Floating Preview */}
      {barPreview && (
        <div
          style={{
            position: "fixed",
            left: barPreview.clientX + 12,
            top: barPreview.clientY - 34,
            zIndex: 145,
            pointerEvents: "none",
            padding: "5px 10px",
            borderRadius: 8,
            background: "var(--c-bg-elevated)",
            border: "1px solid var(--c-primary)",
            boxShadow: "var(--c-shadow-pop)",
            fontSize: 11,
            fontWeight: 700,
          }}
          className="font-mono-code"
        >
          {barPreview.isInternalTrack
            ? `绝限 ${barPreview.lockedDueDate} 锁定 · 准备窗 ${barPreview.startDate} → ${barPreview.dueDate}`
            : `${barPreview.startDate} → ${barPreview.dueDate}`}
        </div>
      )}

      {/* Unscheduled Slot Drag Floating Preview */}
      {unscheduledDrag && (
        <div
          style={{
            position: "fixed",
            left: unscheduledDrag.clientX + 14,
            top: unscheduledDrag.clientY - 28,
            zIndex: 145,
            pointerEvents: "none",
            padding: "5px 10px",
            borderRadius: 8,
            background: "var(--c-bg-elevated)",
            border: "1px solid var(--c-primary)",
            boxShadow: "var(--c-shadow-pop)",
            fontSize: 11.5,
            fontWeight: 600,
          }}
        >
          <span>{unscheduledDrag.node.title}</span>
          <span className="font-mono-code" style={{ marginLeft: 8, color: "var(--c-primary)" }}>
            {unscheduledDrag.hoverYmd ? `→ ${unscheduledDrag.hoverYmd}` : "拖至时间轴定日"}
          </span>
        </div>
      )}

      {/* ProcessEvent ◆ Popover (useOverlayEscape) */}
      {eventPopover && (
        <div
          className="ui-card casy-popover"
          role="dialog"
          aria-label="过程事件详情"
          style={{
            position: "fixed",
            left: eventPopover.x,
            top: eventPopover.y,
            width: 300,
            zIndex: 150,
            padding: "12px 14px",
            boxShadow: "var(--c-shadow-pop)",
            display: "flex",
            flexDirection: "column",
            gap: 8,
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <span className="dl-chip" style={{ fontSize: 10.5 }}>
                ◆ {eventPopover.event.category}
              </span>
              <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                {eventPopover.event.eventDate}
              </span>
            </div>
            <button
              type="button"
              className="btn-ghost"
              style={{ padding: 3 }}
              onClick={() => setEventPopover(null)}
              aria-label="关闭"
            >
              <X size={13} />
            </button>
          </div>
          <div style={{ fontSize: 13, fontWeight: 700, color: "var(--c-text-heading)" }}>
            {eventPopover.event.title}
          </div>
          {eventPopover.event.detail && (
            <div
              style={{
                fontSize: 12,
                color: "var(--c-text-secondary)",
                lineHeight: 1.45,
                maxHeight: 84,
                overflowY: "auto",
                whiteSpace: "pre-wrap",
              }}
            >
              {eventPopover.event.detail}
            </div>
          )}
          <div style={{ display: "flex", justifyContent: "flex-end", gap: 6, paddingTop: 4 }}>
            {onInspectEvent && (
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() => {
                  const target = eventPopover.event;
                  setEventPopover(null);
                  onInspectEvent(target);
                }}
              >
                <Edit3 size={12} /> 编辑事件
              </button>
            )}
            <button
              type="button"
              className="btn-primary"
              style={{ fontSize: 11.5, padding: "4px 9px" }}
              disabled={promotingEventId === eventPopover.event.id}
              onClick={() => void handlePromoteEvent(eventPopover.event)}
            >
              {promotingEventId === eventPopover.event.id ? "转换中…" : "转为正式节点"}
            </button>
          </div>
        </div>
      )}

      {/* Double-Click Inline Bar Editor Popover (useOverlayEscape + isImeComposing) */}
      {editingBarNode && (
        <div
          className="ui-card casy-popover"
          role="dialog"
          aria-label="快捷编辑排期节点"
          style={{
            position: "fixed",
            left: editingBarNode.x,
            top: editingBarNode.y,
            width: 324,
            zIndex: 152,
            padding: "12px 14px",
            boxShadow: "var(--c-shadow-pop)",
            display: "flex",
            flexDirection: "column",
            gap: 9,
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <span style={{ fontSize: 12.5, fontWeight: 700, color: "var(--c-text-heading)" }}>
              快捷调整 · {editingBarNode.node.nodeCode}
            </span>
            <button
              type="button"
              className="btn-ghost"
              style={{ padding: 3 }}
              onClick={() => setEditingBarNode(null)}
              aria-label="关闭"
            >
              <X size={13} />
            </button>
          </div>

          <input
            type="text"
            className="input-token"
            style={{ fontSize: 12.5 }}
            value={editingBarNode.title}
            onChange={(e) =>
              setEditingBarNode((prev) => (prev ? { ...prev, title: e.target.value } : null))
            }
            onKeyDown={(e) => {
              if (isImeComposing(e)) return;
              if (e.key === "Enter") {
                e.preventDefault();
                void handleSaveInlineBar();
              }
            }}
          />

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <label style={{ display: "flex", flexDirection: "column", gap: 3, fontSize: 11, color: "var(--c-text-secondary)" }}>
              <span>开始日期</span>
              <input
                type="date"
                className="input-token font-mono-code"
                style={{ fontSize: 11.5 }}
                value={editingBarNode.startDate}
                onChange={(e) =>
                  setEditingBarNode((prev) => (prev ? { ...prev, startDate: e.target.value } : null))
                }
                onKeyDown={(e) => {
                  if (isImeComposing(e)) return;
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void handleSaveInlineBar();
                  }
                }}
              />
            </label>
            <label style={{ display: "flex", flexDirection: "column", gap: 3, fontSize: 11, color: "var(--c-text-secondary)" }}>
              <span>截止日期</span>
              <input
                type="date"
                className="input-token font-mono-code"
                style={{ fontSize: 11.5 }}
                value={editingBarNode.dueDate}
                onChange={(e) =>
                  setEditingBarNode((prev) => (prev ? { ...prev, dueDate: e.target.value } : null))
                }
                onKeyDown={(e) => {
                  if (isImeComposing(e)) return;
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void handleSaveInlineBar();
                  }
                }}
              />
            </label>
          </div>

          {isNodeDateProtected(editingBarNode.node) && (
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                fontSize: 11,
                color: "var(--c-danger)",
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={editingBarNode.overrideLock}
                onChange={(e) =>
                  setEditingBarNode((prev) =>
                    prev ? { ...prev, overrideLock: e.target.checked } : null
                  )
                }
              />
              解锁本次法定/正式期限日期调整
            </label>
          )}

          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, paddingTop: 2 }}>
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 11.5 }}
              onClick={() => {
                const code = editingBarNode.node.nodeCode;
                setEditingBarNode(null);
                onInspectNode(code);
              }}
            >
              完整详情
            </button>
            <div style={{ display: "flex", gap: 6 }}>
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() => setEditingBarNode(null)}
              >
                取消
              </button>
              <button
                type="button"
                className="btn-primary"
                style={{ fontSize: 11.5, padding: "4px 10px" }}
                disabled={savingInlineBar}
                onClick={() => void handleSaveInlineBar()}
              >
                {savingInlineBar ? "保存中…" : "保存"}
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
};
