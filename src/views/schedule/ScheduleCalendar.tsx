import React, { useEffect, useMemo, useRef, useState } from "react";
import { Calendar, ChevronLeft, ChevronRight, Lock, Plus } from "lucide-react";
import { DeadlineChip } from "../../components/ui/Primitives";
import type { TaskCreatePreset } from "../../components/TaskCreateModal";
import { beginPointerDrag } from "../../lib/dragState";
import { api } from "../../lib/ipc";
import {
  addCalendarDays,
  formatShortCaseName,
  formatSmartNodeDate,
  isNodeClosed,
  isStatutoryLocked,
} from "../../lib/nodeSemantics";
import { useViewMemory } from "../../lib/viewMemory";
import type { CalendarDayMark, Matter, NodeItem } from "../../lib/types";
import type { NodeOptimisticPatch } from "./ScheduleBoard";
import { sortCalendarAgendaNodes } from "./scheduleHelpers";

interface Props {
  nodes: NodeItem[];
  matters: Matter[];
  today: string;
  matterFilter: string;
  onUpdateNodeOptimistic: (nodeCode: string, patch: NodeOptimisticPatch) => Promise<NodeItem | void>;
  onInspectNode: (nodeCode: string) => void;
  onOpenTaskCreate?: (preset?: TaskCreatePreset) => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
}

