import React, { useState } from "react";
import { CheckCircle2, ChevronDown, ChevronUp, ShieldAlert, X } from "lucide-react";
import type { ApprovalRequestEvent } from "../../lib/types";

interface Props {
  approval: ApprovalRequestEvent;
  onApprove: () => void;
  onReject: () => void;
  busy?: boolean;
  onOpenMatter?: (matterCode: string) => void;
  onInspectNode?: (nodeCode: string) => void;
}

const FIELD_LABELS: Record<string, string> = {
  matter_code: "关联案件",
  matterCode: "关联案件",
  node_code: "节点编码",
  nodeCode: "节点编码",
  title: "事项标题",
  node_kind: "节点性质",
  nodeKind: "节点性质",
  date_certainty: "日期属性",
  dateCertainty: "日期属性",
  due_date: "目标绝限",
  dueDate: "目标绝限",
  due_time: "具体时间",
  dueTime: "具体时间",
  start_date: "开始日期",
  startDate: "开始日期",
  status: "当前状态",
  review_status: "核对状态",
  reviewStatus: "核对状态",
  assignee: "承办人",
  window_label: "窗口/合议组",
  windowLabel: "窗口/合议组",
  next_action: "下一步动作",
  nextAction: "下一步动作",
  progress_note: "进展备注",
  progressNote: "进展备注",
  progress_pct: "推进进度",
  progressPct: "推进进度",
  stage_summary: "阶段综述",
  stageSummary: "阶段综述",
  health_status: "健康度",
  healthStatus: "健康度",
  client_visible: "客户交付可见",
  clientVisible: "客户交付可见",
  sync_feishu: "同步飞书台账",
  syncFeishu: "同步飞书台账",
  note: "操作备注",
  template_code: "程序模板",
  templateCode: "程序模板",
  anchor_date: "基准日期",
  anchorDate: "基准日期",
  category: "分类",
  detail: "详情内容",
  source_ref: "文书依据",
  sourceRef: "文书依据",
  importance: "重要程度",
};

function labelForKey(k: string): string {
  return FIELD_LABELS[k] ?? k;
}

function formatVal(v: unknown): string {
  if (v === null || v === undefined || v === "") return "—";
  if (typeof v === "boolean") return v ? "是" : "否";
  if (Array.isArray(v)) return v.join(", ");
  if (typeof v === "object") return JSON.stringify(v);
  return String(v);
}

