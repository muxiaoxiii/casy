import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Kanban,
  ListTodo,
  Lock,
  Plus,
  Sparkles,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { AiPreviewFillCard } from "../../components/AiPreviewFillCard";
import {
  CustomSelect,
  DeadlineChip,
  LinearPriorityBars,
  LinearStatusGlyph,
  NodeNatureBadge,
  SegmentedTabs,
} from "../../components/ui/Primitives";
import type { TaskCreatePreset } from "../../components/TaskCreateModal";
import { buildFallbackEventDraftPreview } from "../../lib/aiPreviewFallback";
import {
  COMPANION_HIT_ATTRS,
  formatCompanionSummaryLabel,
  shouldAutoCollapseCompanionPool,
} from "../../lib/companionPool";
import { beginPointerDrag } from "../../lib/dragState";
import { api, localTodayYmd } from "../../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../../lib/keyboard";
import {
  findSiblingMatters,
  formatShortCaseName,
  isNodeClosed,
  isStatutoryLocked,
} from "../../lib/nodeSemantics";
import { useWheelZoom } from "../../lib/useWheelZoom";
import { useViewMemory } from "../../lib/viewMemory";
import type { EventAiDraftPreview, Matter, NodeItem, QuickTodo } from "../../lib/types";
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

export type BoardDensity = "compact" | "standard" | "detailed";

type PromotePatchOrStatus =
  | string
  | { status?: string; dueDate?: string; nodeKind?: string };

