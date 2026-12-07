import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  CheckCircle2,
  Columns3,
  Edit3,
  FileDown,
  Lock,
  Plus,
  ShieldCheck,
  Trash2,
  Users,
} from "lucide-react";
import {
  CustomSelect,
  DeadlineChip,
  LinearPriorityBars,
  NodeNatureBadge,
} from "../../components/ui/Primitives";
import { api } from "../../lib/ipc";
import { hasOpenOverlay, isImeComposing, useOverlayEscape } from "../../lib/keyboard";
import {
  formatShortCaseName,
  formatSmartNodeDate,
  isNodeClosed,
  isStatutoryLocked,
  isWaitingOfficial,
} from "../../lib/nodeSemantics";
import { groupParallelNodes } from "../../lib/parallelNodes";
import { useViewMemory } from "../../lib/viewMemory";
import type { ContactRecord, Matter, NodeItem } from "../../lib/types";
import type { ReportsOpenPreset } from "../TodayView";
import type { NodeOptimisticPatch } from "./ScheduleBoard";
import { canInlineEditDueDate, isNodeDateProtected } from "./scheduleHelpers";

interface Props {
  nodes: NodeItem[];
  matters: Matter[];
  orderNodes: (list: NodeItem[]) => Array<{ node: NodeItem; depth: number }>;
  onUpdateNodeOptimistic: (nodeCode: string, patch: NodeOptimisticPatch) => Promise<NodeItem | void>;
  onBatchUpdateNodesOptimistic: (
    nodeCodes: string[],
    patch: { status?: string; reviewStatus?: string; dueDate?: string; clientVisible?: boolean }
  ) => Promise<NodeItem[]>;
  onOpenMatter: (matterCode: string) => void;
  onInspectNode: (nodeCode: string) => void;
  onOpenReports?: (preset: ReportsOpenPreset) => void;
  onMutated: () => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
}

const STATUS_OPTIONS = ["未开始", "进行中", "待召开", "待核验", "待通知", "待客户确认", "已完成", "已取消"];
const CERTAINTY_OPTIONS = ["正式日期", "客户约定", "内部目标", "预计窗口", "期限待核", "待通知"];
const REVIEW_OPTIONS = ["✅ 已核对", "🔍 待人工核对", "⚠️ 期限待核", "⚪ 历史留痕"];
const HEALTH_OPTIONS = ["🟢 正常推进", "🟡 需关注或待确认", "🔴 临期或受阻", "⚪ 待通知"];

type SheetMode = "nodes" | "matters" | "contacts";
type ColKey = "nature" | "nextAction" | "date" | "certainty" | "assignee" | "status" | "review";