export const ApprovalDiffCard: React.FC<Props> = ({
  approval: apr,
  onApprove,
  onReject,
  busy = false,
  onOpenMatter,
  onInspectNode,
}) => {
  const [showRawJson, setShowRawJson] = useState(false);

  const batchItems =
    apr.toolName === "pepin_add_nodes_batch" && Array.isArray((apr.args as { items?: unknown }).items)
      ? ((apr.args as { items: Array<Record<string, unknown>> }).items ?? [])
      : null;

  const isDoneNodes = apr.toolName === "pepin_done_nodes";
  const isDeleteNodes = apr.toolName === "pepin_delete_nodes";
  const isFeishuSync = apr.toolName.startsWith("feishu_sync");

  const targetNodeCodes = Array.isArray((apr.args as { node_codes?: unknown }).node_codes)
    ? ((apr.args as { node_codes: unknown[] }).node_codes ?? []).map((x) => String(x))
    : Array.isArray((apr.args as { nodeCodes?: unknown }).nodeCodes)
    ? ((apr.args as { nodeCodes: unknown[] }).nodeCodes ?? []).map((x) => String(x))
    : [];

  const beforeObj =
    apr.beforeSnapshot && typeof apr.beforeSnapshot === "object"
      ? (apr.beforeSnapshot as Record<string, unknown>)
      : null;
  const afterObj =
    apr.args && typeof apr.args === "object"
      ? (apr.args as Record<string, unknown>)
      : {};

  const diffKeys = beforeObj
    ? Array.from(new Set([...Object.keys(afterObj), ...Object.keys(beforeObj)]))
    : Object.keys(afterObj);

  const renderEntityValue = (key: string, val: unknown) => {
    const s = formatVal(val);
    if ((key === "matter_code" || key === "matterCode") && s !== "—" && onOpenMatter) {
      return (
        <button
          type="button"
          className="dl-chip dl-chip--r2 font-mono-code"
          style={{ border: 0, cursor: "pointer", padding: "0 6px", fontSize: 11 }}
          onClick={() => onOpenMatter(s)}
        >
          {s}
        </button>
      );
    }
    if ((key === "node_code" || key === "nodeCode") && s !== "—" && onInspectNode) {
      return (
        <button
          type="button"
          className="dl-chip dl-chip--r3 font-mono-code"
          style={{ border: 0, cursor: "pointer", padding: "0 6px", fontSize: 11 }}
          onClick={() => onInspectNode(s)}
        >
          {s}
        </button>
      );
    }
    return <span>{s}</span>;
  };

  return (
    <div
      style={{
        border: "2px solid var(--c-warning)",
        background: "var(--c-warning-light)",
        borderRadius: 12,
        padding: 12,
      }}
    >
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
        <span style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 700, color: "var(--c-warning)" }}>
          <ShieldAlert size={15} /> {apr.title}
        </span>
        <span
          style={{
            fontSize: 11,
            padding: "2px 7px",
            borderRadius: 99,
            background: "var(--c-bg-card)",
            color: "var(--c-warning)",
            fontWeight: 600,
          }}
        >
          {apr.riskBadge}
        </span>
      </div>

      <p style={{ margin: "6px 0 8px", fontSize: 12.5, color: "var(--c-text)" }}>
        {apr.summary}
      </p>

      {batchItems ? (
        <div style={{ background: "var(--c-bg-card)", borderRadius: 7, padding: 6, marginBottom: 8, maxHeight: 240, overflow: "auto" }}>
          <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 11.5 }}>
            <thead>
              <tr style={{ textAlign: "left", color: "var(--c-text-secondary)", borderBottom: "1px solid var(--c-border-light)" }}>
                <th style={{ padding: "4px 6px" }}>关联案件</th>
                <th style={{ padding: "4px 6px" }}>任务标题</th>
                <th style={{ padding: "4px 6px" }}>截止日</th>
                <th style={{ padding: "4px 6px" }}>性质/状态</th>
              </tr>
            </thead>
            <tbody>
              {batchItems.map((it, idx) => {
                const subMeta = [it.window_label, it.source_ref, it.next_action].filter(Boolean).join(" · ");
                return (
                <tr key={idx} style={{ borderBottom: "1px solid var(--c-border-light)" }}>
                  <td className="font-mono-code" style={{ padding: "5px 6px", fontWeight: 600, whiteSpace: "nowrap" }}>
                    {Array.isArray(it.matter_codes) ? it.matter_codes.join(", ") : String(it.matter_code || "")}
                  </td>
                  <td style={{ padding: "5px 6px" }}>
                    <div style={{ fontWeight: 500 }}>{String(it.title || "")}</div>
                    {subMeta && (
                      <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)", marginTop: 1 }}>
                        {subMeta}
                      </div>
                    )}
                  </td>
                  <td className="font-mono-code" style={{ padding: "5px 6px", whiteSpace: "nowrap" }}>
                    {String(it.due_date || "待定")}
                  </td>
                  <td style={{ padding: "5px 6px", whiteSpace: "nowrap", color: "var(--c-text-secondary)" }}>
                    {[it.node_kind, it.date_certainty, it.status].filter(Boolean).join(" · ") || "内部任务"}
                  </td>
                </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      ) : (isDoneNodes || isDeleteNodes) && targetNodeCodes.length > 0 ? (
        <div style={{ background: "var(--c-bg-card)", borderRadius: 7, padding: "8px 10px", marginBottom: 8, display: "flex", flexDirection: "column", gap: 6 }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
            <span style={{ fontSize: 11.5, fontWeight: 700, color: isDeleteNodes ? "var(--c-danger)" : "var(--c-success)" }}>
              {isDeleteNodes ? `拟删除排期节点 (${targetNodeCodes.length} 项)` : `拟办结排期节点 (${targetNodeCodes.length} 项)`}
            </span>
            {Object.prototype.hasOwnProperty.call(afterObj, "sync_feishu") && (
              <span className="dl-chip" style={{ fontSize: 10.5 }}>
                飞书同步：{afterObj.sync_feishu ? "是" : "否"}
              </span>
            )}
          </div>
          <div style={{ display: "flex", flexWrap: "wrap", gap: 5 }}>
            {targetNodeCodes.map((code) =>
              onInspectNode ? (
                <button
                  key={code}
                  type="button"
                  className={isDeleteNodes ? "dl-chip dl-chip--r1 font-mono-code" : "dl-chip dl-chip--r4 font-mono-code"}
                  style={{ border: 0, cursor: "pointer", padding: "2px 7px", fontSize: 11 }}
                  onClick={() => onInspectNode(code)}
                >
                  {code}
                </button>
              ) : (
                <span
                  key={code}
                  className={isDeleteNodes ? "dl-chip dl-chip--r1 font-mono-code" : "dl-chip dl-chip--r4 font-mono-code"}
                  style={{ padding: "2px 7px", fontSize: 11 }}
                >
                  {code}
                </span>
              )
            )}
          </div>
          {typeof afterObj.note === "string" && afterObj.note.trim() && (
            <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", borderTop: "1px solid var(--c-border-light)", paddingTop: 5 }}>
              <strong>办结备注：</strong>{afterObj.note}
            </div>
          )}
          {isDeleteNodes && (
            <div style={{ fontSize: 11, color: "var(--c-danger)" }}>
              删除后节点将从台账与日程中移除，请确认节点编码无误。
            </div>
          )}
        </div>
      ) : isFeishuSync ? (
        <div style={{ background: "var(--c-bg-card)", borderRadius: 7, padding: "8px 10px", marginBottom: 8, display: "flex", flexDirection: "column", gap: 6 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
            <span className="dl-chip dl-chip--r2" style={{ fontSize: 11, fontWeight: 700 }}>
              {apr.toolName.includes("push")
                ? "方向：本地台账 → 推送飞书"
                : apr.toolName.includes("pull")
                ? "方向：飞书多维表 → 拉取本地"
                : "飞书多维表同步操作"}
            </span>
            <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
              {apr.toolName}
            </span>
          </div>
          {diffKeys.length > 0 && (
            <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 11.5 }}>
              <tbody>
                {diffKeys.map((key) => (
                  <tr key={key} style={{ borderBottom: "1px solid var(--c-border-light)" }}>
                    <td style={{ padding: "4px 6px", fontWeight: 600, color: "var(--c-text-secondary)", width: 100, whiteSpace: "nowrap" }}>
                      {labelForKey(key)}
                    </td>
                    <td style={{ padding: "4px 6px", fontWeight: 500, wordBreak: "break-word" }}>
                      {renderEntityValue(key, afterObj[key])}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      ) : (
        <div style={{ background: "var(--c-bg-card)", borderRadius: 7, padding: "6px 8px", marginBottom: 8 }}>
          <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 11.5 }}>
            {beforeObj && (
              <thead>
                <tr style={{ textAlign: "left", color: "var(--c-text-secondary)", borderBottom: "1px solid var(--c-border-light)" }}>
                  <th style={{ padding: "4px 6px", width: 94 }}>字段</th>
                  <th style={{ padding: "4px 6px" }}>修改前</th>
                  <th style={{ padding: "4px 6px" }}>拟改为</th>
                </tr>
              </thead>
            )}
            <tbody>
              {diffKeys.map((key) => {
                const afterVal = afterObj[key];
                if (beforeObj) {
                  const beforeVal = beforeObj[key];
                  const hasAfter = Object.prototype.hasOwnProperty.call(afterObj, key);
                  const changed = hasAfter && formatVal(beforeVal) !== formatVal(afterVal);
                  return (
                    <tr
                      key={key}
                      style={{
                        borderBottom: "1px solid var(--c-border-light)",
                        background: changed ? "color-mix(in srgb, var(--c-warning-light) 35%, transparent)" : undefined,
                      }}
                    >
                      <td style={{ padding: "4px 6px", fontWeight: 600, color: "var(--c-text-secondary)", whiteSpace: "nowrap" }}>
                        {labelForKey(key)}
                      </td>
                      <td style={{ padding: "4px 6px", color: changed ? "var(--c-text-muted)" : "var(--c-text-secondary)", textDecoration: changed && beforeVal ? "line-through" : undefined }}>
                        {renderEntityValue(key, beforeVal)}
                      </td>
                      <td style={{ padding: "4px 6px", fontWeight: changed ? 700 : 400, color: changed ? "var(--c-text-heading)" : "var(--c-text-secondary)" }}>
                        {hasAfter ? renderEntityValue(key, afterVal) : "（保持不变）"}
                      </td>
                    </tr>
                  );
                }
                return (
                  <tr key={key} style={{ borderBottom: "1px solid var(--c-border-light)" }}>
                    <td style={{ padding: "4px 6px", fontWeight: 600, color: "var(--c-text-secondary)", width: 100, whiteSpace: "nowrap" }}>
                      {labelForKey(key)}
                    </td>
                    <td style={{ padding: "4px 6px", fontWeight: 500, wordBreak: "break-word" }}>
                      {renderEntityValue(key, afterVal)}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {/* Power-user Raw JSON disclosure */}
      <div style={{ marginBottom: 8 }}>
        <button
          type="button"
          className="btn-ghost"
          style={{ fontSize: 11, padding: "1px 5px", color: "var(--c-text-secondary)" }}
          onClick={() => setShowRawJson((v) => !v)}
        >
          {showRawJson ? <ChevronUp size={11} /> : <ChevronDown size={11} />}
          {showRawJson ? "收起原始参数" : "查看原始 JSON"}
        </button>
        {showRawJson && (
          <pre
            className="font-mono-code"
            style={{
              margin: "4px 0 0",
              padding: 8,
              borderRadius: 6,
              background: "var(--c-bg-card)",
              fontSize: 10.5,
              whiteSpace: "pre-wrap",
              maxHeight: 160,
              overflow: "auto",
            }}
          >
            {JSON.stringify({ before: apr.beforeSnapshot, args: apr.args }, null, 2)}
          </pre>
        )}
      </div>

      <div style={{ display: "flex", gap: 8 }}>
        <button
          type="button"
          className="btn-primary"
          disabled={busy}
          onClick={onApprove}
          style={{ flex: 1, display: "flex", alignItems: "center", justifyContent: "center", gap: 5 }}
        >
          <CheckCircle2 size={14} /> {busy ? "提交中..." : "同意执行"}
        </button>
        <button
          type="button"
          className="btn-secondary"
          disabled={busy}
          onClick={onReject}
          style={{ flex: 1, color: "var(--c-danger)", display: "flex", alignItems: "center", justifyContent: "center", gap: 5 }}
        >
          <X size={14} /> 拒绝
        </button>
      </div>
    </div>
  );
};