interface Props {
  nodes: NodeItem[];
  matters: Matter[];
  matterFilter: string;
  quickTodos?: QuickTodo[];
  onToggleQuickTodo?: (id: number, done: boolean) => Promise<QuickTodo | void> | void;
  onCreateQuickTodo?: (
    title: string,
    matterCode?: string,
    dueDate?: string
  ) => Promise<QuickTodo | void> | void;
  onPromoteTodoToNode?: (
    todo: QuickTodo,
    targetStatusOrPatch?: PromotePatchOrStatus
  ) => Promise<NodeItem | void> | void;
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

const BOARD_DENSITY_LEVELS: readonly BoardDensity[] = ["compact", "standard", "detailed"];

const COLUMNS = [
  { id: "todo", title: "未开始", targetStatus: "未开始", accent: "var(--c-text-secondary)", match: (n: NodeItem) => n.status === "未开始" },
  { id: "in_progress", title: "进行中 / 待召开", targetStatus: "进行中", accent: "var(--c-primary)", match: (n: NodeItem) => n.status === "进行中" || n.status === "待召开" },
  { id: "client", title: "待客户确认 / 待核验", targetStatus: "待客户确认", accent: "var(--c-warning)", match: (n: NodeItem) => n.status === "待客户确认" || n.status === "待核验" },
  { id: "waiting", title: "待官方排期通知", targetStatus: "待通知", accent: "var(--c-waiting)", match: (n: NodeItem) => n.status === "待通知" },
  { id: "done", title: "已完成", targetStatus: "已完成", accent: "var(--c-success)", match: (n: NodeItem) => isNodeClosed(n.status) },
] as const;

const PROMOTE_STATUS_OPTIONS = [
  { value: "未开始", label: "未开始" },
  { value: "进行中", label: "进行中" },
  { value: "待客户确认", label: "待客户确认" },
  { value: "待通知", label: "待通知" },
];

export const ScheduleBoard: React.FC<Props> = ({
  nodes,
  matters,
  matterFilter,
  quickTodos,
  onToggleQuickTodo,
  onCreateQuickTodo,
  onPromoteTodoToNode,
  onUpdateNodeOptimistic,
  onCompleteNode,
  onInspectNode,
  onOpenTaskCreate,
  onMutated,
  onTriggerSeal,
}) => {
  const boardContainerRef = useRef<HTMLDivElement | null>(null);

  const [boardDensity, setBoardDensity] = useViewMemory<BoardDensity>(
    "schedule.boardDensity",
    "standard"
  );
  const [boardSwimlane, setBoardSwimlane] = useViewMemory<"none" | "matter" | "client">(
    "schedule.boardSwimlane",
    "none"
  );

  useWheelZoom<BoardDensity>({
    containerRef: boardContainerRef,
    levels: BOARD_DENSITY_LEVELS,
    current: boardDensity,
    onChange: setBoardDensity,
  });

  const [focusedMatterCode, setFocusedMatterCode] = useState<string | null>(null);
  const [focusedColumnId, setFocusedColumnId] = useState<string | null>(null);
  const [manualTodoPoolOpen, setManualTodoPoolOpen] = useState<boolean | null>(null);
  const [showDoneTodos, setShowDoneTodos] = useState(false);

  const [fallbackTodos, setFallbackTodos] = useState<QuickTodo[]>([]);
  useEffect(() => {
    if (quickTodos !== undefined) return;
    let active = true;
    api
      .quickTodoList(true)
      .then((res) => {
        if (active) setFallbackTodos(res);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [quickTodos]);

  const resolvedTodos = quickTodos ?? fallbackTodos;

  const [kanbanDrag, setKanbanDrag] = useState<{
    nodeCode: string;
    title: string;
    x: number;
    y: number;
    hoverStatus: string | null;
  } | null>(null);

  const [todoDrag, setTodoDrag] = useState<{
    todo: QuickTodo;
    x: number;
    y: number;
    hoverStatus: string | null;
  } | null>(null);

  const [boardQuickAdd, setBoardQuickAdd] = useState<Record<string, string>>({});
  const [boardQuickAddSiblings, setBoardQuickAddSiblings] = useState<Record<string, boolean>>({});

  // Short input -> AI Preview-then-Fill state
  const [quickPhrase, setQuickPhrase] = useState("");
  const [quickMatterCode, setQuickMatterCode] = useState("");
  const [aiPreview, setAiPreview] = useState<EventAiDraftPreview | null>(null);
  const [aiLoading, setAiLoading] = useState(false);
  const [aiSaving, setAiSaving] = useState(false);
  const [aiTargetKind, setAiTargetKind] = useState<"todo" | "node">("todo");
  const [aiTargetStatus, setAiTargetStatus] = useState<string>("未开始");

  // Single-column focus panel state
  const [colFocusSearch, setColFocusSearch] = useState("");
  const [colFocusQuickTitle, setColFocusQuickTitle] = useState("");
  const [colFollowupDrafts, setColFollowupDrafts] = useState<Record<string, string>>({});

  useOverlayEscape(Boolean(focusedColumnId), () => setFocusedColumnId(null));
  useOverlayEscape(Boolean(aiPreview), () => setAiPreview(null));

  const matterByCode = useMemo(() => new Map(matters.map((m) => [m.matterCode, m])), [matters]);

  const activeDefaultMatter = useMemo(() => {
    if (quickMatterCode && matterByCode.has(quickMatterCode)) return quickMatterCode;
    if (focusedMatterCode && matterByCode.has(focusedMatterCode)) return focusedMatterCode;
    if (matterFilter !== "全部" && matterByCode.has(matterFilter)) return matterFilter;
    return matters[0]?.matterCode || "";
  }, [quickMatterCode, focusedMatterCode, matterFilter, matters, matterByCode]);

  const displayNodes = useMemo(() => {
    if (!focusedMatterCode) return nodes;
    return nodes.filter((n) => n.matterCode === focusedMatterCode);
  }, [nodes, focusedMatterCode]);

  const displayTodos = useMemo(() => {
    const base = focusedMatterCode
      ? resolvedTodos.filter((t) => !t.matterCode || t.matterCode === focusedMatterCode)
      : resolvedTodos;
    return base;
  }, [resolvedTodos, focusedMatterCode]);

  const openTodos = useMemo(() => displayTodos.filter((t) => !t.done), [displayTodos]);
  const doneTodos = useMemo(() => displayTodos.filter((t) => t.done), [displayTodos]);

  const todoPoolCollapsed = shouldAutoCollapseCompanionPool(nodes.length, manualTodoPoolOpen);

  const swimlanes = useMemo(() => {
    if (boardSwimlane === "none") return [{ key: "all", label: "全部工作流", items: displayNodes }];
    const map = new Map<string, NodeItem[]>();
    for (const n of displayNodes) {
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
  }, [displayNodes, boardSwimlane, matterByCode]);

  const handleToggleTodo = async (id: number, done: boolean) => {
    try {
      if (onToggleQuickTodo) {
        await onToggleQuickTodo(id, done);
      } else {
        const updated = await api.quickTodoToggle(id, done);
        setFallbackTodos((prev) => prev.map((t) => (t.id === id ? updated : t)));
        onMutated();
      }
    } catch (err) {
      onTriggerSeal("更新待办状态失败", String(err), "oxblood");
    }
  };

  const handleCreateTodo = async (title: string, matterCode?: string, dueDate?: string) => {
    const clean = title.trim();
    if (!clean) return;
    if (onCreateQuickTodo) {
      await onCreateQuickTodo(clean, matterCode, dueDate);
    } else {
      const created = await api.quickTodoCreate(clean, matterCode, dueDate);
      setFallbackTodos((prev) => [created, ...prev]);
      onMutated();
    }
  };

  const handlePromoteTodo = async (todo: QuickTodo, targetStatus = "未开始") => {
    const seededTodo =
      todo.matterCode?.trim() || !focusedMatterCode
        ? todo
        : { ...todo, matterCode: focusedMatterCode };

    if (onPromoteTodoToNode) {
      try {
        await onPromoteTodoToNode(seededTodo, { status: targetStatus });
      } catch (err) {
        onTriggerSeal("转为正式节点失败", String(err), "oxblood");
      }
      return;
    }

    const mc =
      seededTodo.matterCode?.trim() ||
      (matterFilter !== "全部" ? matterFilter : matters[0]?.matterCode || "");
    if (!mc) {
      onTriggerSeal("请先选择所属案件", "待办转为正式节点需要关联案件", "oxblood");
      return;
    }
    try {
      const created = await api.createNode({
        matterCode: mc,
        title: seededTodo.title,
        nodeKind: "内部任务",
        dateCertainty: seededTodo.dueDate ? "内部目标" : "预计窗口",
        dueDate: seededTodo.dueDate || undefined,
        status: targetStatus,
        sourceRef: `轻量待办 #${seededTodo.id}`,
      });
      await handleToggleTodo(seededTodo.id, true);
      onMutated();
      onTriggerSeal("待办已转为正式节点", `${created.nodeCode} · ${created.title}`, "gold");
    } catch (err) {
      onTriggerSeal("转为正式节点失败", String(err), "oxblood");
    }
  };

  const handleRunAiPreview = async () => {
    const raw = quickPhrase.trim();
    if (!raw || aiLoading) return;
    const mc = activeDefaultMatter;
    setAiLoading(true);
    try {
      const preview = await api.enrichEventDraftAi({
        matterCode: mc,
        rawText: raw,
        eventDate: localTodayYmd(),
      });
      setAiPreview(preview);
      setAiTargetKind(preview.suggestedNodeTitle ? "node" : "todo");
    } catch {
      const fallback = buildFallbackEventDraftPreview({
        matterCode: mc,
        rawText: raw,
        eventDate: localTodayYmd(),
        matterTitle: matterByCode.get(mc)?.title,
      });
      setAiPreview(fallback);
      setAiTargetKind(fallback.suggestedNodeTitle ? "node" : "todo");
    } finally {
      setAiLoading(false);
    }
  };

  const handleAdoptAiPreview = async () => {
    if (!aiPreview || aiSaving) return;
    const mc = aiPreview.matterCode?.trim() || activeDefaultMatter;
    const resolvedTitle =
      (aiTargetKind === "node"
        ? aiPreview.suggestedNodeTitle || aiPreview.title
        : aiPreview.suggestedTodoTitle || aiPreview.title
      ).trim() || quickPhrase.trim();

    if (!resolvedTitle) return;

    setAiSaving(true);
    try {
      if (aiTargetKind === "todo") {
        await handleCreateTodo(resolvedTitle, mc, aiPreview.suggestedDueDate || "");
        onTriggerSeal("已存为轻量待办", `${mc ? `${mc} · ` : ""}${resolvedTitle}`, "gold");
      } else {
        if (!mc) {
          onTriggerSeal("请先选择所属案件", "正式排期节点需要关联案件", "oxblood");
          setAiSaving(false);
          return;
        }
        await api.createNode({
          matterCode: mc,
          title: resolvedTitle,
          nodeKind: aiPreview.category === "送达/官文" ? "法定期限" : "内部任务",
          dateCertainty: aiPreview.suggestedDueDate ? "内部目标" : "预计窗口",
          dueDate: aiPreview.suggestedDueDate || undefined,
          status: aiTargetStatus,
          progressNote: aiPreview.detail || undefined,
        });
        onMutated();
        onTriggerSeal("已建为正式排期节点", `${mc} · ${resolvedTitle}`, "gold");
      }
      setQuickPhrase("");
      setAiPreview(null);
    } catch (err) {
      onTriggerSeal("保存失败", String(err), "oxblood");
    } finally {
      setAiSaving(false);
    }
  };

  const focusedColumn = useMemo(
    () => COLUMNS.find((c) => c.id === focusedColumnId) ?? null,
    [focusedColumnId]
  );

  const focusedColumnNodes = useMemo(() => {
    if (!focusedColumn) return [];
    const list = displayNodes.filter(focusedColumn.match);
    const q = colFocusSearch.trim().toLowerCase();
    if (!q) return list;
    return list.filter((n) => {
      const m = matterByCode.get(n.matterCode);
      const hay = `${n.nodeCode} ${n.matterCode} ${m?.title ?? ""} ${n.title} ${n.nextAction} ${n.progressNote} ${n.assignee}`.toLowerCase();
      return hay.includes(q);
    });
  }, [focusedColumn, displayNodes, colFocusSearch, matterByCode]);

  const stepDensity = (dir: "in" | "out") => {
    const idx = BOARD_DENSITY_LEVELS.indexOf(boardDensity);
    const nextIdx =
      dir === "in"
        ? Math.min(BOARD_DENSITY_LEVELS.length - 1, idx + 1)
        : Math.max(0, idx - 1);
    setBoardDensity(BOARD_DENSITY_LEVELS[nextIdx]);
  };

  const focusedMatterObj = focusedMatterCode ? matterByCode.get(focusedMatterCode) : undefined;

  return (
    <div
      ref={boardContainerRef}
      onContextMenu={(e) => {
        if ((e.target as HTMLElement).closest("input, textarea")) return;
        e.preventDefault();
        if (focusedMatterCode) {
          setFocusedMatterCode(null);
        }
      }}
      style={{ display: "flex", flexDirection: "column", gap: 10 }}
    >
      {/* Top Toolbar: Swimlanes + Density Zoom + Focus Indicator */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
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

          {focusedMatterCode && (
            <button
              type="button"
              className="filter-token-chip"
              onClick={() => setFocusedMatterCode(null)}
              title="点击或右键空白处复原全部看板"
              style={{ cursor: "pointer" }}
            >
              <span>
                聚焦案件：{focusedMatterObj ? formatShortCaseName(focusedMatterObj) : focusedMatterCode}
              </span>
              <X size={11} />
            </button>
          )}
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <div style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
            <button
              type="button"
              className="cal-scale-btn"
              title="缩小密度（紧凑）"
              disabled={boardDensity === "compact"}
              onClick={() => stepDensity("out")}
            >
              <ZoomOut size={12} />
            </button>
            <SegmentedTabs
              value={boardDensity}
              onChange={setBoardDensity}
              items={[
                { id: "compact", label: "紧凑" },
                { id: "standard", label: "标准" },
                { id: "detailed", label: "详尽" },
              ]}
            />
            <button
              type="button"
              className="cal-scale-btn"
              title="放大密度（详尽）"
              disabled={boardDensity === "detailed"}
              onClick={() => stepDensity("in")}
            >
              <ZoomIn size={12} />
            </button>
          </div>
          <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
            拖拽卡片调整状态 · 轻点查看详情
          </span>
        </div>
      </div>

      {/* Quick Phrase Input -> AI Preview-then-Fill Bar */}
      <div
        className="ui-panel-subtle"
        style={{
          padding: "7px 10px",
          display: "flex",
          flexDirection: "column",
          gap: 8,
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
          <div style={{ minWidth: 168, maxWidth: 240 }}>
            <CustomSelect
              compact
              width="100%"
              value={activeDefaultMatter}
              onChange={setQuickMatterCode}
              placeholder="关联案件"
              options={matters.map((m) => ({
                value: m.matterCode,
                label: formatShortCaseName(m),
                sublabel: m.matterCode,
              }))}
            />
          </div>
          <input
            className="input-token"
            style={{ flex: "1 1 240px", fontSize: 12, padding: "5px 9px" }}
            placeholder="简短记录待办或排期事项，回车快速记入或点击 AI 预览拆解…"
            value={quickPhrase}
            onChange={(e) => setQuickPhrase(e.target.value)}
            onKeyDown={async (e) => {
              if (isImeComposing(e)) return;
              if (e.key === "Enter" && quickPhrase.trim()) {
                e.preventDefault();
                await handleRunAiPreview();
              }
            }}
          />
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "5px 10px" }}
            disabled={!quickPhrase.trim() || aiLoading}
            onClick={() => void handleRunAiPreview()}
          >
            <Sparkles size={12} /> {aiLoading ? "拆解中…" : "AI 预览拆解"}
          </button>
          <button
            type="button"
            className="btn-ghost"
            style={{ fontSize: 11.5, padding: "5px 8px" }}
            disabled={!quickPhrase.trim()}
            onClick={() => {
              void (async () => {
                try {
                  await handleCreateTodo(quickPhrase, activeDefaultMatter);
                  setQuickPhrase("");
                  setManualTodoPoolOpen(true);
                  onTriggerSeal("已记入轻量待办", quickPhrase.trim(), "gold");
                } catch (err) {
                  onTriggerSeal("记入待办失败", String(err), "oxblood");
                }
              })();
            }}
          >
            <Plus size={12} /> 记为待办
          </button>
        </div>

        {aiPreview && (
          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-text-secondary)" }}>
                保存类型：
              </span>
              <SegmentedTabs
                value={aiTargetKind}
                onChange={setAiTargetKind}
                items={[
                  { id: "todo", label: "轻量待办" },
                  { id: "node", label: "正式排期节点" },
                ]}
              />
              {aiTargetKind === "node" && (
                <div style={{ width: 140 }}>
                  <CustomSelect
                    compact
                    width="100%"
                    value={aiTargetStatus}
                    onChange={setAiTargetStatus}
                    options={PROMOTE_STATUS_OPTIONS}
                  />
                </div>
              )}
            </div>
            <AiPreviewFillCard
              title="事项拆解预览"
              aiUsed={aiPreview.aiUsed}
              chips={[
                { label: aiPreview.category, tone: "accent" },
                ...(aiPreview.suggestedDueDate
                  ? [{ label: `建议日期 ${aiPreview.suggestedDueDate}`, tone: "warning" as const }]
                  : []),
              ]}
              beforeText={quickPhrase}
              afterText={
                aiTargetKind === "node"
                  ? aiPreview.suggestedNodeTitle || aiPreview.title
                  : aiPreview.suggestedTodoTitle || aiPreview.title
              }
              beforeLabel="原始输入"
              afterLabel={aiTargetKind === "node" ? "建议节点标题" : "建议待办标题"}
              fields={[
                {
                  label: "所属案件",
                  value: aiPreview.matterCode
                    ? `${aiPreview.matterCode}${aiPreview.matterTitle ? ` · ${aiPreview.matterTitle}` : ""}`
                    : "未关联案件",
                },
                { label: "补充说明", value: aiPreview.detail || "—" },
              ]}
              adoptLabel={aiSaving ? "保存中…" : aiTargetKind === "todo" ? "确认存为待办" : "确认建为节点"}
              loading={aiLoading || aiSaving}
              onAdopt={() => void handleAdoptAiPreview()}
              onRegenerate={() => void handleRunAiPreview()}
              onDismiss={() => setAiPreview(null)}
            />
          </div>
        )}
      </div>

      {/* Collapsed QuickTodo Companion Pool Summary Bar (Motif 2) */}
      {todoPoolCollapsed && (
        <div className="companion-pool-tray">
          <button
            type="button"
            className="companion-pool-header"
            onClick={() => setManualTodoPoolOpen(true)}
            title="展开右侧轻量待办池，可拖拽转为正式节点"
          >
            <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
              <ChevronRight size={13} style={{ color: "var(--c-accent)" }} />
              <ListTodo size={13} style={{ color: "var(--c-accent)" }} />
              <span>
                {formatCompanionSummaryLabel(
                  "轻待办池",
                  openTodos.length,
                  true,
                  "有主排期时已自动折叠"
                )}
              </span>
            </span>
            <span className="dl-chip" style={{ fontSize: 10.5 }}>
              展开待办池 ({openTodos.length})
            </span>
          </button>
        </div>
      )}

      {/* Main Board + Auto-Folding Side QuickTodo Companion Pool */}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: todoPoolCollapsed ? "minmax(0, 1fr)" : "minmax(0, 1fr) 268px",
          gap: 10,
          alignItems: "start",
        }}
      >
        <div style={{ display: "flex", flexDirection: "column", gap: 10, minWidth: 0 }}>
          {swimlanes.map((lane) => (
            <div key={lane.key} style={{ display: "flex", flexDirection: "column", gap: 7 }}>
              {boardSwimlane !== "none" && (
                <div style={{ fontSize: 12.5, fontWeight: 700, color: "var(--c-primary)", padding: "2px 4px", borderBottom: "1px solid var(--c-border-light)" }}>
                  {lane.label} ({lane.items.filter((n) => !isNodeClosed(n.status)).length} 未完 / {lane.items.length} 总)
                </div>
              )}
              <div style={{ display: "grid", gridTemplateColumns: "repeat(5, minmax(195px, 1fr))", gap: 10, overflowX: "auto", alignItems: "start" }}>
                {COLUMNS.map((col) => {
                  const allColCards = lane.items.filter(col.match);
                  const { visible: colCards, total, limit, truncated } = sliceBoardColumnCards(
                    allColCards,
                    col.id
                  );
                  const hoveredByNode = kanbanDrag?.hoverStatus === col.targetStatus;
                  const hoveredByTodo = todoDrag?.hoverStatus === col.targetStatus;
                  const hovered = hoveredByNode || hoveredByTodo;
                  const defaultMc =
                    boardSwimlane === "matter"
                      ? lane.key
                      : focusedMatterCode
                      ? focusedMatterCode
                      : matterFilter !== "全部"
                      ? matterFilter
                      : matters[0]?.matterCode || "";
                  const draftVal = boardQuickAdd[`${lane.key}:${col.id}`] || "";

                  return (
                    <div
                      key={col.id}
                      data-kanban-status={col.targetStatus}
                      className={hovered ? "ui-card board-drop-active" : "ui-card"}
                      style={{
                        padding: boardDensity === "compact" ? 7 : 9,
                        background: hovered ? "var(--c-bg-selected)" : "var(--c-bg-subtle)",
                        borderColor: hovered ? "var(--c-primary)" : undefined,
                        boxShadow: hovered ? "0 0 0 1.5px var(--c-primary)" : undefined,
                        minHeight: boardSwimlane === "none" ? 390 : 120,
                        display: "flex",
                        flexDirection: "column",
                        gap: boardDensity === "compact" ? 5 : 7,
                        transition: "background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out)",
                      }}
                    >
                      <div
                        onDoubleClick={() => setFocusedColumnId(col.id)}
                        title="双击展开单列跟进面板"
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          padding: "2px 3px",
                          cursor: "pointer",
                          userSelect: "none",
                        }}
                      >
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

                      <div style={{ display: "flex", flexDirection: "column", gap: boardDensity === "compact" ? 4 : 6 }}>
                        {colCards.map((n) => {
                          const m = matterByCode.get(n.matterCode);
                          const shortCase = m ? formatShortCaseName(m) : n.matterCode;
                          const locked = isStatutoryLocked(n);
                          const isFocusedCase = focusedMatterCode === n.matterCode;
                          return (
                            <div
                              key={n.id}
                              onPointerDown={(ev) => {
                                if (ev.button !== 0) return;
                                if ((ev.target as HTMLElement | null)?.closest?.("button, input, textarea, select, a, [role='combobox']")) return;
                                beginPointerDrag({
                                  startX: ev.clientX,
                                  startY: ev.clientY,
                                  hitAttr: COMPANION_HIT_ATTRS.boardStatus,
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
                                      onCompleteNode(n, "看板拖拽完成");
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
                                padding:
                                  boardDensity === "compact"
                                    ? "5px 7px"
                                    : boardDensity === "detailed"
                                    ? "10px 11px"
                                    : "9px 10px",
                                cursor: "grab",
                                background: "var(--c-bg-elevated)",
                                display: "flex",
                                flexDirection: "column",
                                gap: boardDensity === "compact" ? 3 : 5,
                                opacity: kanbanDrag?.nodeCode === n.nodeCode ? 0.45 : 1,
                                userSelect: "none",
                                WebkitUserSelect: "none",
                              }}
                            >
                              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4 }}>
                                <button
                                  type="button"
                                  onPointerDown={(e) => e.stopPropagation()}
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    setFocusedMatterCode((prev) =>
                                      prev === n.matterCode ? null : n.matterCode
                                    );
                                  }}
                                  title={
                                    isFocusedCase
                                      ? "再次点击或右键空白处复原全部"
                                      : `左键聚焦案件：${shortCase}`
                                  }
                                  style={{
                                    border: "1px solid transparent",
                                    background: isFocusedCase ? "var(--c-primary-light)" : "transparent",
                                    borderColor: isFocusedCase ? "var(--c-primary)" : "transparent",
                                    borderRadius: 5,
                                    padding: isFocusedCase ? "0 5px" : 0,
                                    fontSize: 10.5,
                                    fontWeight: 700,
                                    color: "var(--c-primary)",
                                    overflow: "hidden",
                                    textOverflow: "ellipsis",
                                    whiteSpace: "nowrap",
                                    cursor: "pointer",
                                    maxWidth: "78%",
                                    textAlign: "left",
                                  }}
                                >
                                  {shortCase}
                                </button>
                                <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                                  {locked && (
                                    <span title="法定绝限 / 正式日期" style={{ display: "inline-flex" }}>
                                      <Lock size={10} style={{ color: "var(--c-danger)" }} />
                                    </span>
                                  )}
                                  <LinearPriorityBars node={n} size={11} />
                                </span>
                              </div>

                              <div
                                style={{
                                  fontSize: boardDensity === "compact" ? 12 : 12.5,
                                  fontWeight: 600,
                                  color: "var(--c-text-heading)",
                                  lineHeight: boardDensity === "compact" ? 1.28 : 1.38,
                                  overflow: boardDensity === "compact" ? "hidden" : undefined,
                                  textOverflow: boardDensity === "compact" ? "ellipsis" : undefined,
                                  whiteSpace: boardDensity === "compact" ? "nowrap" : undefined,
                                }}
                                title={n.title}
                              >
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
                                {boardDensity !== "compact" && <NodeNatureBadge node={n} />}
                              </div>

                              {boardDensity === "detailed" && (
                                <div
                                  style={{
                                    marginTop: 2,
                                    paddingTop: 5,
                                    borderTop: "1px dashed var(--c-border-light)",
                                    display: "flex",
                                    flexDirection: "column",
                                    gap: 4,
                                  }}
                                >
                                  {(n.nextAction || n.progressNote || n.sourceRef) && (
                                    <div
                                      style={{
                                        fontSize: 11,
                                        color: "var(--c-text-secondary)",
                                        lineHeight: 1.4,
                                        display: "-webkit-box",
                                        WebkitLineClamp: 2,
                                        WebkitBoxOrient: "vertical",
                                        overflow: "hidden",
                                      }}
                                    >
                                      {n.nextAction || n.progressNote || n.sourceRef}
                                    </div>
                                  )}
                                  <div style={{ display: "flex", alignItems: "center", gap: 4, flexWrap: "wrap" }}>
                                    {n.assignee && (
                                      <span className="dl-chip" style={{ fontSize: 10 }}>
                                        承办：{n.assignee}
                                      </span>
                                    )}
                                    <span className="dl-chip" style={{ fontSize: 10 }}>
                                      {n.dateCertainty || "待定"}
                                    </span>
                                    {n.dueDate && (
                                      <span className="dl-chip font-mono-code" style={{ fontSize: 10 }}>
                                        {n.dueDate}
                                      </span>
                                    )}
                                  </div>
                                  <div
                                    style={{
                                      display: "flex",
                                      justifyContent: "flex-end",
                                      alignItems: "center",
                                      gap: 4,
                                    }}
                                  >
                                    {!isNodeClosed(n.status) && (
                                      <button
                                        type="button"
                                        className="btn-ghost"
                                        style={{ fontSize: 10.5, padding: "2px 6px", color: "var(--c-success)" }}
                                        onPointerDown={(e) => e.stopPropagation()}
                                        onClick={(e) => {
                                          e.stopPropagation();
                                          onCompleteNode(n, "看板详尽卡完成");
                                        }}
                                      >
                                        <Check size={11} /> 完成
                                      </button>
                                    )}
                                    <button
                                      type="button"
                                      className="btn-ghost"
                                      style={{ fontSize: 10.5, padding: "2px 6px" }}
                                      onPointerDown={(e) => e.stopPropagation()}
                                      onClick={(e) => {
                                        e.stopPropagation();
                                        onInspectNode(n.nodeCode);
                                      }}
                                    >
                                      详情
                                    </button>
                                  </div>
                                </div>
                              )}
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

                      {(col.id === "todo" || col.id === "in_progress") && defaultMc && (() => {
                        const key = `${lane.key}:${col.id}`;
                        const laneSibs = findSiblingMatters(matterByCode.get(defaultMc), matters);
                        const withSibs = Boolean(boardQuickAddSiblings[key]) && laneSibs.length > 0;
                        const targetMcs = withSibs
                          ? [defaultMc, ...laneSibs.map((s) => s.matterCode)]
                          : [defaultMc];
                        return (
                          <div style={{ marginTop: "auto", display: "flex", flexDirection: "column", gap: 4 }}>
                            {laneSibs.length > 0 && (
                              <button
                                type="button"
                                className={withSibs ? "pill-btn is-active" : "pill-btn"}
                                style={{ fontSize: 10, padding: "1px 6px", alignSelf: "flex-start" }}
                                onClick={() =>
                                  setBoardQuickAddSiblings((p) => ({ ...p, [key]: !p[key] }))
                                }
                                title={`点击同步创建到并行案：${[defaultMc, ...laneSibs.map((s) => s.matterCode)].join(" / ")}`}
                              >
                                {withSibs
                                  ? `✓ 并选 ${targetMcs.join("+")}`
                                  : `+ 并选 ${laneSibs.map((s) => s.matterCode).join("/")}`}
                              </button>
                            )}
                            <input
                              className="input-token"
                              style={{ fontSize: 11, padding: "4px 7px" }}
                              placeholder={`+ 回车快速记入 ${targetMcs.join("/")}…`}
                              value={draftVal}
                              onChange={(e) => setBoardQuickAdd((p) => ({ ...p, [key]: e.target.value }))}
                              onKeyDown={async (e) => {
                                if (isImeComposing(e)) return;
                                if (e.key === "Enter" && draftVal.trim()) {
                                  e.preventDefault();
                                  const quickTitle = draftVal.trim();
                                  try {
                                    if (targetMcs.length > 1) {
                                      await api.createNodesBatch({
                                        matterCodes: targetMcs,
                                        template: {
                                          matterCode: defaultMc,
                                          title: quickTitle,
                                          status: col.targetStatus,
                                          dateCertainty: "内部目标",
                                        },
                                      });
                                    } else {
                                      await api.createNode({
                                        matterCode: defaultMc,
                                        title: quickTitle,
                                        status: col.targetStatus,
                                        dateCertainty: "内部目标",
                                      });
                                    }
                                    setBoardQuickAdd((p) => ({ ...p, [key]: "" }));
                                    onMutated();
                                    onTriggerSeal(
                                      targetMcs.length > 1 ? `已同步记入 ${targetMcs.length} 宗排期` : "已快速记入排期",
                                      `${targetMcs.join(" / ")} · ${quickTitle}`,
                                      "gold"
                                    );
                                  } catch (err) {
                                    onTriggerSeal("快速记入失败", String(err), "oxblood");
                                  }
                                }
                              }}
                            />
                          </div>
                        );
                      })()}
                    </div>
                  );
                })}
              </div>
            </div>
          ))}
        </div>

        {/* Expanded Side QuickTodo Companion Pool */}
        {!todoPoolCollapsed && (
          <aside className="companion-pool-tray" style={{ minHeight: 390 }}>
            <button
              type="button"
              className="companion-pool-header"
              onClick={() => setManualTodoPoolOpen(false)}
              title="折叠待办池"
              style={{ borderBottom: "1px solid var(--c-border-light)" }}
            >
              <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                <ChevronDown size={13} style={{ color: "var(--c-accent)" }} />
                <ListTodo size={13} style={{ color: "var(--c-accent)" }} />
                <span>轻待办池 ({openTodos.length})</span>
              </span>
              <span style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>收起</span>
            </button>

            <div className="companion-pool-body" style={{ borderTop: 0 }}>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", lineHeight: 1.4 }}>
                拖入左侧任意状态列或点击「转为节点」，即可升格为正式排期。
              </div>

              {openTodos.length === 0 ? (
                <div
                  style={{
                    padding: "16px 8px",
                    textAlign: "center",
                    fontSize: 11.5,
                    color: "var(--c-text-secondary)",
                    border: "1px dashed var(--c-border)",
                    borderRadius: 7,
                  }}
                >
                  暂无待处理轻量待办
                </div>
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: 6, maxHeight: "52vh", overflowY: "auto" }}>
                  {openTodos.map((todo) => {
                    const m = todo.matterCode ? matterByCode.get(todo.matterCode) : undefined;
                    return (
                      <div
                        key={todo.id}
                        onPointerDown={(ev) => {
                          if (ev.button !== 0) return;
                          if ((ev.target as HTMLElement | null)?.closest?.("button, input, textarea, select, a, [role='combobox']")) return;
                          beginPointerDrag({
                            startX: ev.clientX,
                            startY: ev.clientY,
                            hitAttr: COMPANION_HIT_ATTRS.boardStatus,
                            onMove: (x, y, hoverTarget) => {
                              setTodoDrag({
                                todo,
                                x,
                                y,
                                hoverStatus: hoverTarget,
                              });
                            },
                            onCancel: () => setTodoDrag(null),
                            onDrop: async (targetStatus) => {
                              setTodoDrag(null);
                              if (!targetStatus) return;
                              await handlePromoteTodo(todo, targetStatus);
                            },
                          });
                        }}
                        style={{
                          padding: "7px 8px",
                          borderRadius: 8,
                          border: "1px dashed color-mix(in srgb, var(--c-accent) 45%, var(--c-border))",
                          background: "color-mix(in srgb, var(--c-accent) 7%, var(--c-bg-card))",
                          display: "flex",
                          flexDirection: "column",
                          gap: 5,
                          cursor: "grab",
                          userSelect: "none",
                          WebkitUserSelect: "none",
                          opacity: todoDrag?.todo.id === todo.id ? 0.45 : 1,
                        }}
                      >
                        <div style={{ display: "flex", alignItems: "flex-start", gap: 6 }}>
                          <input
                            type="checkbox"
                            checked={todo.done}
                            onPointerDown={(e) => e.stopPropagation()}
                            onChange={(e) => {
                              e.stopPropagation();
                              void handleToggleTodo(todo.id, e.target.checked);
                            }}
                            style={{ marginTop: 2 }}
                          />
                          <div style={{ flex: 1, minWidth: 0 }}>
                            <div style={{ fontSize: 12, fontWeight: 600, color: "var(--c-text-heading)", lineHeight: 1.35 }}>
                              {todo.title}
                            </div>
                          </div>
                        </div>
                        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 4, flexWrap: "wrap" }}>
                          <div style={{ display: "inline-flex", alignItems: "center", gap: 4, flexWrap: "wrap" }}>
                            <span
                              className="dl-chip"
                              style={{
                                fontSize: 10,
                                borderStyle: "dashed",
                                color: "var(--c-accent)",
                                borderColor: "color-mix(in srgb, var(--c-accent) 40%, var(--c-border))",
                              }}
                            >
                              待办
                            </span>
                            {todo.matterCode && (
                              <span style={{ fontSize: 10.5, fontWeight: 600, color: "var(--c-primary)" }}>
                                {m ? formatShortCaseName(m) : todo.matterCode}
                              </span>
                            )}
                            {todo.dueDate && (
                              <span className="font-mono-code" style={{ fontSize: 10, color: "var(--c-text-secondary)" }}>
                                {todo.dueDate.slice(5)}
                              </span>
                            )}
                          </div>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ fontSize: 10.5, padding: "1px 6px", color: "var(--c-primary)", fontWeight: 600 }}
                            onPointerDown={(e) => e.stopPropagation()}
                            onClick={(e) => {
                              e.stopPropagation();
                              void handlePromoteTodo(todo, "未开始");
                            }}
                          >
                            转为节点
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}

              {doneTodos.length > 0 && (
                <div style={{ borderTop: "1px solid var(--c-border-light)", paddingTop: 6 }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11, padding: "2px 4px", width: "100%", justifyContent: "space-between" }}
                    onClick={() => setShowDoneTodos((v) => !v)}
                  >
                    <span>已勾选待办 ({doneTodos.length})</span>
                    <span>{showDoneTodos ? "收起" : "查看"}</span>
                  </button>
                  {showDoneTodos && (
                    <div style={{ display: "flex", flexDirection: "column", gap: 4, marginTop: 4, maxHeight: 150, overflowY: "auto" }}>
                      {doneTodos.slice(0, 12).map((todo) => (
                        <div
                          key={todo.id}
                          style={{
                            display: "flex",
                            alignItems: "center",
                            gap: 6,
                            fontSize: 11,
                            color: "var(--c-text-secondary)",
                            padding: "3px 4px",
                          }}
                        >
                          <input
                            type="checkbox"
                            checked={todo.done}
                            onChange={(e) => void handleToggleTodo(todo.id, e.target.checked)}
                          />
                          <span style={{ textDecoration: "line-through", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                            {todo.title}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </div>
          </aside>
        )}
      </div>

      {/* Node Drag Ghost */}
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

      {/* QuickTodo Drag-to-Promote Ghost */}
      {todoDrag && (
        <div
          style={{
            position: "fixed",
            left: todoDrag.x + 12,
            top: todoDrag.y + 12,
            zIndex: 145,
            pointerEvents: "none",
            padding: "7px 12px",
            borderRadius: 9,
            background: "var(--c-bg-elevated)",
            border: "1.5px dashed var(--c-accent)",
            boxShadow: "var(--c-shadow-pop)",
            fontSize: 12,
            fontWeight: 700,
            maxWidth: 280,
          }}
        >
          <span>待办：{todoDrag.todo.title}</span>
          {todoDrag.hoverStatus ? (
            <span style={{ marginLeft: 8, color: "var(--c-primary)" }}>
              → 转为「{todoDrag.hoverStatus}」节点
            </span>
          ) : (
            <span style={{ marginLeft: 8, color: "var(--c-text-secondary)", fontWeight: 500 }}>
              拖入状态列转为节点
            </span>
          )}
        </div>
      )}

      {/* Single-Column Focus Follow-up Panel (Double-click column header) */}
      {focusedColumn && (
        <div
          className="casy-backdrop"
          onClick={() => setFocusedColumnId(null)}
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 98,
            background: "var(--c-overlay)",
            display: "flex",
            justifyContent: "flex-end",
          }}
        >
          <div
            className="ui-card casy-drawer-panel"
            onClick={(e) => e.stopPropagation()}
            style={{
              width: "min(560px, 94vw)",
              height: "100%",
              borderRadius: "12px 0 0 12px",
              display: "flex",
              flexDirection: "column",
              overflow: "hidden",
            }}
          >
            <div
              style={{
                padding: "13px 16px",
                borderBottom: "1px solid var(--c-border-light)",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 8,
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                <LinearStatusGlyph status={focusedColumn.targetStatus} size={15} />
                <strong style={{ fontSize: 14.5, color: "var(--c-text-heading)" }}>
                  {focusedColumn.title} · 单列跟进
                </strong>
                <span className="dl-chip">{focusedColumnNodes.length} 项</span>
              </div>
              <button
                type="button"
                className="btn-ghost"
                onClick={() => setFocusedColumnId(null)}
                title="关闭 (Esc)"
              >
                <X size={15} />
              </button>
            </div>

            <div
              style={{
                padding: "10px 16px",
                borderBottom: "1px solid var(--c-border-light)",
                display: "flex",
                flexDirection: "column",
                gap: 8,
                background: "var(--c-bg-subtle)",
              }}
            >
              <input
                className="input-token"
                style={{ fontSize: 12, padding: "6px 9px" }}
                placeholder="筛选本列事项、案件或承办人…"
                value={colFocusSearch}
                onChange={(e) => setColFocusSearch(e.target.value)}
                onKeyDown={(e) => {
                  if (isImeComposing(e)) return;
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    setFocusedColumnId(null);
                  }
                }}
              />
              {focusedColumn.id !== "done" && activeDefaultMatter && (
                <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                  <input
                    className="input-token"
                    style={{ flex: 1, fontSize: 12, padding: "5px 9px" }}
                    placeholder={`+ 在「${focusedColumn.targetStatus}」新建 ${activeDefaultMatter} 节点…`}
                    value={colFocusQuickTitle}
                    onChange={(e) => setColFocusQuickTitle(e.target.value)}
                    onKeyDown={async (e) => {
                      if (isImeComposing(e)) return;
                      if (e.key === "Enter" && colFocusQuickTitle.trim()) {
                        e.preventDefault();
                        const title = colFocusQuickTitle.trim();
                        try {
                          await api.createNode({
                            matterCode: activeDefaultMatter,
                            title,
                            status: focusedColumn.targetStatus,
                            dateCertainty: "内部目标",
                          });
                          setColFocusQuickTitle("");
                          onMutated();
                          onTriggerSeal(`已新增到「${focusedColumn.targetStatus}」`, title, "gold");
                        } catch (err) {
                          onTriggerSeal("新增失败", String(err), "oxblood");
                        }
                      }
                    }}
                  />
                </div>
              )}
            </div>

            <div style={{ flex: 1, overflowY: "auto", padding: "12px 16px", display: "flex", flexDirection: "column", gap: 8 }}>
              {focusedColumnNodes.length === 0 ? (
                <div style={{ padding: "32px 16px", textAlign: "center", fontSize: 12.5, color: "var(--c-text-secondary)" }}>
                  本列暂无匹配排期节点
                </div>
              ) : (
                focusedColumnNodes.map((n) => {
                  const m = matterByCode.get(n.matterCode);
                  const shortCase = m ? formatShortCaseName(m) : n.matterCode;
                  const draftNote = colFollowupDrafts[n.nodeCode] ?? n.nextAction ?? "";
                  return (
                    <div
                      key={n.id}
                      className="ui-card"
                      style={{
                        padding: "10px 12px",
                        display: "flex",
                        flexDirection: "column",
                        gap: 7,
                        background: "var(--c-bg-elevated)",
                      }}
                    >
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: "1px 4px", fontSize: 11, fontWeight: 700, color: "var(--c-primary)" }}
                          onClick={() => {
                            setFocusedMatterCode(n.matterCode);
                            setFocusedColumnId(null);
                          }}
                        >
                          {shortCase}
                        </button>
                        <div style={{ display: "flex", alignItems: "center", gap: 5 }}>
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

                      <div style={{ fontSize: 13, fontWeight: 600, color: "var(--c-text-heading)" }}>
                        {n.title}
                      </div>

                      <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                        <div style={{ width: 136 }}>
                          <CustomSelect
                            compact
                            width="100%"
                            value={n.status}
                            onChange={(nextStatus) => {
                              if (nextStatus === n.status) return;
                              void (async () => {
                                if (nextStatus === "已完成") {
                                  onCompleteNode(n, "单列跟进完成");
                                  return;
                                }
                                try {
                                  await onUpdateNodeOptimistic(n.nodeCode, { status: nextStatus });
                                  onTriggerSeal(`已移至「${nextStatus}」`, n.title, "gold");
                                } catch {
                                  // handled in App.tsx
                                }
                              })();
                            }}
                            options={COLUMNS.map((c) => ({
                              value: c.targetStatus,
                              label: c.targetStatus,
                            }))}
                          />
                        </div>
                        <input
                          className="input-token"
                          style={{ flex: 1, minWidth: 150, fontSize: 11.5, padding: "4px 8px" }}
                          placeholder="记录下一步跟进（回车保存）…"
                          value={draftNote}
                          onChange={(e) =>
                            setColFollowupDrafts((prev) => ({
                              ...prev,
                              [n.nodeCode]: e.target.value,
                            }))
                          }
                          onKeyDown={async (e) => {
                            if (isImeComposing(e)) return;
                            if (e.key === "Enter") {
                              e.preventDefault();
                              try {
                                await onUpdateNodeOptimistic(n.nodeCode, {
                                  nextAction: draftNote.trim(),
                                });
                                onTriggerSeal("已更新跟进记录", n.title, "gold");
                              } catch {
                                // handled in App.tsx
                              }
                            }
                          }}
                        />
                        {!isNodeClosed(n.status) && (
                          <button
                            type="button"
                            className="btn-secondary"
                            style={{ fontSize: 11, padding: "4px 8px" }}
                            onClick={() => onCompleteNode(n, "单列跟进完成")}
                          >
                            <Check size={11} /> 完成
                          </button>
                        )}
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 11, padding: "4px 8px" }}
                          onClick={() => {
                            setFocusedColumnId(null);
                            onInspectNode(n.nodeCode);
                          }}
                        >
                          详情
                        </button>
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