export const ScheduleCalendar: React.FC<Props> = ({
  nodes,
  matters,
  today,
  matterFilter,
  onUpdateNodeOptimistic,
  onInspectNode,
  onOpenTaskCreate,
  onTriggerSeal,
}) => {
  const initialDate = useMemo(() => new Date(`${today}T00:00:00`), [today]);
  const [calMode, setCalMode] = useViewMemory<"month" | "two_week">("schedule.calMode", "month");
  const [calYear, setCalYear] = useState(initialDate.getFullYear());
  const [calMonth, setCalMonth] = useState(initialDate.getMonth());
  const [calAnchorYmd, setCalAnchorYmd] = useState(today);
  const [selectedCalDate, setSelectedCalDate] = useState<string | null>(null);
  const [calendarMarks, setCalendarMarks] = useState<CalendarDayMark[]>([]);
  const prevTodayRef = useRef(today);
  const [calDrag, setCalDrag] = useState<{
    nodeCode: string;
    title: string;
    x: number;
    y: number;
    hoverYmd: string | null;
    locked: boolean;
  } | null>(null);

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

  const matterByCode = useMemo(() => new Map(matters.map((m) => [m.matterCode, m])), [matters]);

  const calendarCells = useMemo(() => {
    if (calMode === "two_week") {
      const d = new Date(`${calAnchorYmd}T00:00:00Z`);
      const monDelta = -((d.getUTCDay() + 6) % 7);
      const start = addCalendarDays(calAnchorYmd, monDelta);
      const cells: Array<{ ymd: string; dayLabel: string }> = [];
      for (let i = 0; i < 14; i++) {
        const ymd = addCalendarDays(start, i);
        cells.push({ ymd, dayLabel: ymd.slice(5) });
      }
      return cells;
    }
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
  }, [calMode, calAnchorYmd, calYear, calMonth]);

  useEffect(() => {
    const validDates = calendarCells.map((c) => c.ymd).filter(Boolean) as string[];
    if (validDates.length === 0) return;
    let active = true;
    api
      .listCalendarMarks(validDates[0], validDates[validDates.length - 1])
      .then((res) => {
        if (active) setCalendarMarks(res);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [calendarCells]);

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

  return (
    <div className="casy-responsive-2col" style={{ display: "grid", gridTemplateColumns: "minmax(0, 1.55fr) 320px", gap: 14, alignItems: "start" }}>
      <div className="ui-card" style={{ padding: 14 }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 10, flexWrap: "wrap", gap: 8 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Calendar size={16} style={{ color: "var(--c-primary)" }} />
            <span className="font-serif-sc" style={{ fontSize: 18, fontWeight: 700 }}>
              {calMode === "month"
                ? `${calYear} 年 ${calMonth + 1} 月`
                : `${calendarCells[0]?.ymd} 至 ${calendarCells[calendarCells.length - 1]?.ymd}`}
            </span>
            <div className="seg-tabs" style={{ padding: 2 }}>
              <button type="button" className={`seg-tab ${calMode === "month" ? "is-active" : ""}`} style={{ fontSize: 11, padding: "2px 8px" }} onClick={() => setCalMode("month")}>
                月视图
              </button>
              <button type="button" className={`seg-tab ${calMode === "two_week" ? "is-active" : ""}`} style={{ fontSize: 11, padding: "2px 8px" }} onClick={() => setCalMode("two_week")}>
                双周详尽
              </button>
            </div>
          </div>

          <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
            <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>拖拽任务条跨日改期 · 绝限 🔒 需 ⌥+拖</span>
            <button
              type="button"
              className="btn-secondary"
              style={{ padding: "4px 8px" }}
              onClick={() => {
                if (calMode === "two_week") {
                  setCalAnchorYmd((y) => addCalendarDays(y, -14));
                } else if (calMonth === 0) {
                  setCalYear((y) => y - 1);
                  setCalMonth(11);
                } else {
                  setCalMonth((m) => m - 1);
                }
              }}
            >
              <ChevronLeft size={14} />
            </button>
            <button
              type="button"
              className="btn-secondary"
              style={{ fontSize: 12 }}
              onClick={() => {
                setCalYear(initialDate.getFullYear());
                setCalMonth(initialDate.getMonth());
                setCalAnchorYmd(today);
              }}
            >
              今天
            </button>
            <button
              type="button"
              className="btn-secondary"
              style={{ padding: "4px 8px" }}
              onClick={() => {
                if (calMode === "two_week") {
                  setCalAnchorYmd((y) => addCalendarDays(y, 14));
                } else if (calMonth === 11) {
                  setCalYear((y) => y + 1);
                  setCalMonth(0);
                } else {
                  setCalMonth((m) => m + 1);
                }
              }}
            >
              <ChevronRight size={14} />
            </button>
          </div>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "repeat(7, minmax(0, 1fr))", gap: 5 }}>
          {["一", "二", "三", "四", "五", "六", "日"].map((w) => (
            <div key={w} style={{ textAlign: "center", fontSize: 11.5, color: "var(--c-text-secondary)", paddingBottom: 4, fontWeight: 700 }}>
              周{w}
            </div>
          ))}
          {calendarCells.map((cell, idx) => {
            if (!cell.ymd) {
              return <div key={idx} style={{ minHeight: calMode === "month" ? 124 : 185 }} />;
            }
            const items = nodesByDate.get(cell.ymd) ?? [];
            const mark = marksByDate.get(cell.ymd);
            const isToday = cell.ymd === today;
            const isSelected = cell.ymd === selectedCalDate;
            const isHoverDrop = calDrag?.hoverYmd === cell.ymd;
            const maxShow = calMode === "two_week" ? 7 : 4;

            return (
              <div
                key={cell.ymd}
                data-cal-ymd={cell.ymd}
                onClick={() => setSelectedCalDate((cur) => (cur === cell.ymd ? null : cell.ymd!))}
                style={{
                  minWidth: 0,
                  minHeight: calMode === "month" ? 124 : 185,
                  borderRadius: 9,
                  padding: 6,
                  border: isHoverDrop
                    ? "2px dashed var(--c-primary)"
                    : isSelected || isToday
                    ? "1.5px solid var(--c-primary)"
                    : "1px solid var(--c-border-light)",
                  background: isHoverDrop
                    ? "var(--c-bg-selected)"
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
                    <span className="tabular-nums" style={{ fontSize: 12, fontWeight: isToday ? 700 : 600, color: isToday ? "var(--c-primary)" : "var(--c-text-secondary)" }}>
                      {cell.dayLabel}
                    </span>
                    {mark?.kind === "holiday" && (
                      <span style={{ fontSize: 9.5, fontWeight: 700, color: "var(--c-danger)", background: "var(--c-danger-light)", borderRadius: 4, padding: "0 4px", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
                        休·{mark.label}
                      </span>
                    )}
                    {mark?.kind === "makeup_workday" && (
                      <span style={{ fontSize: 9.5, fontWeight: 700, color: "var(--c-waiting)", background: "var(--c-waiting-light)", borderRadius: 4, padding: "0 4px", whiteSpace: "nowrap" }}>
                        班
                      </span>
                    )}
                  </div>
                  {onOpenTaskCreate && (
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ padding: "0 3px", fontSize: 11 }}
                      title={`在 ${cell.ymd} 新建任务`}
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

                {items.slice(0, maxShow).map((n) => {
                  const m = matterByCode.get(n.matterCode);
                  const shortClient = m?.clientGroup || n.clientGroup || n.matterCode;
                  const closed = isNodeClosed(n.status);
                  const locked = isStatutoryLocked(n);
                  return (
                    <div
                      key={n.id}
                      onPointerDown={(ev) => {
                        if (ev.button !== 0) return;
                        ev.stopPropagation();
                        const allowOverride = ev.altKey;
                        beginPointerDrag({
                          startX: ev.clientX,
                          startY: ev.clientY,
                          hitAttr: "data-cal-ymd",
                          onMove: (x, y, hoverYmd) => {
                            setCalDrag({
                              nodeCode: n.nodeCode,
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
                              onTriggerSeal("日历拖拽已改期", `${n.title} → ${targetYmd}`, "gold", {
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
                              });
                            } catch {
                              // App.tsx already rolled back and displayed rollback toast
                            }
                          },
                          onClick: () => onInspectNode(n.nodeCode),
                        });
                      }}
                      title={`[${shortClient}] ${n.title} (${n.status})`}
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
                        opacity: calDrag?.nodeCode === n.nodeCode ? 0.45 : 1,
                      }}
                    >
                      <div style={{ display: "flex", alignItems: "center", gap: 3, fontWeight: 700, fontSize: 9.5, opacity: 0.85, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {locked && <Lock size={9} />}
                        <span>{shortClient}</span>
                      </div>
                      <div style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {n.title}
                      </div>
                    </div>
                  );
                })}
                {items.length > maxShow && (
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
                    title={`查看 ${cell.ymd} 全部 ${items.length} 项排期`}
                    onClick={(ev) => {
                      ev.stopPropagation();
                      setSelectedCalDate(cell.ymd!);
                    }}
                  >
                    +{items.length - maxShow} 项展开
                  </button>
                )}
              </div>
            );
          })}
        </div>
      </div>

      {/* Right Day Detail Agenda */}
      <div className="ui-card" style={{ overflow: "hidden" }}>
        <div style={{ padding: "12px 14px", borderBottom: "1px solid var(--c-border-light)", display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong style={{ fontSize: 13.5 }}>
            {selectedCalDate
              ? `${selectedCalDate} 当日排期 (${(nodesByDate.get(selectedCalDate) ?? []).length})`
              : "近 14 日到期排期"}
          </strong>
          {selectedCalDate && onOpenTaskCreate && (
            <button
              type="button"
              className="btn-primary"
              style={{ fontSize: 11.5, padding: "3px 9px" }}
              onClick={() => onOpenTaskCreate({ dueDate: selectedCalDate, mode: "single" })}
            >
              <Plus size={12} /> 新建当日任务
            </button>
          )}
        </div>
        <div className="ui-hairline-list" style={{ maxHeight: "62vh", overflowY: "auto" }}>
          {(selectedCalDate
            ? nodesByDate.get(selectedCalDate) ?? []
            : sortCalendarAgendaNodes(nodes)
          ).map((n) => {
            const m = matterByCode.get(n.matterCode);
            return (
              <div
                key={n.id}
                className="ui-hairline-row"
                style={{ cursor: "pointer" }}
                onClick={() => onInspectNode(n.nodeCode)}
              >
                <div style={{ minWidth: 0 }}>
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
                  <div style={{ fontSize: 13, fontWeight: 600, marginTop: 3 }}>{n.title}</div>
                  <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 2 }}>
                    {formatSmartNodeDate(n).primaryLabel} · {n.status}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      </div>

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
            <span className="font-mono-code" style={{ marginLeft: 8, color: calDrag.locked ? "var(--c-danger)" : "var(--c-primary)" }}>
              {calDrag.locked ? "受保护(按住⌥改期)" : `→ ${calDrag.hoverYmd}`}
            </span>
          )}
        </div>
      )}
    </div>
  );
};
