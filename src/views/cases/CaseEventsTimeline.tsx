import React, { useMemo, useState } from "react";
import {
  ArrowUpRight,
  Edit3,
  FileDown,
  FolderOpen,
  Plus,
  Search,
  Sparkles,
  Star,
  Trash2,
  X,
} from "lucide-react";
import { AiPreviewFillCard } from "../../components/AiPreviewFillCard";
import { CustomSelect } from "../../components/ui/Primitives";
import { buildFallbackEventDraftPreview } from "../../lib/aiPreviewFallback";
import { api, localTodayYmd } from "../../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../../lib/keyboard";
import type { EventAiDraftPreview, NodeItem, ProcessEvent } from "../../lib/types";

interface Props {
  matterCode: string;
  matterTitle?: string;
  events: ProcessEvent[];
  matterNodes?: NodeItem[];
  onRefreshDetail: () => Promise<void> | void;
  onMutated: () => void;
  onInspectNode: (nodeCode: string) => void;
  onEditEvent?: (ev: ProcessEvent) => void;
  onPromoteEventToNode?: (ev: ProcessEvent, dueDate?: string, nodeKind?: string) => Promise<NodeItem | void>;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

const EVENT_CATEGORIES = ["送达/官文", "沟通记录", "文书递交", "庭审纪要", "客户指示", "证据/鉴定"] as const;
const PROMOTE_KINDS = ["内部任务", "法定期限", "开庭/口审", "待客户决策"] as const;

export const CaseEventsTimeline: React.FC<Props> = ({
  matterCode,
  matterTitle,
  events,
  matterNodes = [],
  onRefreshDetail,
  onMutated,
  onInspectNode,
  onEditEvent,
  onPromoteEventToNode,
  onTriggerSeal,
}) => {
  const [catFilter, setCatFilter] = useState<string>("全部");
  const [onlyKey, setOnlyKey] = useState(false);
  const [query, setQuery] = useState("");

  // Quick-add state
  const [newCat, setNewCat] = useState<string>("沟通记录");
  const [newDate, setNewDate] = useState<string>(() => localTodayYmd());
  const [newTitle, setNewTitle] = useState("");
  const [newDetail, setNewDetail] = useState("");
  const [newImportance, setNewImportance] = useState<"normal" | "key">("normal");
  const [showDetailInput, setShowDetailInput] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [aiPreviewLoading, setAiPreviewLoading] = useState(false);
  const [aiPreview, setAiPreview] = useState<EventAiDraftPreview | null>(null);

  // Promote popover state
  const [promoteId, setPromoteId] = useState<number | null>(null);
  const [promoteDue, setPromoteDue] = useState<string>(() => localTodayYmd());
  const [promoteKind, setPromoteKind] = useState<string>("内部任务");
  const [promoting, setPromoting] = useState(false);

  useOverlayEscape(promoteId !== null, () => setPromoteId(null));

  const [exporting, setExporting] = useState(false);
  const [confirmDeleteId, setConfirmDeleteId] = useState<number | null>(null);

  const nodeById = useMemo(() => {
    const map = new Map<number, NodeItem>();
    for (const n of matterNodes) map.set(n.id, n);
    return map;
  }, [matterNodes]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return events.filter((ev) => {
      if (catFilter !== "全部" && ev.category !== catFilter) return false;
      if (onlyKey && ev.importance !== "key") return false;
      if (q) {
        const hay = `${ev.title} ${ev.detail} ${ev.category} ${ev.eventDate}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [events, catFilter, onlyKey, query]);

  const handleAdd = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newTitle.trim() || submitting) return;
    setSubmitting(true);
    try {
      await api.createEvent({
        matterCode,
        category: newCat,
        title: newTitle.trim(),
        detail: newDetail.trim() || undefined,
        eventDate: newDate || localTodayYmd(),
        importance: newImportance,
      });
      setNewTitle("");
      setNewDetail("");
      setNewImportance("normal");
      setAiPreview(null);
      setShowDetailInput(false);
      await onRefreshDetail();
      onMutated();
      onTriggerSeal("案件进展记录已保存", newCat, "gold");
    } catch (err) {
      onTriggerSeal("保存进展记录失败", String(err), "oxblood");
    } finally {
      setSubmitting(false);
    }
  };

  const handleAiPreview = async () => {
    const seed = [newTitle.trim(), newDetail.trim()].filter(Boolean).join("\n");
    if (!seed || aiPreviewLoading) {
      onTriggerSeal("请先输入简短经过", "填写进展摘要后可生成整理预览", "oxblood");
      return;
    }
    setAiPreviewLoading(true);
    try {
      const pv = await api.enrichEventDraftAi({
        matterCode,
        rawText: seed,
        eventDate: newDate || undefined,
      });
      setAiPreview(pv);
    } catch {
      const fallback = buildFallbackEventDraftPreview({
        matterCode,
        matterTitle,
        rawText: seed,
        eventDate: newDate || undefined,
      });
      setAiPreview(fallback);
    } finally {
      setAiPreviewLoading(false);
    }
  };

  const handleApplyAiPreview = () => {
    if (!aiPreview) return;
    setNewCat(aiPreview.category || "沟通记录");
    setNewDate(aiPreview.eventDate || localTodayYmd());
    setNewTitle(aiPreview.title);
    setNewDetail(aiPreview.detail);
    setNewImportance(aiPreview.importance === "key" ? "key" : "normal");
    setShowDetailInput(true);
    setAiPreview(null);
  };

  const handleToggleKey = async (ev: ProcessEvent) => {
    const next = ev.importance === "key" ? "normal" : "key";
    try {
      await api.updateEventImportance(ev.id, next);
      await onRefreshDetail();
      onMutated();
    } catch (err) {
      onTriggerSeal("标记重点失败", String(err), "oxblood");
    }
  };

  const handlePromote = async (ev: ProcessEvent) => {
    if (promoting) return;
    setPromoting(true);
    try {
      const node = onPromoteEventToNode
        ? await onPromoteEventToNode(ev, promoteDue || undefined, promoteKind)
        : await api.promoteEventToNode(ev.id, promoteDue || undefined, promoteKind);
      setPromoteId(null);
      await onRefreshDetail();
      onMutated();
      if (node) {
        onTriggerSeal("已转为正式排期节点", `${node.nodeCode} · ${node.title}`, "gold");
        onInspectNode(node.nodeCode);
      }
    } catch (err) {
      onTriggerSeal("转为正式节点失败", String(err), "oxblood");
    } finally {
      setPromoting(false);
    }
  };

  const handleDelete = async (ev: ProcessEvent) => {
    try {
      await api.deleteEvent(ev.id);
      setConfirmDeleteId(null);
      await onRefreshDetail();
      onMutated();
      onTriggerSeal("进展记录已删除", ev.title, "oxblood");
    } catch (err) {
      onTriggerSeal("删除记录失败", String(err), "oxblood");
    }
  };

  const handleExportRecords = async () => {
    if (exporting) return;
    setExporting(true);
    try {
      const res = await api.exportMatterChronicle(matterCode);
      onTriggerSeal("案件进展记录已导出", res.path, "gold");
      await api.openLocalPath(res.path, false);
    } catch (err) {
      onTriggerSeal("导出进展记录失败", String(err), "oxblood");
    } finally {
      setExporting(false);
    }
  };

  return (
    <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
      {/* Header Row */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <div style={{ fontSize: 12.5, fontWeight: 700, display: "flex", alignItems: "center", gap: 6 }}>
          <span>案件进展记录（{events.length} 条）</span>
        </div>
        <button
          type="button"
          className="btn-secondary"
          style={{ fontSize: 11.5, padding: "4px 9px" }}
          disabled={exporting}
          onClick={() => void handleExportRecords()}
          title="导出本案进展记录 HTML"
        >
          <FileDown size={12} /> {exporting ? "导出中..." : "导出进展记录"}
        </button>
      </div>

      {/* Quick Add Form */}
      <form onSubmit={handleAdd} style={{ display: "flex", flexDirection: "column", gap: 6 }}>
        <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
          <CustomSelect
            compact
            width={114}
            value={newCat}
            onChange={setNewCat}
            options={EVENT_CATEGORIES.map((v) => ({ value: v, label: v }))}
          />
          <input
            type="date"
            className="input-token font-mono-code"
            style={{ width: 128, fontSize: 11.5 }}
            value={newDate}
            onChange={(e) => setNewDate(e.target.value)}
            aria-label="事件日期"
          />
          <input
            className="input-token"
            style={{ flex: "1 1 200px", fontSize: 12.5 }}
            placeholder="记录沟通经过、送达回执或进展摘要…"
            value={newTitle}
            onChange={(e) => setNewTitle(e.target.value)}
            onKeyDown={(e) => {
              if (isImeComposing(e)) return;
            }}
          />
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "4px 8px", color: "var(--c-primary)" }}
            disabled={aiPreviewLoading || (!newTitle.trim() && !newDetail.trim())}
            onClick={() => void handleAiPreview()}
            title="整理当前内容并生成预览"
          >
            <Sparkles size={12} /> {aiPreviewLoading ? "生成中…" : "AI 整理预览"}
          </button>
          <button
            type="button"
            className="btn-ghost"
            style={{ fontSize: 11.5, padding: "4px 7px" }}
            onClick={() => setShowDetailInput((v) => !v)}
          >
            {showDetailInput ? "收起详情" : "+ 详述"}
          </button>
          <button type="submit" className="btn-primary" style={{ fontSize: 12, padding: "5px 10px" }} disabled={submitting || !newTitle.trim()}>
            <Plus size={12} /> 记录进展
          </button>
        </div>
        {aiPreview && (
          <AiPreviewFillCard
            title="进展记录整理预览"
            aiUsed={aiPreview.aiUsed}
            chips={[
              { label: aiPreview.category },
              { label: aiPreview.eventDate, tone: "accent" },
            ]}
            beforeText={newTitle.trim() || undefined}
            afterText={aiPreview.title}
            beforeLabel="原输入"
            afterLabel="建议标题"
            summaryText={aiPreview.detail || undefined}
            adoptLabel="采纳填入"
            loading={aiPreviewLoading}
            onAdopt={handleApplyAiPreview}
            onRegenerate={() => void handleAiPreview()}
            onDismiss={() => setAiPreview(null)}
          />
        )}
        {showDetailInput && (
          <textarea
            className="input-token"
            rows={2}
            style={{ fontSize: 12, resize: "vertical" }}
            placeholder="补充通话摘要、快递单号、对方表态或待办背景…"
            value={newDetail}
            onChange={(e) => setNewDetail(e.target.value)}
          />
        )}
      </form>

      {/* Filter Bar */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <div style={{ display: "flex", gap: 4, flexWrap: "wrap", alignItems: "center" }}>
          {(["全部", ...EVENT_CATEGORIES] as const).map((cat) => (
            <button
              key={cat}
              type="button"
              className={catFilter === cat ? "pill-btn is-active" : "pill-btn"}
              style={{ fontSize: 11, padding: "2px 8px" }}
              onClick={() => setCatFilter(cat)}
            >
              {cat}
            </button>
          ))}
          <button
            type="button"
            className={onlyKey ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11, padding: "2px 8px", display: "inline-flex", alignItems: "center", gap: 4 }}
            onClick={() => setOnlyKey((v) => !v)}
          >
            <Star size={10} /> 仅看重点
          </button>
        </div>
        <div style={{ position: "relative", minWidth: 160 }}>
          <Search size={11} style={{ position: "absolute", left: 8, top: 8, color: "var(--c-text-secondary)" }} />
          <input
            className="input-token"
            style={{ width: "100%", paddingLeft: 24, fontSize: 11.5, paddingTop: 3, paddingBottom: 3 }}
            placeholder="筛选纪要关键词…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
      </div>

      {/* Event Timeline Rows */}
      <div className="ui-hairline-list">
        {filtered.length === 0 ? (
          <div style={{ padding: "14px 6px", fontSize: 12, color: "var(--c-text-secondary)", textAlign: "center" }}>
            暂无匹配的沟通或过程纪要
          </div>
        ) : (
          filtered.map((ev) => {
            const isKey = ev.importance === "key";
            const promotedNode = ev.nodeId ? nodeById.get(ev.nodeId) : undefined;
            const isPromotingThis = promoteId === ev.id;
            return (
              <div
                key={ev.id}
                className="ui-hairline-row"
                style={{
                  padding: "7px 6px",
                  flexDirection: "column",
                  alignItems: "stretch",
                  gap: 6,
                  background: isKey ? "color-mix(in srgb, var(--c-warning-light) 38%, transparent)" : undefined,
                  borderLeft: isKey ? "2.5px solid var(--c-warning)" : "2.5px solid transparent",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 8 }}>
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", fontSize: 12 }}>
                      <span className="font-mono-code" style={{ color: "var(--c-primary)", fontWeight: 700 }}>
                        {ev.eventDate}
                      </span>
                      <span className="dl-chip" style={{ fontSize: 10.5, padding: "0 6px" }}>
                        {ev.category}
                      </span>
                      {isKey && (
                        <span className="dl-chip dl-chip--r2" style={{ fontSize: 10.5, padding: "0 6px" }}>
                          ★ 重点留痕
                        </span>
                      )}
                      {ev.nodeId ? (
                        promotedNode ? (
                          <button
                            type="button"
                            className="dl-chip dl-chip--r4"
                            style={{ fontSize: 10.5, padding: "0 6px", cursor: "pointer", border: 0 }}
                            onClick={() => onInspectNode(promotedNode.nodeCode)}
                            title="查看已升格的排期节点"
                          >
                            ↗ {promotedNode.nodeCode}
                          </button>
                        ) : (
                          <span className="dl-chip dl-chip--r4" style={{ fontSize: 10.5, padding: "0 6px" }}>
                            已升格节点
                          </span>
                        )
                      ) : null}
                      <span style={{ fontWeight: 600, color: "var(--c-text-heading)" }}>{ev.title}</span>
                    </div>
                    {ev.detail && (
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginTop: 3, lineHeight: 1.45, whiteSpace: "pre-wrap" }}>
                        {ev.detail}
                      </div>
                    )}
                    {ev.localFilePath && (
                      <div style={{ marginTop: 4 }}>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 11, padding: "1px 6px", color: "var(--c-primary)" }}
                          onClick={() => void api.openLocalPath(ev.localFilePath, false).catch(() => {})}
                          title={ev.localFilePath}
                        >
                          <FolderOpen size={11} /> {ev.localFilePath.split("/").pop()}
                        </button>
                      </div>
                    )}
                  </div>

                  {/* Row Actions */}
                  <div style={{ display: "flex", alignItems: "center", gap: 4, flexShrink: 0 }}>
                    {onEditEvent && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: "3px 6px", fontSize: 11 }}
                        title="编辑此事件详情"
                        onClick={() => onEditEvent(ev)}
                      >
                        <Edit3 size={11} />
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{
                        padding: "3px 6px",
                        fontSize: 11,
                        color: isKey ? "var(--c-warning)" : "var(--c-text-secondary)",
                      }}
                      title={isKey ? "取消重点留痕" : "标为重点留痕"}
                      onClick={() => void handleToggleKey(ev)}
                    >
                      <Star size={12} fill={isKey ? "currentColor" : "none"} />
                    </button>
                    {!ev.nodeId && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: "3px 6px", fontSize: 11, color: "var(--c-primary)" }}
                        title="转为正式排期节点"
                        onClick={() => {
                          if (isPromotingThis) {
                            setPromoteId(null);
                          } else {
                            setPromoteDue(ev.eventDate || localTodayYmd());
                            setPromoteKind("内部任务");
                            setPromoteId(ev.id);
                          }
                        }}
                      >
                        <ArrowUpRight size={12} /> 转为正式节点
                      </button>
                    )}
                    {confirmDeleteId === ev.id ? (
                      <>
                        <button
                          type="button"
                          className="btn-primary"
                          style={{ padding: "2px 7px", fontSize: 10.5, background: "var(--c-danger)", borderColor: "var(--c-danger)" }}
                          onClick={() => void handleDelete(ev)}
                        >
                          确认删除
                        </button>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: "2px 5px", fontSize: 10.5 }}
                          onClick={() => setConfirmDeleteId(null)}
                        >
                          取消
                        </button>
                      </>
                    ) : (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: "3px 5px", color: "var(--c-text-muted)" }}
                        title="删除日志"
                        onClick={() => setConfirmDeleteId(ev.id)}
                      >
                        <Trash2 size={11} />
                      </button>
                    )}
                  </div>
                </div>

                {/* Inline Promote Popover */}
                {isPromotingThis && (
                  <div
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 8,
                      flexWrap: "wrap",
                      padding: "7px 9px",
                      borderRadius: 7,
                      background: "var(--c-bg-page)",
                      border: "1px solid var(--c-border-strong)",
                    }}
                  >
                    <span style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-primary)" }}>
                      转为正式节点：
                    </span>
                    <input
                      type="date"
                      className="input-token font-mono-code"
                      style={{ fontSize: 11.5, padding: "3px 7px" }}
                      value={promoteDue}
                      onChange={(e) => setPromoteDue(e.target.value)}
                    />
                    <CustomSelect
                      compact
                      width={126}
                      value={promoteKind}
                      onChange={setPromoteKind}
                      options={PROMOTE_KINDS.map((k) => ({ value: k, label: k }))}
                    />
                    <button
                      type="button"
                      className="btn-primary"
                      style={{ fontSize: 11.5, padding: "3px 10px" }}
                      disabled={promoting}
                      onClick={() => void handlePromote(ev)}
                    >
                      {promoting ? "创建中..." : "确认生成节点"}
                    </button>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11.5, padding: "2px 6px" }}
                      onClick={() => setPromoteId(null)}
                    >
                      <X size={12} /> 取消
                    </button>
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
};
