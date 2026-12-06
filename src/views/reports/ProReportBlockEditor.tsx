import React, { useMemo, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  Eye,
  EyeOff,
  Pencil,
  Plus,
  RotateCcw,
  Trash2,
} from "lucide-react";
import { isImeComposing } from "../../lib/keyboard";
import { formatShortCaseName } from "../../lib/nodeSemantics";
import type {
  Matter,
  MatterReportOverride,
  NodeItem,
  NodeReportOverride,
  ReportCustomBlock,
} from "../../lib/types";

export interface BuiltinBlockMeta {
  id: string;
  defaultTitle: string;
  hint: string;
  singleMatterOnly?: boolean;
}

export const PRO_BUILTIN_BLOCKS: BuiltinBlockMeta[] = [
  { id: "kpi", defaultTitle: "核心指标概览条 (KPI)", hint: "5 项汇总数字卡片" },
  { id: "exec_note", defaultTitle: "汇报摘要 / 核心建议", hint: "上方寄语框（填写后展示）" },
  { id: "toolbar", defaultTitle: "HTML 交互筛选工具栏", hint: "仅作用于交互 HTML 版" },
  { id: "urgent", defaultTitle: "近期重点期限与官方程序清单", hint: "30 天内及确定日期重点项" },
  { id: "decisions", defaultTitle: "待客户决策与确认事项", hint: "含待确认/澄清节点时展示" },
  { id: "active_ledger", defaultTitle: "活跃推进案件进展台账", hint: "在办案件状态与下一步" },
  { id: "waiting", defaultTitle: "静默监控案件表", hint: "待官方排期案件存在时展示" },
  { id: "single_wbs", defaultTitle: "单案全量 WBS 与节点明细", hint: "单案模式展示", singleMatterOnly: true },
  { id: "single_events", defaultTitle: "单案近期核心工作动态", hint: "单案模式展示", singleMatterOnly: true },
];

export const PRO_LEGAL_NOTE_PRESETS: Array<{ label: string; title: string; body: string }> = [
  {
    label: "+ 保密与对外口径声明",
    title: "保密与对外口径声明",
    body: "本进展报告仅限委托方内部项目组及授权法律团队审阅。报告所涉案件策略判断、未公开检索分析及证据评估口径受律师职业保密义务约束，未经书面同意请勿向第三方或相对方转发。",
  },
  {
    label: "+ 法定期间核对提示",
    title: "法定期间核对提示",
    body: "本报告所列法定期限已结合收文/送达日及国务院法定节假日顺延规则测算；涉及 2027 年及以后年度或邮路签收日的节点，仍以主管机关/法院正式送达回证及最终核对意见为准。",
  },
  {
    label: "+ 客户决策确认提醒",
    title: "需客户近期确认事项",
    body: "为确保在法定或指定期限前预留充分的内部审核与递交窗口，请重点关注标示“待客户决策”或“待澄清”的节点，并于内部送审日前反馈书面确认意见。",
  },
];

export const DEFAULT_PRO_BLOCK_ORDER = PRO_BUILTIN_BLOCKS.map((b) => b.id);

interface Props {
  scope: "all" | "client" | "matter";
  hiddenBlocks: string[];
  onChangeHiddenBlocks: (next: string[]) => void;
  blockOrder: string[];
  onChangeBlockOrder: (next: string[]) => void;
  blockTitles: Record<string, string>;
  onChangeBlockTitles: (next: Record<string, string>) => void;
  customBlocks: ReportCustomBlock[];
  onChangeCustomBlocks: (next: ReportCustomBlock[]) => void;
  checkedMatters: Matter[];
  checkedNodes: NodeItem[];
  matterOverrides: Record<string, MatterReportOverride>;
  onChangeMatterOverrides: (next: Record<string, MatterReportOverride>) => void;
  nodeOverrides: Record<string, NodeReportOverride>;
  onChangeNodeOverrides: (next: Record<string, NodeReportOverride>) => void;
  onResetAll: () => void;
}

