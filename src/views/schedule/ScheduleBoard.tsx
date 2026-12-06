import React, { useMemo, useState } from "react";
import { Kanban, Lock, Plus } from "lucide-react";
import {
  DeadlineChip,
  LinearPriorityBars,
  LinearStatusGlyph,
  NodeNatureBadge,
} from "../../components/ui/Primitives";
import type { TaskCreatePreset } from "../../components/TaskCreateModal";
import { beginPointerDrag } from "../../lib/dragState";
import { api } from "../../lib/ipc";
import { isImeComposing } from "../../lib/keyboard";
import { formatShortCaseName, isNodeClosed, isStatutoryLocked } from "../../lib/nodeSemantics";
import { useViewMemory } from "../../lib/viewMemory";
import type { Matter, NodeItem } from "../../lib/types";
import { formatBoardOverflowLabel, sliceBoardColumnCards } from "./scheduleHelpers";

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

interface Props {
  nodes: NodeItem[];
  matters: Matter[];
  matterFilter: string;
  onUpdateNodeOptimistic: (nodeCode: string, patch: NodeOptimisticPatch) => Promise<NodeItem | void>;
  onCompleteNode: (node: NodeItem, note?: string) => void;
  onInspectNode: (nodeCode: string) => void;
  onOpenTaskCreate?: (preset?: TaskCreatePreset) => void;
  onMutated: () => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
}

const COLUMNS = [
  { id: "todo", title: "未开始", targetStatus: "未开始", accent: "var(--c-text-secondary)", match: (n: NodeItem) => n.status === "未开始" },
  { id: "in_progress", title: "进行中 / 待召开", targetStatus: "进行中", accent: "var(--c-primary)", match: (n: NodeItem) => n.status === "进行中" || n.status === "待召开" },
  { id: "client", title: "待客户确认 / 待核验", targetStatus: "待客户确认", accent: "var(--c-warning)", match: (n: NodeItem) => n.status === "待客户确认" || n.status === "待核验" },
  { id: "waiting", title: "待官方排期通知", targetStatus: "待通知", accent: "var(--c-waiting)", match: (n: NodeItem) => n.status === "待通知" },
  { id: "done", title: "已完成", targetStatus: "已完成", accent: "var(--c-success)", match: (n: NodeItem) => isNodeClosed(n.status) },
];

