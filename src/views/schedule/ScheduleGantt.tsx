import React, { useEffect, useMemo, useRef, useState } from "react";
import { Crosshair, GitCommitHorizontal, Lock, ZoomIn, ZoomOut } from "lucide-react";
import { LinearStatusGlyph } from "../../components/ui/Primitives";
import { setInternalDragActive } from "../../lib/dragState";
import { api } from "../../lib/ipc";
import {
  addCalendarDays,
  formatShortCaseName,
  isNodeClosed,
  isStatutoryLocked,
  isWaitingOfficial,
  isWbsL1,
  isWbsL2,
} from "../../lib/nodeSemantics";
import { useViewMemory } from "../../lib/viewMemory";
import type { CalendarDayMark, Matter, NodeDependency, NodeItem } from "../../lib/types";
import type { NodeOptimisticPatch } from "./ScheduleBoard";
import { isDependencyViolated } from "./scheduleHelpers";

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
}

function parseMs(ymd: string): number | null {
  if (!ymd || ymd.length < 10) return null;
  const ms = Date.parse(`${ymd.slice(0, 10)}T00:00:00Z`);
  return Number.isNaN(ms) ? null : ms;
}

export const ScheduleGantt: React.FC<Props> = ({
  nodes,
  matters,
  today,
  orderNodes,
  onUpdateNodeOptimistic,
  onInspectNode,
  onTriggerSeal,
}) => {
  const [pxPerDay, setPxPerDay] = useViewMemory<number>("schedule.ganttPxPerDay", 16);
  const [collapseL2, setCollapseL2] = useViewMemory<boolean>("schedule.ganttCollapseL2", false);
  const [ganttRangeDaysBack, setGanttRangeDaysBack] = useState<number>(21);
  const [ganttRangeDaysForward, setGanttRangeDaysForward] = useState<number>(120);
  const [calendarMarks, setCalendarMarks] = useState<CalendarDayMark[]>([]);
  const [dependencies, setDependencies] = useState<NodeDependency[]>([]);
  const [presetScrollTick, setPresetScrollTick] = useState(0);
  const ganttScrollRef = useRef<HTMLDivElement | null>(null);

  const [barPreview, setBarPreview] = useState<{
    nodeCode: string;
    startDate: string;
    dueDate: string;
    isInternalTrack: boolean;
    lockedDueDate: string;
    clientX: number;
    clientY: number;
  } | null>(null);

  const matterByCode = useMemo(() => new Map(matters.map((m) => [m.matterCode, m])), [matters]);
  const ganttStartYmd = useMemo(() => addCalendarDays(today, -ganttRangeDaysBack), [today, ganttRangeDaysBack]);
  const ganttEndYmd = useMemo(() => addCalendarDays(today, ganttRangeDaysForward), [today, ganttRangeDaysForward]);
  const ganttTotalDays = ganttRangeDaysBack + ganttRangeDaysForward + 1;
  const ganttWidthPx = Math.max(820, ganttTotalDays * pxPerDay);
  const ganttStartMs = parseMs(ganttStartYmd) ?? Date.now();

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

  const ganttRows = useMemo(() => {
    const list = nodes.filter((n) => {
      if (collapseL2 && isWbsL2(n)) return false;
      return Boolean(n.dueDate || n.startDate || n.internalDraftStart);
    });
    return orderNodes(list);
  }, [nodes, collapseL2, orderNodes]);

  const ganttDayHeaders = useMemo(() => {
    const months: Array<{ label: string; leftPx: number; widthPx: number }> = [];
    const ticks: Array<{ ymd: string; label: string; leftPx: number; mark?: CalendarDayMark; isMonday: boolean }> = [];
    let curMonth = "";
    let monthStartIdx = 0;

    for (let i = 0; i < ganttTotalDays; i++) {
      const ymd = addCalendarDays(ganttStartYmd, i);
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
    return { months, ticks };
  }, [ganttStartYmd, ganttTotalDays, pxPerDay, marksByDate]);

  const scrollGanttToToday = () => {
    const el = ganttScrollRef.current;
    if (!el) return;
    const todayOffset = ganttRangeDaysBack * pxPerDay;
    el.scrollTo({ left: Math.max(0, todayOffset - el.clientWidth / 3), behavior: "smooth" });
  };

  useEffect(() => {
    const t = window.setTimeout(() => {
      const el = ganttScrollRef.current;
      if (!el) return;
      const todayOffset = ganttRangeDaysBack * pxPerDay;
      el.scrollTo({ left: Math.max(0, todayOffset - el.clientWidth / 3), behavior: "smooth" });
    }, 60);
    return () => window.clearTimeout(t);
    // Re-scroll on mount and whenever a zoom preset changes
  }, [presetScrollTick]);

  const rowGeometryByCode = useMemo(() => {
    const ROW_H = 44;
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
  }, [ganttRows, ganttStartMs, pxPerDay, today]);

  const startGanttPointerDrag = (
    e: React.PointerEvent,
    n: NodeItem,
    mode: "move" | "resize-start" | "resize-end"
  ) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    const locked = isStatutoryLocked(n);
    const forceStatutoryOverride = e.altKey;
    const editingInternalTrack = locked && !forceStatutoryOverride;

    const startX = e.clientX;
    const origDue = n.dueDate || n.startDate || today;
    const origStart = editingInternalTrack
      ? n.internalDraftStart || n.startDate || addCalendarDays(origDue, -7)
      : n.startDate || n.dueDate || today;
    const origInternalEnd = editingInternalTrack
      ? n.sendClientDate || origDue
      : origDue;

    let moved = false;
    let latestStart = origStart;
    let latestEnd = origInternalEnd;

    const handleMove = (ev: PointerEvent) => {
      const dx = ev.clientX - startX;
      if (!moved && Math.abs(dx) < 5) return;
      if (!moved) {
        moved = true;
        setInternalDragActive(true);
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
        // Keep internal preparation window within statutory lock date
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

    const cleanup = () => {
      window.removeEventListener("pointermove", handleMove);
      window.removeEventListener("pointerup", handleUp);
      window.removeEventListener("pointercancel", handleCancel);
      setInternalDragActive(false);
      setBarPreview(null);
    };

    const handleUp = async () => {
      cleanup();
      if (!moved) {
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
            "已调整内部排程窗口（法定绝限保持锁定）",
            `${n.title} · 准备期 ${latestStart} → ${latestEnd} · 绝限仍为 ${origDue}`,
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
                    // rollback toast handled in App.tsx
                  }
                })();
              },
            }
          );
        } catch {
          // App.tsx already rolled back and displayed rollback toast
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
                    // rollback toast handled in App.tsx
                  }
                })();
              },
            }
          );
        } catch {
          // App.tsx already rolled back and displayed rollback toast
        }
      }
    };

    const handleCancel = () => cleanup();

    window.addEventListener("pointermove", handleMove, { passive: false });
    window.addEventListener("pointerup", handleUp);
    window.addEventListener("pointercancel", handleCancel);
  };

  return (
    <>
      <div className="ui-card" style={{ padding: "9px 14px", display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
          <button type="button" className="btn-secondary" style={{ padding: "4px 8px" }} onClick={() => setPxPerDay((p) => Math.max(4, p - 4))} title="缩小时间刻度">
            <ZoomOut size={13} />
          </button>
          <input
            type="range"
            min={4}
            max={48}
            step={1}
            value={pxPerDay}
            onChange={(e) => setPxPerDay(Number(e.target.value))}
            style={{ width: 92, accentColor: "var(--c-primary)" }}
          />
          <button type="button" className="btn-secondary" style={{ padding: "4px 8px" }} onClick={() => setPxPerDay((p) => Math.min(48, p + 4))} title="放大时间刻度">
            <ZoomIn size={13} />
          </button>
          <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", minWidth: 50 }}>
            {pxPerDay}px/天
          </span>

          {[
            { px: 32, label: "日详尽", back: 7, fwd: 35 },
            { px: 18, label: "双周", back: 10, fwd: 60 },
            { px: 10, label: "月度", back: 21, fwd: 120 },
            { px: 5, label: "季度全览", back: 30, fwd: 240 },
          ].map((preset) => (
            <button
              key={preset.label}
              type="button"
              className={Math.abs(pxPerDay - preset.px) <= 2 ? "pill-btn is-active" : "pill-btn"}
              style={{ fontSize: 11 }}
              onClick={() => {
                setPxPerDay(preset.px);
                setGanttRangeDaysBack(preset.back);
                setGanttRangeDaysForward(preset.fwd);
                setPresetScrollTick((t) => t + 1);
              }}
            >
              {preset.label}
            </button>
          ))}

          <button type="button" className="btn-secondary" style={{ fontSize: 11.5 }} onClick={scrollGanttToToday}>
            <Crosshair size={12} /> 定位今天
          </button>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 11, color: "var(--c-text-secondary)", flexWrap: "wrap" }}>
          <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
            <Lock size={11} style={{ color: "var(--c-danger)" }} /> 法定绝限默认锁定（拖动仅调准备窗 · ⌥+拖改绝限）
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

      <div
        className="ui-card"
        style={{ overflow: "hidden" }}
        onWheel={(e) => {
          if (e.ctrlKey || e.metaKey) {
            e.preventDefault();
            setPxPerDay((p) => Math.max(4, Math.min(48, p + (e.deltaY < 0 ? 3 : -3))));
          }
        }}
      >
        <div ref={ganttScrollRef} style={{ overflowX: "auto", overflowY: "auto", maxHeight: "64vh", position: "relative" }}>
          <div style={{ width: 320 + ganttWidthPx, position: "relative" }}>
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
              <div
                style={{
                  width: 320,
                  flexShrink: 0,
                  position: "sticky",
                  left: 0,
                  zIndex: 25,
                  background: "var(--c-bg-subtle)",
                  padding: "10px 12px",
                  borderRight: "1px solid var(--c-border)",
                  fontSize: 11.5,
                  fontWeight: 700,
                }}
              >
                案件 · 排期任务 ({ganttRows.length})
              </div>
              <div style={{ width: ganttWidthPx, height: 42, position: "relative" }}>
                {ganttDayHeaders.months.map((m) => (
                  <div
                    key={m.label}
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
                    }}
                  >
                    {m.label}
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
                    left: ganttRangeDaysBack * pxPerDay,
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

            {/* Body Container with Holiday Columns & Dependency Overlay */}
            <div style={{ position: "relative" }}>
              {/* Vertical holiday/makeup stripes behind bars */}
              <div
                style={{
                  position: "absolute",
                  left: 320,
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
                    left: ganttRangeDaysBack * pxPerDay,
                    top: 0,
                    bottom: 0,
                    width: 1.5,
                    background: "var(--c-danger)",
                    opacity: 0.45,
                  }}
                />
              </div>

              {/* Dependency Bezier Overlay */}
              {dependencies.length > 0 && ganttRows.length > 0 && (
                <svg
                  width={ganttWidthPx}
                  height={ganttRows.length * 44}
                  style={{
                    position: "absolute",
                    left: 320,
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
                      violated ? " · ⚠️ 前置截止晚于后续节点" : " · 前置依赖正常"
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

              {/* Rows */}
              {ganttRows.map(({ node: n, depth }) => {
                const m = matterByCode.get(n.matterCode);
                const shortCase = m ? formatShortCaseName(m) : n.matterCode;
                const locked = isStatutoryLocked(n);
                const preview = barPreview?.nodeCode === n.nodeCode ? barPreview : null;

                // Dual-track display: for locked statutory nodes, show personal prep window + locked pin
                const prepStart = preview?.isInternalTrack
                  ? preview.startDate
                  : n.internalDraftStart || n.startDate || n.dueDate || today;
                const prepEnd = preview?.isInternalTrack
                  ? preview.dueDate
                  : n.sendClientDate || n.dueDate || prepStart;
                const statDue = preview && !preview.isInternalTrack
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
                const color = waiting
                  ? "var(--c-waiting)"
                  : overdue || locked
                  ? "var(--c-danger)"
                  : n.dateCertainty === "客户约定"
                  ? "var(--c-waiting)"
                  : "var(--c-primary)";

                return (
                  <div
                    key={n.id}
                    style={{
                      display: "flex",
                      height: 44,
                      borderBottom: "1px solid var(--c-border-light)",
                      background: l1 ? "color-mix(in srgb, var(--c-bg-subtle) 45%, transparent)" : "transparent",
                    }}
                  >
                    <button
                      type="button"
                      onClick={() => onInspectNode(n.nodeCode)}
                      style={{
                        width: 320,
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
                      }}
                    >
                      <div style={{ display: "flex", alignItems: "center", gap: 5 }}>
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
                        <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {shortCase}
                        </span>
                        <span className="font-mono-code" style={{ fontSize: 10, color: overdue ? "var(--c-danger)" : "var(--c-text-secondary)", marginLeft: "auto" }}>
                          {(n.dueDate || n.startDate || "").slice(5)}
                        </span>
                      </div>
                      <div style={{ fontSize: 12, fontWeight: 600, color: "var(--c-text-heading)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", marginTop: 2 }}>
                        {n.title}
                      </div>
                    </button>

                    <div style={{ width: ganttWidthPx, height: 44, position: "relative", zIndex: 4 }}>
                      {/* Dual-track preparation or full bar */}
                      <div
                        onPointerDown={(ev) => startGanttPointerDrag(ev, n, "move")}
                        title={
                          locked
                            ? `🔒 法定/正式绝限：${statDue}（已锁定）；内部准备窗：${barStartYmd} → ${barEndYmd}（拖动调整准备窗，⌥+拖改绝限）`
                            : `${shortCase} · ${n.title} (${barStartYmd} → ${barEndYmd})`
                        }
                        style={{
                          position: "absolute",
                          left: leftPx,
                          width: barWidthPx,
                          top: "50%",
                          transform: "translateY(-50%)",
                          height: l1 ? 22 : 18,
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
                          boxShadow: preview ? "var(--c-shadow-pop)" : undefined,
                        }}
                      >
                        <span
                          onPointerDown={(ev) => startGanttPointerDrag(ev, n, "resize-start")}
                          title="拖动调整开始日期"
                          style={{ position: "absolute", left: 0, top: 0, bottom: 0, width: 7, cursor: "ew-resize" }}
                        />
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", pointerEvents: "none", display: "inline-flex", alignItems: "center", gap: 4 }}>
                          {overdue && (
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
                          <span>{barWidthPx >= 68 ? n.title : barEndYmd.slice(5)}</span>
                        </span>
                        <span
                          onPointerDown={(ev) => startGanttPointerDrag(ev, n, "resize-end")}
                          title="拖动调整截止日期"
                          style={{ position: "absolute", right: 0, top: 0, bottom: 0, width: 7, cursor: "ew-resize" }}
                        />
                      </div>

                      {/* Statutory Deadline Pin Marker */}
                      {locked && statDue && (
                        <div
                          onClick={() => onInspectNode(n.nodeCode)}
                          title={`🔒 法定/正式绝限日期：${statDue}`}
                          style={{
                            position: "absolute",
                            left: pinLeftPx + pxPerDay * 0.5 - 6,
                            top: "50%",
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
            ? `🔒 绝限 ${barPreview.lockedDueDate} 不变 · 准备窗 ${barPreview.startDate} → ${barPreview.dueDate}`
            : `${barPreview.startDate} → ${barPreview.dueDate}`}
        </div>
      )}
    </>
  );
};