export const ProReportBlockEditor: React.FC<Props> = ({
  scope,
  hiddenBlocks,
  onChangeHiddenBlocks,
  blockOrder,
  onChangeBlockOrder,
  blockTitles,
  onChangeBlockTitles,
  customBlocks,
  onChangeCustomBlocks,
  checkedMatters,
  checkedNodes,
  matterOverrides,
  onChangeMatterOverrides,
  nodeOverrides,
  onChangeNodeOverrides,
  onResetAll,
}) => {
  const [subMode, setSubMode] = useState<"blocks" | "items">("blocks");
  const [editingNodeCode, setEditingNodeCode] = useState<string | null>(null);
  const [editingMatterCode, setEditingMatterCode] = useState<string | null>(null);

  const hiddenSet = useMemo(() => new Set(hiddenBlocks), [hiddenBlocks]);
  const builtinMap = useMemo(
    () => new Map(PRO_BUILTIN_BLOCKS.map((b) => [b.id, b])),
    []
  );
  const customMap = useMemo(
    () =>
      new Map(
        customBlocks.map((cb) => [
          cb.id.startsWith("custom:") ? cb.id : `custom:${cb.id}`,
          cb,
        ])
      ),
    [customBlocks]
  );

  // Full ordered block list (preserving any newly added custom blocks)
  const orderedIds = useMemo(() => {
    const out: string[] = [];
    const seen = new Set<string>();
    for (const id of blockOrder) {
      if ((builtinMap.has(id) || customMap.has(id)) && !seen.has(id)) {
        seen.add(id);
        out.push(id);
      }
    }
    for (const b of PRO_BUILTIN_BLOCKS) {
      if (!seen.has(b.id)) {
        seen.add(b.id);
        out.push(b.id);
      }
    }
    for (const ck of customMap.keys()) {
      if (!seen.has(ck)) {
        seen.add(ck);
        out.push(ck);
      }
    }
    return out;
  }, [blockOrder, builtinMap, customMap]);

  const toggleBlock = (id: string) => {
    if (hiddenSet.has(id)) {
      onChangeHiddenBlocks(hiddenBlocks.filter((x) => x !== id));
    } else {
      onChangeHiddenBlocks([...hiddenBlocks, id]);
    }
  };

  const moveBlock = (id: string, delta: -1 | 1) => {
    const idx = orderedIds.indexOf(id);
    const target = idx + delta;
    if (idx < 0 || target < 0 || target >= orderedIds.length) return;
    const next = [...orderedIds];
    [next[idx], next[target]] = [next[target], next[idx]];
    onChangeBlockOrder(next);
  };

  const addCustomBlock = (preset?: { title: string; body: string }) => {
    const rawId = `note-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 5)}`;
    const fullKey = `custom:${rawId}`;
    onChangeCustomBlocks([
      ...customBlocks,
      {
        id: rawId,
        title: preset?.title ?? "特别提示与下一步建议",
        body: preset?.body ?? "请补充需要重点提醒客户或合伙人的说明内容…",
      },
    ]);
    // Insert right after exec_note or toolbar if present
    const insertIdx = Math.max(orderedIds.indexOf("toolbar") + 1, 2);
    const nextOrder = [...orderedIds];
    nextOrder.splice(insertIdx, 0, fullKey);
    onChangeBlockOrder(nextOrder);
  };

  const updateCustomBlock = (rawId: string, patch: Partial<ReportCustomBlock>) => {
    onChangeCustomBlocks(
      customBlocks.map((cb) => (cb.id === rawId ? { ...cb, ...patch } : cb))
    );
  };

  const removeCustomBlock = (rawId: string) => {
    const fullKey = rawId.startsWith("custom:") ? rawId : `custom:${rawId}`;
    onChangeCustomBlocks(customBlocks.filter((cb) => cb.id !== rawId));
    onChangeBlockOrder(orderedIds.filter((id) => id !== fullKey));
    onChangeHiddenBlocks(hiddenBlocks.filter((id) => id !== fullKey));
  };

  const updateMatterOv = (code: string, patch: Partial<MatterReportOverride>) => {
    const prev = matterOverrides[code] ?? {};
    const merged = { ...prev, ...patch };
    if (!merged.title?.trim() && !merged.stageSummary?.trim() && !merged.nextNote?.trim()) {
      const next = { ...matterOverrides };
      delete next[code];
      onChangeMatterOverrides(next);
    } else {
      onChangeMatterOverrides({ ...matterOverrides, [code]: merged });
    }
  };

  const updateNodeOv = (code: string, patch: Partial<NodeReportOverride>) => {
    const prev = nodeOverrides[code] ?? {};
    const merged = { ...prev, ...patch };
    if (
      !merged.title?.trim() &&
      !merged.dateText?.trim() &&
      !merged.status?.trim() &&
      !merged.nextAction?.trim() &&
      !merged.basis?.trim()
    ) {
      const next = { ...nodeOverrides };
      delete next[code];
      onChangeNodeOverrides(next);
    } else {
      onChangeNodeOverrides({ ...nodeOverrides, [code]: merged });
    }
  };

  const overrideCount =
    Object.keys(matterOverrides).length +
    Object.keys(nodeOverrides).length +
    hiddenBlocks.length +
    customBlocks.length +
    Object.keys(blockTitles).length;

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 6,
          flexWrap: "wrap",
        }}
      >
        <div style={{ display: "flex", gap: 4 }}>
          <button
            type="button"
            className={subMode === "blocks" ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11, padding: "3px 8px" }}
            onClick={() => setSubMode("blocks")}
          >
            板块开关与顺序 ({orderedIds.length})
          </button>
          <button
            type="button"
            className={subMode === "items" ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11, padding: "3px 8px" }}
            onClick={() => setSubMode("items")}
          >
            单条内容微调 ({Object.keys(matterOverrides).length + Object.keys(nodeOverrides).length})
          </button>
        </div>
        {overrideCount > 0 && (
          <button
            type="button"
            className="btn-ghost"
            style={{ fontSize: 11, padding: "2px 6px", color: "var(--c-danger)" }}
            onClick={onResetAll}
          >
            <RotateCcw size={11} /> 全部还原
          </button>
        )}
      </div>

      <div
        style={{
          fontSize: 11,
          color: "var(--c-text-secondary)",
          background: "var(--c-bg-page)",
          border: "1px solid var(--c-border-light)",
          borderRadius: 6,
          padding: "5px 8px",
        }}
      >
        仅作用于本次导出预览与成稿（PDF / PNG / HTML），不修改案件台账。
      </div>

      {subMode === "blocks" ? (
        <div
          className="scroll-stack"
          style={{
            display: "flex",
            flexDirection: "column",
            gap: 6,
            maxHeight: "52vh",
            overflowY: "auto",
            paddingRight: 2,
          }}
        >
          {orderedIds.map((id, idx) => {
            const builtin = builtinMap.get(id);
            const custom = customMap.get(id);
            if (!builtin && !custom) return null;
            if (builtin?.singleMatterOnly && scope !== "matter") return null;
            const visible = !hiddenSet.has(id);

            return (
              <div
                key={id}
                style={{
                  flexShrink: 0,
                  border: "1px solid var(--c-border-light)",
                  borderRadius: 8,
                  padding: "7px 8px",
                  background: visible ? "var(--c-bg-page)" : "var(--c-bg-subtle)",
                  opacity: visible ? 1 : 0.62,
                  display: "flex",
                  flexDirection: "column",
                  gap: 5,
                }}
              >
                <div style={{ display: "flex", alignItems: "center", gap: 5 }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: "2px 5px" }}
                    onClick={() => toggleBlock(id)}
                    title={visible ? "在报告中隐藏该板块" : "恢复显示该板块"}
                  >
                    {visible ? (
                      <Eye size={13} style={{ color: "var(--c-primary)" }} />
                    ) : (
                      <EyeOff size={13} />
                    )}
                  </button>
                  {builtin ? (
                    <input
                      className="input-token"
                      style={{ flex: 1, fontSize: 11.5, padding: "3px 6px" }}
                      value={blockTitles[id] ?? ""}
                      placeholder={builtin.defaultTitle}
                      onKeyDown={(e) => {
                        if (isImeComposing(e)) return;
                        if (e.key === "Escape") (e.currentTarget as HTMLInputElement).blur();
                      }}
                      onChange={(e) => {
                        const val = e.target.value;
                        const next = { ...blockTitles };
                        if (!val.trim()) delete next[id];
                        else next[id] = val;
                        onChangeBlockTitles(next);
                      }}
                    />
                  ) : (
                    <input
                      className="input-token"
                      style={{ flex: 1, fontSize: 11.5, padding: "3px 6px", fontWeight: 600 }}
                      value={custom?.title ?? ""}
                      placeholder="自定义板块标题"
                      onChange={(e) =>
                        custom && updateCustomBlock(custom.id, { title: e.target.value })
                      }
                    />
                  )}
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: 3 }}
                    disabled={idx === 0}
                    onClick={() => moveBlock(id, -1)}
                    title="上移"
                  >
                    <ArrowUp size={12} />
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: 3 }}
                    disabled={idx === orderedIds.length - 1}
                    onClick={() => moveBlock(id, 1)}
                    title="下移"
                  >
                    <ArrowDown size={12} />
                  </button>
                  {custom && (
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ padding: 3, color: "var(--c-danger)" }}
                      onClick={() => removeCustomBlock(custom.id)}
                      title="删除自定义板块"
                    >
                      <Trash2 size={12} />
                    </button>
                  )}
                </div>
                {builtin ? (
                  <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)", paddingLeft: 26 }}>
                    {builtin.hint}
                  </div>
                ) : (
                  custom && (
                    <textarea
                      className="input-token"
                      rows={2}
                      style={{ fontSize: 11.5, marginLeft: 24, resize: "vertical" }}
                      value={custom.body}
                      placeholder="输入自定义正文（支持多行换行）…"
                      onChange={(e) => updateCustomBlock(custom.id, { body: e.target.value })}
                    />
                  )
                )}
              </div>
            );
          })}

          <button
            type="button"
            className="btn-secondary"
            style={{ flexShrink: 0, fontSize: 12, justifyContent: "center" }}
            onClick={() => addCustomBlock()}
          >
            <Plus size={13} /> 插入自定义说明 / 建议板块
          </button>
          <div style={{ flexShrink: 0, display: "flex", gap: 5, flexWrap: "wrap", alignItems: "center" }}>
            <span style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>常用声明：</span>
            {PRO_LEGAL_NOTE_PRESETS.map((preset) => (
              <button
                key={preset.title}
                type="button"
                className="pill-btn"
                style={{ fontSize: 10.5, padding: "2px 7px" }}
                onClick={() => addCustomBlock({ title: preset.title, body: preset.body })}
              >
                {preset.label}
              </button>
            ))}
          </div>
        </div>
      ) : (
        <div
          className="scroll-stack"
          style={{
            display: "flex",
            flexDirection: "column",
            gap: 8,
            maxHeight: "52vh",
            overflowY: "auto",
            paddingRight: 2,
          }}
        >
          <div style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-text-secondary)" }}>
            案件行微调 ({checkedMatters.length} 宗)
          </div>
          {checkedMatters.map((m) => {
            const ov = matterOverrides[m.matterCode] ?? {};
            const isOpen = editingMatterCode === m.matterCode;
            const hasOv = Boolean(ov.title || ov.stageSummary || ov.nextNote);
            return (
              <div
                key={m.matterCode}
                style={{
                  flexShrink: 0,
                  border: "1px solid var(--c-border-light)",
                  borderRadius: 8,
                  padding: "6px 8px",
                  background: "var(--c-bg-page)",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                  <span style={{ fontSize: 11.5, fontWeight: 700, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    {m.matterCode} · {ov.title || formatShortCaseName(m)}
                    {hasOv && <span style={{ color: "var(--c-primary)", marginLeft: 4 }}>●</span>}
                  </span>
                  <div style={{ display: "flex", gap: 4 }}>
                    {hasOv && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 10.5, padding: "1px 5px" }}
                        onClick={() => updateMatterOv(m.matterCode, { title: "", stageSummary: "", nextNote: "" })}
                      >
                        还原
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11, padding: "1px 6px" }}
                      onClick={() => setEditingMatterCode(isOpen ? null : m.matterCode)}
                    >
                      <Pencil size={11} /> {isOpen ? "收起" : "微调"}
                    </button>
                  </div>
                </div>
                {isOpen && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 5, marginTop: 6 }}>
                    <input
                      className="input-token"
                      style={{ fontSize: 11.5 }}
                      placeholder={`导出案件标题：${m.title}`}
                      value={ov.title ?? ""}
                      onChange={(e) => updateMatterOv(m.matterCode, { title: e.target.value })}
                    />
                    <textarea
                      className="input-token"
                      rows={2}
                      style={{ fontSize: 11.5, resize: "vertical" }}
                      placeholder={`导出阶段综述：${m.stageSummary || "暂无"}`}
                      value={ov.stageSummary ?? ""}
                      onChange={(e) => updateMatterOv(m.matterCode, { stageSummary: e.target.value })}
                    />
                    <input
                      className="input-token"
                      style={{ fontSize: 11.5 }}
                      placeholder="附加“最近关键节点”导出口径备注（可选）"
                      value={ov.nextNote ?? ""}
                      onChange={(e) => updateMatterOv(m.matterCode, { nextNote: e.target.value })}
                    />
                  </div>
                )}
              </div>
            );
          })}

          <div style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-text-secondary)", marginTop: 4 }}>
            已选节点微调 ({checkedNodes.length} 项)
          </div>
          {checkedNodes.map((n) => {
            const ov = nodeOverrides[n.nodeCode] ?? {};
            const isOpen = editingNodeCode === n.nodeCode;
            const hasOv = Boolean(ov.title || ov.dateText || ov.status || ov.nextAction || ov.basis);
            return (
              <div
                key={n.nodeCode}
                style={{
                  flexShrink: 0,
                  border: "1px solid var(--c-border-light)",
                  borderRadius: 8,
                  padding: "6px 8px",
                  background: "var(--c-bg-page)",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                  <span style={{ fontSize: 11.5, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)", marginRight: 5 }}>
                      {n.matterCode}
                    </span>
                    <strong>{ov.title || n.title}</strong>
                    {hasOv && <span style={{ color: "var(--c-primary)", marginLeft: 4 }}>●</span>}
                  </span>
                  <div style={{ display: "flex", gap: 4 }}>
                    {hasOv && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 10.5, padding: "1px 5px" }}
                        onClick={() =>
                          updateNodeOv(n.nodeCode, {
                            title: "",
                            dateText: "",
                            status: "",
                            nextAction: "",
                            basis: "",
                          })
                        }
                      >
                        还原
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11, padding: "1px 6px" }}
                      onClick={() => setEditingNodeCode(isOpen ? null : n.nodeCode)}
                    >
                      <Pencil size={11} /> {isOpen ? "收起" : "微调"}
                    </button>
                  </div>
                </div>
                {isOpen && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 5, marginTop: 6 }}>
                    <input
                      className="input-token"
                      style={{ fontSize: 11.5 }}
                      placeholder={`事项标题：${n.title}`}
                      value={ov.title ?? ""}
                      onChange={(e) => updateNodeOv(n.nodeCode, { title: e.target.value })}
                    />
                    <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 5 }}>
                      <input
                        className="input-token"
                        style={{ fontSize: 11.5 }}
                        placeholder={`日期显示：${n.dueDate || n.windowLabel || "待定"}`}
                        value={ov.dateText ?? ""}
                        onChange={(e) => updateNodeOv(n.nodeCode, { dateText: e.target.value })}
                      />
                      <input
                        className="input-token"
                        style={{ fontSize: 11.5 }}
                        placeholder={`状态标签：${n.status}`}
                        value={ov.status ?? ""}
                        onChange={(e) => updateNodeOv(n.nodeCode, { status: e.target.value })}
                      />
                    </div>
                    <input
                      className="input-token"
                      style={{ fontSize: 11.5 }}
                      placeholder={`下一步动作：${n.nextAction || "—"}`}
                      value={ov.nextAction ?? ""}
                      onChange={(e) => updateNodeOv(n.nodeCode, { nextAction: e.target.value })}
                    />
                    <input
                      className="input-token"
                      style={{ fontSize: 11.5 }}
                      placeholder={`程序依据/备注：${n.windowLabel || n.sourceRef || "—"}`}
                      value={ov.basis ?? ""}
                      onChange={(e) => updateNodeOv(n.nodeCode, { basis: e.target.value })}
                    />
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