export const ScheduleLedger: React.FC<Props> = ({
  nodes,
  matters,
  orderNodes,
  onUpdateNodeOptimistic,
  onBatchUpdateNodesOptimistic,
  onOpenMatter,
  onInspectNode,
  onOpenReports,
  onMutated,
  onTriggerSeal,
}) => {
  const [sheet, setSheet] = useViewMemory<SheetMode>("schedule.ledgerSheet", "nodes");
  const [groupByMode, setGroupByMode] = useViewMemory<
    "matter" | "status" | "urgency" | "client" | "none"
  >("schedule.ledgerGroupBy", "matter");
  const [mergeParallel, setMergeParallel] = useViewMemory<boolean>("schedule.ledgerMergeParallel", true);
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>({});
  const [visibleCols, setVisibleCols] = useViewMemory<Record<ColKey, boolean>>("schedule.ledgerCols", {
    nature: true,
    nextAction: true,
    date: true,
    certainty: true,
    assignee: true,
    status: true,
    review: true,
  });
  const [colsOpen, setColsOpen] = useState(false);
  const colsRef = useRef<HTMLDivElement | null>(null);

  const [selectedCodes, setSelectedCodes] = useState<Record<string, boolean>>({});
  const [focusedCode, setFocusedCode] = useState<string | null>(null);
  const rowRefs = useRef<Map<string, HTMLTableRowElement>>(new Map());
  const keyboardNavRef = useRef(false);
  const [editingCell, setEditingCell] = useState<{ code: string; field: "dueDate" | "assignee" | "nextAction" } | null>(null);
  const [editingVal, setEditingVal] = useState("");
  const [statutoryConfirmCode, setStatutoryConfirmCode] = useState<string | null>(null);
  const [confirmDeleteCode, setConfirmDeleteCode] = useState<string | null>(null);
  const [confirmBatchDelete, setConfirmBatchDelete] = useState(false);
  const [confirmDeleteContactId, setConfirmDeleteContactId] = useState<number | null>(null);

  // Contacts Sheet State
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [cName, setCName] = useState("");
  const [cRole, setCRole] = useState("客户对接人");
  const [cOrg, setCOrg] = useState("");
  const [cInfo, setCInfo] = useState("");
  const [cMatterCode, setCMatterCode] = useState("");

  useOverlayEscape(colsOpen, () => setColsOpen(false));

  useEffect(() => {
    if (!colsOpen) return;
    const onDown = (e: MouseEvent) => {
      if (colsRef.current && !colsRef.current.contains(e.target as Node)) setColsOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [colsOpen]);

  useEffect(() => {
    if (sheet === "contacts") {
      api.listContacts().then(setContacts).catch(() => {});
    }
  }, [sheet]);

  const matterByCode = useMemo(() => new Map(matters.map((m) => [m.matterCode, m])), [matters]);

  const groupedLedger = useMemo(() => {
    if (groupByMode === "none") {
      return [{ groupKey: "flat", title: "", subtitle: "", matterCode: "", rows: orderNodes(nodes) }];
    }
    const buckets = new Map<string, NodeItem[]>();
    for (const n of nodes) {
      let k = n.matterCode;
      if (groupByMode === "status") k = n.status || "未开始";
      else if (groupByMode === "client") k = n.clientGroup || "未分类客户";
      else if (groupByMode === "urgency") {
        if (isNodeClosed(n.status)) k = "5 · ✓ 已完成 / 已取消";
        else if (isWaitingOfficial(n)) k = "4 · ⏳ 待官方排期通知";
        else if (n.isOverdue || (n.daysRemaining ?? 99) <= 3) k = "1 · 🔥 P0 逾期或 3 日内紧急";
        else if (n.dateCertainty === "正式日期" || (n.daysRemaining ?? 99) <= 14) k = "2 · 🟠 P1 近 14 日或正式日期";
        else k = "3 · 🔵 P2 常规推进项";
      }
      const arr = buckets.get(k) ?? [];
      arr.push(n);
      buckets.set(k, arr);
    }
    return Array.from(buckets.entries())
      .map(([k, arr]) => {
        if (groupByMode === "matter") {
          const m = matterByCode.get(k);
          return {
            groupKey: k,
            title: m ? formatShortCaseName(m) : k,
            subtitle: m ? `${m.matterCode} · ${m.title}` : "",
            matterCode: k,
            rows: orderNodes(arr),
          };
        }
        return {
          groupKey: k,
          title: k,
          subtitle: "",
          matterCode: "",
          rows: orderNodes(arr),
        };
      })
      .sort((a, b) => a.groupKey.localeCompare(b.groupKey));
  }, [nodes, groupByMode, matterByCode, orderNodes]);

  const flatVisibleNodes = useMemo(
    () =>
      groupedLedger.flatMap((g) => (collapsedGroups[g.groupKey] ? [] : g.rows.map((r) => r.node))),
    [groupedLedger, collapsedGroups]
  );

  // Linear-style single-key keyboard flow (J/K move focus, Enter/Space inspect, X select, S cycle status)
  useEffect(() => {
    if (sheet !== "nodes") return;
    const onKey = (e: KeyboardEvent) => {
      if (isImeComposing(e) || hasOpenOverlay() || editingCell) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const t = e.target as HTMLElement | null;
      if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable)) {
        return;
      }
      if (flatVisibleNodes.length === 0) return;

      const k = e.key.toLowerCase();
      const idx = focusedCode ? flatVisibleNodes.findIndex((x) => x.nodeCode === focusedCode) : -1;

      if (k === "j") {
        e.preventDefault();
        const next = flatVisibleNodes[Math.min(flatVisibleNodes.length - 1, idx + 1)];
        if (next) {
          keyboardNavRef.current = true;
          setFocusedCode(next.nodeCode);
        }
      } else if (k === "k") {
        e.preventDefault();
        const prev = flatVisibleNodes[Math.max(0, idx <= 0 ? 0 : idx - 1)];
        if (prev) {
          keyboardNavRef.current = true;
          setFocusedCode(prev.nodeCode);
        }
      } else if ((e.key === " " || e.key === "Enter") && idx >= 0) {
        e.preventDefault();
        onInspectNode(flatVisibleNodes[idx].nodeCode);
      } else if (k === "x" && idx >= 0) {
        e.preventDefault();
        const code = flatVisibleNodes[idx].nodeCode;
        setSelectedCodes((p) => ({ ...p, [code]: !p[code] }));
      } else if (k === "s" && idx >= 0) {
        e.preventDefault();
        const cur = flatVisibleNodes[idx];
        const cycle = ["未开始", "进行中", "待客户确认", "已完成"];
        const nextStatus = cycle[(cycle.indexOf(cur.status) + 1) % cycle.length];
        void onUpdateNodeOptimistic(cur.nodeCode, { status: nextStatus }).catch(() => {});
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [sheet, flatVisibleNodes, focusedCode, editingCell, onInspectNode, onUpdateNodeOptimistic]);

  useEffect(() => {
    if (!focusedCode || !keyboardNavRef.current) return;
    keyboardNavRef.current = false;
    rowRefs.current.get(focusedCode)?.scrollIntoView({ block: "nearest" });
  }, [focusedCode]);

  const checkedList = useMemo(
    () => nodes.filter((n) => selectedCodes[n.nodeCode]).map((n) => n.nodeCode),
    [nodes, selectedCodes]
  );

  const commitInlineEdit = async (n: NodeItem) => {
    if (!editingCell) return;
    const field = editingCell.field;
    const val = editingVal.trim();
    setEditingCell(null);
    try {
      if (field === "dueDate" && val !== n.dueDate) {
        await onUpdateNodeOptimistic(n.nodeCode, { dueDate: val });
      } else if (field === "assignee" && val !== n.assignee) {
        await onUpdateNodeOptimistic(n.nodeCode, { assignee: val });
      } else if (field === "nextAction" && val !== n.nextAction) {
        await onUpdateNodeOptimistic(n.nodeCode, { nextAction: val });
      }
    } catch {
      // App.tsx already rolled back and showed oxblood seal
    }
  };

  const handleBatchDelete = async () => {
    if (checkedList.length === 0) return;
    try {
      await api.deleteNodes(checkedList);
      setSelectedCodes({});
      setConfirmBatchDelete(false);
      onMutated();
      onTriggerSeal("已批量删除节点", `共删除 ${checkedList.length} 项`, "oxblood");
    } catch (err) {
      onTriggerSeal("批量删除失败", String(err), "oxblood");
    }
  };

  const handleSendCheckedToReports = () => {
    const targetNodes =
      checkedList.length > 0 ? nodes.filter((n) => selectedCodes[n.nodeCode]) : nodes;
    const mcSet = Array.from(new Set(targetNodes.map((n) => n.matterCode)));
    const ncList = targetNodes.map((n) => n.nodeCode);
    onOpenReports?.({
      tab: "pro",
      preselectedMatterCodes: mcSet,
      preselectedNodeCodes: ncList,
    });
  };

  const colCount =
    3 +
    (visibleCols.nature ? 1 : 0) +
    (visibleCols.nextAction ? 1 : 0) +
    (visibleCols.date ? 1 : 0) +
    (visibleCols.certainty ? 1 : 0) +
    (visibleCols.assignee ? 1 : 0) +
    (visibleCols.status ? 1 : 0) +
    (visibleCols.review ? 1 : 0);

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
      {/* Top Sheet Switcher + Group + Column Picker */}
      <div className="ui-card" style={{ padding: "8px 12px", display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
        <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
          <div className="seg-tabs" style={{ padding: 2 }}>
            {(
              [
                { id: "nodes", label: `排期节点 (${nodes.length})` },
                { id: "matters", label: `案件台账 (${matters.length})` },
                { id: "contacts", label: "关系人名录" },
              ] as const
            ).map((s) => (
              <button
                key={s.id}
                type="button"
                className={`seg-tab ${sheet === s.id ? "is-active" : ""}`}
                style={{ fontSize: 11.5, padding: "4px 10px" }}
                onClick={() => setSheet(s.id)}
              >
                {s.label}
              </button>
            ))}
          </div>

          {sheet === "nodes" && (
            <>
              <CustomSelect
                compact
                value={groupByMode}
                onChange={(val) => setGroupByMode(val as typeof groupByMode)}
                options={[
                  { value: "matter", label: "按案件分组" },
                  { value: "status", label: "按状态分组" },
                  { value: "urgency", label: "按紧迫度分组" },
                  { value: "client", label: "按客户群分组" },
                  { value: "none", label: "平铺列表" },
                ]}
              />

              {groupByMode !== "matter" && (
                <button
                  type="button"
                  className={mergeParallel ? "pill-btn is-active" : "pill-btn"}
                  style={{ fontSize: 11, padding: "3px 9px" }}
                  onClick={() => setMergeParallel((v) => !v)}
                  title="将同客户并行案的相同排期节点合并展示为一行"
                >
                  合并并行案
                </button>
              )}

              <div ref={colsRef} style={{ position: "relative" }}>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5, padding: "4px 9px" }}
                  onClick={() => setColsOpen((v) => !v)}
                >
                  <Columns3 size={12} /> 列配置
                </button>
                {colsOpen && (
                  <div
                    className="ui-card casy-popover"
                    data-state="open"
                    style={{
                      position: "absolute",
                      left: 0,
                      top: "calc(100% + 6px)",
                      width: 190,
                      padding: 10,
                      zIndex: 65,
                      boxShadow: "var(--c-shadow-pop)",
                      display: "flex",
                      flexDirection: "column",
                      gap: 5,
                      fontSize: 12,
                    }}
                  >
                    {(
                      [
                        { k: "nature", lbl: "性质与紧迫度" },
                        { k: "nextAction", lbl: "下一步与要点" },
                        { k: "date", lbl: "日期" },
                        { k: "certainty", lbl: "日期确定性" },
                        { k: "assignee", lbl: "承办人" },
                        { k: "status", lbl: "状态" },
                        { k: "review", lbl: "人工核对" },
                      ] as const
                    ).map((c) => (
                      <label key={c.k} style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
                        <input
                          type="checkbox"
                          checked={visibleCols[c.k]}
                          onChange={(e) => setVisibleCols((p) => ({ ...p, [c.k]: e.target.checked }))}
                        />
                        {c.lbl}
                      </label>
                    ))}
                  </div>
                )}
              </div>
            </>
          )}
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
            J/K 移动 · Space 详情 · X 勾选 · S 改状态
          </span>
          {onOpenReports && sheet === "nodes" && (
            <button type="button" className="btn-primary" style={{ fontSize: 11.5, padding: "5px 11px" }} onClick={handleSendCheckedToReports}>
              <FileDown size={12} />
              {checkedList.length > 0 ? `导出已选 ${checkedList.length} 项 →` : `带入当前 ${nodes.length} 项导出 →`}
            </button>
          )}
        </div>
      </div>

      {/* SHEET 1: NODES INLINE EDITABLE BITABLE */}
      {sheet === "nodes" && (
        <div className="ui-card" style={{ overflow: "auto", maxHeight: "62vh" }}>
          <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 12 }}>
            <thead style={{ position: "sticky", top: 0, zIndex: 8, background: "var(--c-bg-subtle)" }}>
              <tr style={{ borderBottom: "1px solid var(--c-border)", textAlign: "left" }}>
                <th style={{ padding: "9px 8px 9px 12px", width: 28 }}>
                  <input
                    type="checkbox"
                    checked={nodes.length > 0 && checkedList.length === nodes.length}
                    onChange={(e) => {
                      if (e.target.checked) {
                        const all: Record<string, boolean> = {};
                        for (const n of nodes) all[n.nodeCode] = true;
                        setSelectedCodes(all);
                      } else {
                        setSelectedCodes({});
                      }
                    }}
                  />
                </th>
                <th style={{ padding: "9px 8px" }}>案件 / 事项</th>
                {visibleCols.nature && <th style={{ padding: "9px 8px" }}>性质与期限</th>}
                {visibleCols.nextAction && <th style={{ padding: "9px 8px" }}>下一步行动（点此编辑）</th>}
                {visibleCols.date && <th style={{ padding: "9px 8px" }}>日期</th>}
                {visibleCols.certainty && <th style={{ padding: "9px 8px" }}>确定性</th>}
                {visibleCols.assignee && <th style={{ padding: "9px 8px" }}>承办人</th>}
                {visibleCols.status && <th style={{ padding: "9px 8px" }}>状态</th>}
                {visibleCols.review && <th style={{ padding: "9px 8px" }}>核对</th>}
                <th style={{ padding: "9px 10px" }}>操作</th>
              </tr>
            </thead>
            <tbody>
              {groupedLedger.map((grp) => {
                const isGrpCollapsed = Boolean(collapsedGroups[grp.groupKey]);
                return (
                  <React.Fragment key={grp.groupKey || "flat"}>
                    {groupByMode !== "none" && grp.groupKey && (
                      <tr style={{ background: "color-mix(in srgb, var(--c-primary-light) 42%, var(--c-bg-subtle))", borderBottom: "1px solid var(--c-border-light)" }}>
                        <td colSpan={colCount} style={{ padding: "6px 12px" }}>
                          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                            <button
                              type="button"
                              onClick={() => setCollapsedGroups((p) => ({ ...p, [grp.groupKey]: !p[grp.groupKey] }))}
                              style={{ border: 0, background: "transparent", padding: 0, cursor: "pointer", fontWeight: 700, color: "var(--c-primary)", fontSize: 12.5 }}
                            >
                              {isGrpCollapsed ? "▸ " : "▾ "}
                              {grp.title}
                              {grp.subtitle ? <span style={{ fontWeight: 400, opacity: 0.78 }}> · {grp.subtitle}</span> : ""} ({grp.rows.length})
                            </button>
                            {grp.matterCode && (
                              <button type="button" className="btn-ghost" style={{ fontSize: 11, padding: "1px 6px" }} onClick={() => onOpenMatter(grp.matterCode)}>
                                进案件主页 →
                              </button>
                            )}
                          </div>
                        </td>
                      </tr>
                    )}
                    {!isGrpCollapsed &&
                      (mergeParallel && groupByMode !== "matter"
                        ? groupParallelNodes(
                            grp.rows.map((r) => r.node),
                            matterByCode
                          )
                        : grp.rows.map((r) => ({
                            key: r.node.nodeCode,
                            primary: r.node,
                            items: [r.node],
                            matterCodes: [r.node.matterCode],
                            mergedCaseLabel: formatShortCaseName(
                              matterByCode.get(r.node.matterCode) ?? {
                                matterCode: r.node.matterCode,
                                clientGroup: r.node.clientGroup,
                                title: r.node.matterTitle,
                              }
                            ),
                            isMerged: false,
                          }))
                      ).map((pg) => {
                        const n = pg.primary;
                        const groupCodes = pg.items.map((x) => x.nodeCode);
                        const allChecked = groupCodes.every((c) => Boolean(selectedCodes[c]));
                        const smart = formatSmartNodeDate(n);
                        const isDeleting = confirmDeleteCode === n.nodeCode;
                        const m = matterByCode.get(n.matterCode);
                        const isFocused = focusedCode === n.nodeCode;
                        const isEditingDate = editingCell?.code === n.nodeCode && editingCell.field === "dueDate";
                        const isEditingAssignee = editingCell?.code === n.nodeCode && editingCell.field === "assignee";
                        const isEditingNext = editingCell?.code === n.nodeCode && editingCell.field === "nextAction";

                        return (
                          <tr
                            key={pg.key}
                            ref={(el) => {
                              if (el) rowRefs.current.set(n.nodeCode, el);
                              else rowRefs.current.delete(n.nodeCode);
                            }}
                            className={isFocused ? "ledger-row-focused" : undefined}
                            onClick={() => setFocusedCode(n.nodeCode)}
                            style={{ borderBottom: "1px solid var(--c-border-light)" }}
                          >
                            <td style={{ padding: "7px 8px 7px 12px" }}>
                              <input
                                type="checkbox"
                                checked={allChecked}
                                onChange={(e) => {
                                  const nextVal = e.target.checked;
                                  setSelectedCodes((p) => {
                                    const next = { ...p };
                                    for (const c of groupCodes) next[c] = nextVal;
                                    return next;
                                  });
                                }}
                              />
                            </td>
                            <td style={{ padding: "7px 8px", minWidth: 200, maxWidth: 300 }}>
                              <div style={{ display: "flex", alignItems: "center", gap: 5, flexWrap: "wrap" }}>
                                <LinearPriorityBars node={n} size={11} />
                                {pg.isMerged ? (
                                  <>
                                    <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)" }}>
                                      {pg.mergedCaseLabel}
                                    </span>
                                    {pg.items.map((it) => (
                                      <button
                                        key={it.nodeCode}
                                        type="button"
                                        className="font-mono-code"
                                        style={{
                                          fontSize: 9.5,
                                          padding: "0 5px",
                                          borderRadius: 4,
                                          border: "1px solid var(--c-border)",
                                          background: "var(--c-bg-page)",
                                          color: "var(--c-primary)",
                                          cursor: "pointer",
                                        }}
                                        onClick={(ev) => {
                                          ev.stopPropagation();
                                          onInspectNode(it.nodeCode);
                                        }}
                                        title={`打开 ${it.matterCode} · ${it.nodeCode} 详情`}
                                      >
                                        {it.matterCode}
                                      </button>
                                    ))}
                                  </>
                                ) : (
                                  <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)" }}>
                                    {m ? formatShortCaseName(m) : n.matterCode}
                                  </span>
                                )}
                              </div>
                              <button
                                type="button"
                                className="inline-cell-btn"
                                style={{ fontWeight: 600, color: "var(--c-text-heading)", padding: "1px 2px", marginTop: 1 }}
                                onClick={() => onInspectNode(n.nodeCode)}
                              >
                                {n.title}
                              </button>
                            </td>

                            {visibleCols.nature && (
                              <td style={{ padding: "7px 8px", whiteSpace: "nowrap" }}>
                                <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                                  <NodeNatureBadge node={n} />
                                  <DeadlineChip
                                    daysRemaining={n.daysRemaining}
                                    status={n.status}
                                    needsReview={n.needsReview}
                                    dateCertainty={n.dateCertainty}
                                    dueDate={n.dueDate}
                                    windowLabel={n.windowLabel}
                                  />
                                </div>
                              </td>
                            )}

                            {visibleCols.nextAction && (
                              <td style={{ padding: "7px 8px", maxWidth: 240 }}>
                                {isEditingNext ? (
                                  <input
                                    autoFocus
                                    className="input-token"
                                    style={{ width: "100%", padding: "3px 6px", fontSize: 11.5 }}
                                    value={editingVal}
                                    onChange={(e) => setEditingVal(e.target.value)}
                                    onBlur={() => void commitInlineEdit(n)}
                                    onKeyDown={(e) => {
                                      if (isImeComposing(e)) return;
                                      if (e.key === "Enter") void commitInlineEdit(n);
                                      else if (e.key === "Escape") setEditingCell(null);
                                    }}
                                  />
                                ) : (
                                  <button
                                    type="button"
                                    className="inline-cell-btn"
                                    style={{ width: "100%", fontSize: 11.5, color: n.nextAction ? "var(--c-text-regular)" : "var(--c-text-placeholder)" }}
                                    onClick={() => {
                                      setEditingCell({ code: n.nodeCode, field: "nextAction" });
                                      setEditingVal(n.nextAction || "");
                                    }}
                                  >
                                    {n.nextAction || "+ 补充下一步…"}
                                  </button>
                                )}
                              </td>
                            )}

                            {visibleCols.date && (
                              <td className="font-mono-code" style={{ padding: "7px 8px", whiteSpace: "nowrap" }}>
                                {isEditingDate ? (
                                  <input
                                    autoFocus
                                    type="date"
                                    className="input-token font-mono-code"
                                    style={{ padding: "2px 6px", fontSize: 11.5 }}
                                    value={editingVal}
                                    onChange={(e) => setEditingVal(e.target.value)}
                                    onBlur={() => void commitInlineEdit(n)}
                                    onKeyDown={(e) => {
                                      if (isImeComposing(e)) return;
                                      if (e.key === "Enter") void commitInlineEdit(n);
                                      else if (e.key === "Escape") setEditingCell(null);
                                    }}
                                  />
                                ) : statutoryConfirmCode === n.nodeCode ? (
                                  <div style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                                    <span style={{ fontSize: 10.5, color: "var(--c-danger)", fontWeight: 700 }}>
                                      🔒 绝限受保护
                                    </span>
                                    <button
                                      type="button"
                                      className="btn-primary"
                                      style={{ background: "var(--c-danger)", fontSize: 10, padding: "1px 6px" }}
                                      onClick={(ev) => {
                                        ev.stopPropagation();
                                        setStatutoryConfirmCode(null);
                                        setEditingCell({ code: n.nodeCode, field: "dueDate" });
                                        setEditingVal(n.dueDate || "");
                                      }}
                                    >
                                      确认改期
                                    </button>
                                    <button
                                      type="button"
                                      className="btn-ghost"
                                      style={{ fontSize: 10, padding: "1px 4px" }}
                                      onClick={(ev) => {
                                        ev.stopPropagation();
                                        setStatutoryConfirmCode(null);
                                      }}
                                    >
                                      取消
                                    </button>
                                  </div>
                                ) : (
                                  <button
                                    type="button"
                                    className="inline-cell-btn font-mono-code"
                                    style={{ fontSize: 11.5, display: "inline-flex", alignItems: "center", gap: 3 }}
                                    onClick={(ev) => {
                                      ev.stopPropagation();
                                      const protectedNode = isNodeDateProtected(n) || isStatutoryLocked(n);
                                      if (!protectedNode || canInlineEditDueDate(n, ev.altKey)) {
                                        setStatutoryConfirmCode(null);
                                        setEditingCell({ code: n.nodeCode, field: "dueDate" });
                                        setEditingVal(n.dueDate || "");
                                      } else {
                                        setStatutoryConfirmCode(n.nodeCode);
                                      }
                                    }}
                                    title={
                                      isNodeDateProtected(n)
                                        ? "🔒 法定绝限 / 正式日期（点击需二次确认或按住 ⌥ 修改）"
                                        : "点击行内修改截止日期"
                                    }
                                  >
                                    {isNodeDateProtected(n) && (
                                      <Lock size={10} style={{ color: "var(--c-danger)", flexShrink: 0 }} />
                                    )}
                                    <span>{smart.primaryLabel}</span>
                                  </button>
                                )}
                              </td>
                            )}

                            {visibleCols.certainty && (
                              <td style={{ padding: "7px 8px" }}>
                                <CustomSelect
                                  compact
                                  value={n.dateCertainty}
                                  onChange={(val) =>
                                    void onUpdateNodeOptimistic(n.nodeCode, { dateCertainty: val }).catch(() => {})
                                  }
                                  options={CERTAINTY_OPTIONS.map((v) => ({ value: v, label: v }))}
                                />
                              </td>
                            )}

                            {visibleCols.assignee && (
                              <td style={{ padding: "7px 8px", whiteSpace: "nowrap" }}>
                                {isEditingAssignee ? (
                                  <input
                                    autoFocus
                                    className="input-token"
                                    style={{ width: 92, padding: "2px 6px", fontSize: 11.5 }}
                                    value={editingVal}
                                    onChange={(e) => setEditingVal(e.target.value)}
                                    onBlur={() => void commitInlineEdit(n)}
                                    onKeyDown={(e) => {
                                      if (isImeComposing(e)) return;
                                      if (e.key === "Enter") void commitInlineEdit(n);
                                      else if (e.key === "Escape") setEditingCell(null);
                                    }}
                                  />
                                ) : (
                                  <button
                                    type="button"
                                    className="inline-cell-btn"
                                    style={{ fontSize: 11.5, color: n.assignee ? "var(--c-text)" : "var(--c-text-placeholder)" }}
                                    onClick={() => {
                                      setEditingCell({ code: n.nodeCode, field: "assignee" });
                                      setEditingVal(n.assignee || "");
                                    }}
                                  >
                                    {n.assignee || "指派…"}
                                  </button>
                                )}
                              </td>
                            )}

                            {visibleCols.status && (
                              <td style={{ padding: "7px 8px" }}>
                                <CustomSelect
                                  compact
                                  value={n.status}
                                  onChange={(val) =>
                                    void onUpdateNodeOptimistic(n.nodeCode, { status: val }).catch(() => {})
                                  }
                                  options={STATUS_OPTIONS.map((v) => ({ value: v, label: v }))}
                                />
                              </td>
                            )}

                            {visibleCols.review && (
                              <td style={{ padding: "7px 8px" }}>
                                <CustomSelect
                                  compact
                                  value={n.reviewStatus}
                                  onChange={(val) =>
                                    void onUpdateNodeOptimistic(n.nodeCode, { reviewStatus: val }).catch(() => {})
                                  }
                                  options={REVIEW_OPTIONS.map((v) => ({ value: v, label: v }))}
                                />
                              </td>
                            )}

                            <td style={{ padding: "7px 10px", whiteSpace: "nowrap" }}>
                              <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                                <button type="button" className="btn-ghost" onClick={() => onInspectNode(n.nodeCode)} title="打开抽屉详情">
                                  <Edit3 size={12} />
                                </button>
                                {!isDeleting ? (
                                  <button type="button" className="btn-ghost" style={{ color: "var(--c-danger)" }} onClick={() => setConfirmDeleteCode(n.nodeCode)} title="删除节点">
                                    <Trash2 size={12} />
                                  </button>
                                ) : (
                                  <div style={{ display: "inline-flex", alignItems: "center", gap: 3 }}>
                                    <button
                                      type="button"
                                      className="btn-primary"
                                      style={{ background: "var(--c-danger)", fontSize: 10.5, padding: "2px 6px" }}
                                      onClick={async () => {
                                        try {
                                          await api.deleteNodes([n.nodeCode]);
                                          setConfirmDeleteCode(null);
                                          onMutated();
                                          onTriggerSeal("已删除排期节点", n.title, "oxblood");
                                        } catch (err) {
                                          onTriggerSeal("删除节点失败", String(err), "oxblood");
                                        }
                                      }}
                                    >
                                      确认删
                                    </button>
                                    <button
                                      type="button"
                                      className="btn-ghost"
                                      style={{ fontSize: 10.5, padding: "2px 4px" }}
                                      onClick={() => setConfirmDeleteCode(null)}
                                    >
                                      取消
                                    </button>
                                  </div>
                                )}
                              </div>
                            </td>
                          </tr>
                        );
                      })}
                  </React.Fragment>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {/* SHEET 2: MATTERS TABLE */}
      {sheet === "matters" && (
        <div className="ui-card" style={{ overflow: "auto", maxHeight: "62vh" }}>
          <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 12 }}>
            <thead style={{ background: "var(--c-bg-subtle)" }}>
              <tr style={{ borderBottom: "1px solid var(--c-border)", textAlign: "left" }}>
                <th style={{ padding: "9px 12px" }}>案号 / 客户</th>
                <th style={{ padding: "9px 8px" }}>案件名称</th>
                <th style={{ padding: "9px 8px" }}>健康状态</th>
                <th style={{ padding: "9px 8px" }}>审理机关 / 案号</th>
                <th style={{ padding: "9px 8px" }}>阶段摘要</th>
                <th style={{ padding: "9px 10px" }}>最近截止</th>
              </tr>
            </thead>
            <tbody>
              {matters.map((m) => (
                <tr key={m.id} style={{ borderBottom: "1px solid var(--c-border-light)" }}>
                  <td style={{ padding: "8px 12px", whiteSpace: "nowrap" }}>
                    <button
                      type="button"
                      className="inline-cell-btn"
                      style={{ fontWeight: 700, color: "var(--c-primary)" }}
                      onClick={() => onOpenMatter(m.matterCode)}
                    >
                      {m.matterCode} · {m.clientGroup}
                    </button>
                  </td>
                  <td style={{ padding: "8px 8px", fontWeight: 600 }}>{m.title}</td>
                  <td style={{ padding: "8px 8px" }}>
                    <CustomSelect
                      compact
                      value={m.healthStatus}
                      onChange={async (val) => {
                        try {
                          await api.updateMatter(m.matterCode, { healthStatus: val });
                          onMutated();
                          onTriggerSeal("案件健康状态已更新", `${m.matterCode} → ${val}`, "gold");
                        } catch (err) {
                          onTriggerSeal("更新案件状态失败", String(err), "oxblood");
                        }
                      }}
                      options={HEALTH_OPTIONS.map((v) => ({ value: v, label: v }))}
                    />
                  </td>
                  <td style={{ padding: "8px 8px", fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                    {[m.forum, m.docketNo, m.patentNo].filter(Boolean).join(" · ") || "—"}
                  </td>
                  <td style={{ padding: "8px 8px", maxWidth: 280, fontSize: 11.5 }}>{m.stageSummary || "推进中"}</td>
                  <td className="font-mono-code" style={{ padding: "8px 10px", whiteSpace: "nowrap", fontSize: 11.5 }}>
                    {m.nearestDueDate || "待通知"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {/* SHEET 3: CONTACTS DIRECTORY */}
      {sheet === "contacts" && (
        <div className="ui-card" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 12 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <Users size={15} style={{ color: "var(--c-primary)" }} />
            <strong style={{ fontSize: 13 }}>全局案件关系人名录</strong>
            <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
              登记法官、审查员、客户法务与对方代理人
            </span>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr 1fr 1fr auto", gap: 6, alignItems: "center" }}>
            <input className="input-token" style={{ fontSize: 12 }} placeholder="姓名 *" value={cName} onChange={(e) => setCName(e.target.value)} />
            <CustomSelect
              compact
              value={cRole}
              onChange={setCRole}
              options={[
                "合议庭/法官",
                "审查员",
                "客户对接人",
                "对方代理人",
                "技术专家/鉴定",
              ].map((r) => ({ value: r, label: r }))}
            />
            <input className="input-token" style={{ fontSize: 12 }} placeholder="机构/法院/律所" value={cOrg} onChange={(e) => setCOrg(e.target.value)} />
            <input className="input-token" style={{ fontSize: 12 }} placeholder="电话/邮箱" value={cInfo} onChange={(e) => setCInfo(e.target.value)} />
            <CustomSelect
              compact
              value={cMatterCode}
              onChange={setCMatterCode}
              options={[
                { value: "", label: "关联案件(可选)" },
                ...matters.map((m) => ({ value: m.matterCode, label: formatShortCaseName(m) })),
              ]}
            />
            <button
              type="button"
              className="btn-primary"
              style={{ fontSize: 12 }}
              disabled={!cName.trim()}
              onClick={async () => {
                const nameClean = cName.trim();
                try {
                  await api.upsertContact({
                    name: nameClean,
                    role: cRole,
                    organization: cOrg.trim(),
                    contactInfo: cInfo.trim(),
                    notes: "",
                    matterCodes: cMatterCode ? [cMatterCode] : [],
                  });
                  setCName("");
                  setCOrg("");
                  setCInfo("");
                  const fresh = await api.listContacts();
                  setContacts(fresh);
                  onTriggerSeal("关系人已保存", nameClean, "gold");
                } catch (err) {
                  onTriggerSeal("保存关系人失败", String(err), "oxblood");
                }
              }}
            >
              <Plus size={12} /> 添加
            </button>
          </div>

          <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 12 }}>
            <thead>
              <tr style={{ background: "var(--c-bg-subtle)", borderBottom: "1px solid var(--c-border)", textAlign: "left" }}>
                <th style={{ padding: "8px 10px" }}>姓名</th>
                <th style={{ padding: "8px 10px" }}>角色</th>
                <th style={{ padding: "8px 10px" }}>机构</th>
                <th style={{ padding: "8px 10px" }}>联系方式</th>
                <th style={{ padding: "8px 10px" }}>关联案件</th>
                <th style={{ padding: "8px 10px" }}>操作</th>
              </tr>
            </thead>
            <tbody>
              {contacts.map((c) => (
                <tr key={c.id} style={{ borderBottom: "1px solid var(--c-border-light)" }}>
                  <td style={{ padding: "8px 10px", fontWeight: 700 }}>{c.name}</td>
                  <td style={{ padding: "8px 10px" }}><span className="dl-chip">{c.role}</span></td>
                  <td style={{ padding: "8px 10px" }}>{c.organization || "—"}</td>
                  <td className="font-mono-code" style={{ padding: "8px 10px" }}>{c.contactInfo || "—"}</td>
                  <td style={{ padding: "8px 10px" }}>
                    <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                      {c.matterCodes.map((mc) => (
                        <button key={mc} type="button" className="pill-btn" style={{ fontSize: 10.5, padding: "1px 7px" }} onClick={() => onOpenMatter(mc)}>
                          {mc}
                        </button>
                      ))}
                    </div>
                  </td>
                  <td style={{ padding: "8px 10px" }}>
                    {confirmDeleteContactId !== c.id ? (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ color: "var(--c-danger)" }}
                        title="删除关系人"
                        onClick={() => setConfirmDeleteContactId(c.id)}
                      >
                        <Trash2 size={12} />
                      </button>
                    ) : (
                      <div style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                        <button
                          type="button"
                          className="btn-primary"
                          style={{ background: "var(--c-danger)", fontSize: 10.5, padding: "2px 6px" }}
                          onClick={async () => {
                            try {
                              await api.deleteContact(c.id);
                              setContacts((p) => p.filter((x) => x.id !== c.id));
                              setConfirmDeleteContactId(null);
                              onTriggerSeal("已删除关系人", c.name, "oxblood");
                            } catch (err) {
                              onTriggerSeal("删除关系人失败", String(err), "oxblood");
                            }
                          }}
                        >
                          确认删
                        </button>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 10.5, padding: "2px 4px" }}
                          onClick={() => setConfirmDeleteContactId(null)}
                        >
                          取消
                        </button>
                      </div>
                    )}
                  </td>
                </tr>
              ))}
              {contacts.length === 0 && (
                <tr>
                  <td colSpan={6} style={{ padding: 20, textAlign: "center", color: "var(--c-text-secondary)" }}>
                    暂无登记关系人，可在上方快捷录入。
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}

      {/* Linear-style Floating Bottom Batch Bar */}
      {sheet === "nodes" && checkedList.length > 0 && (
        <div className="floating-batch-bar">
          <span style={{ fontSize: 12, fontWeight: 700, color: "var(--c-primary)" }}>
            已选 {checkedList.length} 项
          </span>
          <button
            type="button"
            className="btn-primary"
            style={{ fontSize: 11.5, padding: "4px 10px" }}
            onClick={async () => {
              try {
                await onBatchUpdateNodesOptimistic(checkedList, { status: "已完成", reviewStatus: "✅ 已核对" });
                setSelectedCodes({});
                onTriggerSeal("批量标记完成", `已更新 ${checkedList.length} 项节点`, "gold");
              } catch {
                // App.tsx already rolled back and showed oxblood seal
              }
            }}
          >
            <CheckCircle2 size={12} /> 批量完成
          </button>
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "4px 10px" }}
            onClick={async () => {
              try {
                await onBatchUpdateNodesOptimistic(checkedList, { reviewStatus: "✅ 已核对" });
                setSelectedCodes({});
                onTriggerSeal("批量已核对", `已核对 ${checkedList.length} 项`, "gold");
              } catch {
                // App.tsx already rolled back and showed oxblood seal
              }
            }}
          >
            <ShieldCheck size={12} /> 标为已核对
          </button>
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "4px 10px" }}
            onClick={async () => {
              try {
                await onBatchUpdateNodesOptimistic(checkedList, { clientVisible: true });
                setSelectedCodes({});
              } catch {
                // App.tsx already rolled back and showed oxblood seal
              }
            }}
          >
            对外可见
          </button>
          {onOpenReports && (
            <button type="button" className="btn-secondary" style={{ fontSize: 11.5, padding: "4px 10px" }} onClick={handleSendCheckedToReports}>
              <FileDown size={12} /> 导出简报
            </button>
          )}
          {!confirmBatchDelete ? (
            <button type="button" className="btn-ghost" style={{ color: "var(--c-danger)", fontSize: 11.5 }} onClick={() => setConfirmBatchDelete(true)}>
              <Trash2 size={12} /> 删除
            </button>
          ) : (
            <button type="button" className="btn-primary" style={{ background: "var(--c-danger)", fontSize: 11.5, padding: "4px 10px" }} onClick={() => void handleBatchDelete()}>
              确认删 {checkedList.length} 项?
            </button>
          )}
          <button type="button" className="btn-ghost" style={{ fontSize: 11.5 }} onClick={() => { setSelectedCodes({}); setConfirmBatchDelete(false); }}>
            取消
          </button>
        </div>
      )}
    </div>
  );
};