export const ScheduleBoard: React.FC<Props> = ({
  nodes,
  matters,
  matterFilter,
  onUpdateNodeOptimistic,
  onCompleteNode,
  onInspectNode,
  onOpenTaskCreate,
  onMutated,
  onTriggerSeal,
}) => {
  const [boardSwimlane, setBoardSwimlane] = useViewMemory<"none" | "matter" | "client">(
    "schedule.boardSwimlane",
    "none"
  );
  const [kanbanDrag, setKanbanDrag] = useState<{
    nodeCode: string;
    title: string;
    x: number;
    y: number;
    hoverStatus: string | null;
  } | null>(null);
  const [boardQuickAdd, setBoardQuickAdd] = useState<Record<string, string>>({});

  const matterByCode = useMemo(() => new Map(matters.map((m) => [m.matterCode, m])), [matters]);

  const swimlanes = useMemo(() => {
    if (boardSwimlane === "none") return [{ key: "all", label: "全部工作流", items: nodes }];
    const map = new Map<string, NodeItem[]>();
    for (const n of nodes) {
      const k = boardSwimlane === "matter" ? n.matterCode : n.clientGroup || "未分类";
      const arr = map.get(k) ?? [];
      arr.push(n);
      map.set(k, arr);
    }
    return Array.from(map.entries())
      .map(([k, arr]) => ({
        key: k,
        label:
          boardSwimlane === "matter"
            ? formatShortCaseName(matterByCode.get(k) ?? { matterCode: k, clientGroup: "", title: "" })
            : k,
        items: arr,
      }))
      .sort((a, b) => a.key.localeCompare(b.key));
  }, [nodes, boardSwimlane, matterByCode]);

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
          <Kanban size={14} style={{ color: "var(--c-primary)" }} />
          <span style={{ fontSize: 12, fontWeight: 700 }}>泳道视角：</span>
          {(
            [
              { id: "none", label: "标准看板" },
              { id: "matter", label: "按案件泳道" },
              { id: "client", label: "按客户泳道" },
            ] as const
          ).map((sw) => (
            <button
              key={sw.id}
              type="button"
              className={boardSwimlane === sw.id ? "pill-btn is-active" : "pill-btn"}
              style={{ fontSize: 11.5 }}
              onClick={() => setBoardSwimlane(sw.id)}
            >
              {sw.label}
            </button>
          ))}
        </div>
        <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
          拖拽跨列瞬时乐观更新（零闪烁） · 轻点卡片打开详情抽屉
        </span>
      </div>

      {swimlanes.map((lane) => (
        <div key={lane.key} style={{ display: "flex", flexDirection: "column", gap: 7 }}>
          {boardSwimlane !== "none" && (
            <div style={{ fontSize: 12.5, fontWeight: 700, color: "var(--c-primary)", padding: "2px 4px", borderBottom: "1px solid var(--c-border-light)" }}>
              {lane.label} ({lane.items.filter((n) => !isNodeClosed(n.status)).length} 未完 / {lane.items.length} 总)
            </div>
          )}
          <div style={{ display: "grid", gridTemplateColumns: "repeat(5, minmax(215px, 1fr))", gap: 10, overflowX: "auto", alignItems: "start" }}>
            {COLUMNS.map((col) => {
              const allColCards = lane.items.filter(col.match);
              const { visible: colCards, total, limit, truncated } = sliceBoardColumnCards(
                allColCards,
                col.id
              );
              const hovered = kanbanDrag?.hoverStatus === col.targetStatus;
              const defaultMc =
                boardSwimlane === "matter"
                  ? lane.key
                  : matterFilter !== "全部"
                  ? matterFilter
                  : matters[0]?.matterCode || "";
              const draftVal = boardQuickAdd[`${lane.key}:${col.id}`] || "";

              return (
                <div
                  key={col.id}
                  data-kanban-status={col.targetStatus}
                  className="ui-card"
                  style={{
                    padding: 9,
                    background: hovered ? "var(--c-bg-selected)" : "var(--c-bg-subtle)",
                    borderColor: hovered ? "var(--c-primary)" : undefined,
                    boxShadow: hovered ? "0 0 0 1.5px var(--c-primary)" : undefined,
                    minHeight: boardSwimlane === "none" ? 390 : 120,
                    display: "flex",
                    flexDirection: "column",
                    gap: 7,
                    transition: "background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out)",
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "2px 3px" }}>
                    <span style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12, fontWeight: 700, color: col.accent }}>
                      <LinearStatusGlyph status={col.targetStatus} size={13} />
                      {col.title}
                    </span>
                    <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                      <span className="dl-chip" style={{ fontSize: 10.5 }}>
                        {truncated ? `${colCards.length}/${total}` : colCards.length}
                      </span>
                      {onOpenTaskCreate && col.id !== "done" && (
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 2 }}
                          title={`在此列「${col.targetStatus}」新建任务`}
                          onClick={() =>
                            onOpenTaskCreate({
                              status: col.targetStatus,
                              matterCodes: defaultMc ? [defaultMc] : undefined,
                              mode: "single",
                            })
                          }
                        >
                          <Plus size={12} />
                        </button>
                      )}
                    </div>
                  </div>

                  <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                    {colCards.map((n) => {
                      const m = matterByCode.get(n.matterCode);
                      const shortCase = m ? formatShortCaseName(m) : n.matterCode;
                      const locked = isStatutoryLocked(n);
                      return (
                        <div
                          key={n.id}
                          onPointerDown={(ev) => {
                            if (ev.button !== 0) return;
                            beginPointerDrag({
                              startX: ev.clientX,
                              startY: ev.clientY,
                              hitAttr: "data-kanban-status",
                              onMove: (x, y, hoverTarget) => {
                                setKanbanDrag({
                                  nodeCode: n.nodeCode,
                                  title: n.title,
                                  x,
                                  y,
                                  hoverStatus: hoverTarget,
                                });
                              },
                              onCancel: () => setKanbanDrag(null),
                              onDrop: async (targetStatus) => {
                                setKanbanDrag(null);
                                if (!targetStatus || targetStatus === n.status) return;
                                const prevStatus = n.status;
                                const prevPct = n.progressPct;
                                if (targetStatus === "已完成") {
                                  onCompleteNode(n, "看板拖拽办结");
                                } else {
                                  try {
                                    await onUpdateNodeOptimistic(n.nodeCode, {
                                      status: targetStatus,
                                      progressPct: targetStatus === "未开始" ? 0 : Math.max(n.progressPct || 25, 25),
                                    });
                                    onTriggerSeal(`已移至「${targetStatus}」`, n.title, "gold", {
                                      label: "撤回状态",
                                      onUndo: () => {
                                        void (async () => {
                                          try {
                                            await onUpdateNodeOptimistic(n.nodeCode, {
                                              status: prevStatus,
                                              progressPct: prevPct,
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
                                }
                              },
                              onClick: () => onInspectNode(n.nodeCode),
                            });
                          }}
                          className="ui-card"
                          style={{
                            padding: "9px 10px",
                            cursor: "grab",
                            background: "var(--c-bg-elevated)",
                            display: "flex",
                            flexDirection: "column",
                            gap: 5,
                            opacity: kanbanDrag?.nodeCode === n.nodeCode ? 0.45 : 1,
                            userSelect: "none",
                          }}
                        >
                          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4 }}>
                            <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {shortCase}
                            </span>
                            <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                              {locked && (
                                <span title="法定绝限 / 正式日期" style={{ display: "inline-flex" }}>
                                  <Lock size={10} style={{ color: "var(--c-danger)" }} />
                                </span>
                              )}
                              <LinearPriorityBars node={n} size={11} />
                            </span>
                          </div>
                          <div style={{ fontSize: 12.5, fontWeight: 600, color: "var(--c-text-heading)", lineHeight: 1.38 }}>
                            {n.title}
                          </div>
                          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4, flexWrap: "wrap" }}>
                            <DeadlineChip
                              daysRemaining={n.daysRemaining}
                              status={n.status}
                              needsReview={n.needsReview}
                              dateCertainty={n.dateCertainty}
                              dueDate={n.dueDate}
                              windowLabel={n.windowLabel}
                            />
                            <NodeNatureBadge node={n} />
                          </div>
                        </div>
                      );
                    })}
                    {truncated && (
                      <div
                        style={{
                          fontSize: 11,
                          color: "var(--c-text-secondary)",
                          textAlign: "center",
                          padding: "5px 6px",
                          borderRadius: 6,
                          border: "1px dashed var(--c-border)",
                          background: "var(--c-bg-page)",
                        }}
                      >
                        {formatBoardOverflowLabel(total, limit)}
                      </div>
                    )}
                  </div>

                  {(col.id === "todo" || col.id === "in_progress") && defaultMc && (
                    <input
                      className="input-token"
                      style={{ fontSize: 11, padding: "4px 7px", marginTop: "auto" }}
                      placeholder={`+ 回车快速记入 ${defaultMc}…`}
                      value={draftVal}
                      onChange={(e) => setBoardQuickAdd((p) => ({ ...p, [`${lane.key}:${col.id}`]: e.target.value }))}
                      onKeyDown={async (e) => {
                        if (isImeComposing(e)) return;
                        if (e.key === "Enter" && draftVal.trim()) {
                          e.preventDefault();
                          const quickTitle = draftVal.trim();
                          try {
                            await api.createNode({
                              matterCode: defaultMc,
                              title: quickTitle,
                              status: col.targetStatus,
                              dateCertainty: "内部目标",
                            });
                            setBoardQuickAdd((p) => ({ ...p, [`${lane.key}:${col.id}`]: "" }));
                            onMutated();
                            onTriggerSeal("已快速记入排期", `${defaultMc} · ${quickTitle}`, "gold");
                          } catch (err) {
                            onTriggerSeal("快速记入失败", String(err), "oxblood");
                          }
                        }
                      }}
                    />
                  )}
                </div>
              );
            })}
          </div>
        </div>
      ))}

      {kanbanDrag && (
        <div
          style={{
            position: "fixed",
            left: kanbanDrag.x + 12,
            top: kanbanDrag.y + 12,
            zIndex: 145,
            pointerEvents: "none",
            padding: "7px 12px",
            borderRadius: 9,
            background: "var(--c-bg-elevated)",
            border: "1.5px solid var(--c-primary)",
            boxShadow: "var(--c-shadow-pop)",
            fontSize: 12,
            fontWeight: 700,
            maxWidth: 260,
          }}
        >
          {kanbanDrag.title}
          {kanbanDrag.hoverStatus && (
            <span style={{ marginLeft: 8, color: "var(--c-primary)" }}>
              → {kanbanDrag.hoverStatus}
            </span>
          )}
        </div>
      )}
    </div>
  );
};
