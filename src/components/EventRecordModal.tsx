import React, { useEffect, useMemo, useState } from "react";
import {
  ArrowUpRight,
  CalendarPlus,
  Check,
  FileText,
  FolderOpen,
  FolderPlus,
  Paperclip,
  Sparkles,
  Star,
  Trash2,
  Wand2,
  X,
} from "lucide-react";
import { InlineQuickCaseCreator } from "./InlineQuickCaseCreator";
import { CustomSelect } from "./ui/Primitives";
import { api, localTodayYmd } from "../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { findSiblingMatters, formatShortCaseName } from "../lib/nodeSemantics";
import type { EventAiDraftPreview, Matter, ProcessEvent } from "../lib/types";

export interface EventModalPreset {
  matterCode?: string;
  eventDate?: string;
  rawText?: string;
  filePaths?: string[];
}

interface Props {
  open: boolean;
  matters: Matter[];
  initialEvent?: ProcessEvent | null;
  preset?: EventModalPreset | null;
  onClose: () => void;
  onSaved: (ev?: ProcessEvent) => void | Promise<void>;
  onMatterCreated?: (matter: Matter) => void;
  onInspectNode?: (nodeCode: string) => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold"
  ) => void;
}

const EVENT_CATEGORY_OPTIONS = [
  "送达/官文",
  "庭审纪要",
  "客户指示",
  "文书递交",
  "证据/鉴定",
  "沟通记录",
  "文书归档",
  "工作推进",
];

export const EventRecordModal: React.FC<Props> = ({
  open,
  matters,
  initialEvent,
  preset,
  onClose,
  onSaved,
  onMatterCreated,
  onInspectNode,
  onTriggerSeal,
}) => {
  const isEdit = Boolean(initialEvent);
  const { shouldRender, state } = useAnimatedPresence(open, 170);

  const [matterCode, setMatterCode] = useState("");
  const [rawInput, setRawInput] = useState("");
  const [eventDate, setEventDate] = useState(() => localTodayYmd());
  const [category, setCategory] = useState("沟通记录");
  const [importance, setImportance] = useState<"normal" | "key">("normal");
  const [title, setTitle] = useState("");
  const [detail, setDetail] = useState("");
  const [localFilePath, setLocalFilePath] = useState("");

  const [aiLoading, setAiLoading] = useState(false);
  const [preview, setPreview] = useState<EventAiDraftPreview | null>(null);
  const [alsoCreateFollowup, setAlsoCreateFollowup] = useState(true);
  const [filledBanner, setFilledBanner] = useState(false);

  const [saving, setSaving] = useState(false);
  const [promoting, setPromoting] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [error, setError] = useState("");
  const [localCreatedMatters, setLocalCreatedMatters] = useState<Matter[]>([]);
  const [selectedSiblingCodes, setSelectedSiblingCodes] = useState<string[]>([]);
  const [showQuickCase, setShowQuickCase] = useState(false);

  const allMatters = useMemo(() => {
    const map = new Map<string, Matter>();
    for (const m of localCreatedMatters) map.set(m.matterCode, m);
    for (const m of matters) {
      if (!map.has(m.matterCode)) map.set(m.matterCode, m);
    }
    return Array.from(map.values());
  }, [localCreatedMatters, matters]);

  const siblingMatters = useMemo(() => {
    if (isEdit || !matterCode) return [];
    const cur = allMatters.find((m) => m.matterCode === matterCode);
    return cur ? findSiblingMatters(cur, allMatters) : [];
  }, [isEdit, matterCode, allMatters]);

  useEffect(() => {
    if (open) {
      setShowQuickCase(false);
      setSelectedSiblingCodes([]);
    }
  }, [open]);

  useEffect(() => {
    // Keep only siblings valid for current primary matter
    setSelectedSiblingCodes((prev) =>
      prev.filter((c) => siblingMatters.some((s) => s.matterCode === c))
    );
  }, [matterCode, siblingMatters]);

  useOverlayEscape(open, onClose);

  useEffect(() => {
    if (!open) return;
    setError("");
    setPreview(null);
    setFilledBanner(false);
    setConfirmDelete(false);
    setAlsoCreateFollowup(true);

    if (initialEvent) {
      setMatterCode(initialEvent.matterCode || matters[0]?.matterCode || "");
      setEventDate(initialEvent.eventDate || localTodayYmd());
      setCategory(initialEvent.category || "沟通记录");
      setImportance(initialEvent.importance === "key" ? "key" : "normal");
      setTitle(initialEvent.title || "");
      setDetail(initialEvent.detail || "");
      setLocalFilePath(initialEvent.localFilePath || "");
      setRawInput(
        [initialEvent.title, initialEvent.detail].filter(Boolean).join("\n")
      );
    } else {
      const defMc =
        preset?.matterCode?.trim() || matters[0]?.matterCode || "";
      setMatterCode(defMc);
      setEventDate(preset?.eventDate || localTodayYmd());
      setCategory("沟通记录");
      setImportance("normal");
      setTitle("");
      setDetail("");
      setRawInput(preset?.rawText || "");
      setLocalFilePath(preset?.filePaths?.[0] || "");
    }
  }, [open, initialEvent, preset, matters]);

  if (!shouldRender) return null;

  const handlePickFile = async () => {
    try {
      const picked = await api.pickLocalPaths(false, false);
      if (picked && picked.length > 0) {
        setLocalFilePath(picked[0]);
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const handleGenerateAiPreview = async () => {
    const seed =
      rawInput.trim() ||
      [title.trim(), detail.trim()].filter(Boolean).join("\n");
    if (!seed && !localFilePath.trim()) {
      setError("请先用一两句话说明发生了什么，或关联一份文书文件。");
      return;
    }
    setAiLoading(true);
    setError("");
    try {
      const res = await api.enrichEventDraftAi({
        matterCode,
        rawText: seed,
        eventDate: eventDate || undefined,
        filePaths: localFilePath.trim() ? [localFilePath.trim()] : undefined,
      });
      setPreview(res);
    } catch (e) {
      setError(`AI 辅助整理失败：${String(e)}`);
    } finally {
      setAiLoading(false);
    }
  };

  const applyPreviewToForm = (pv: EventAiDraftPreview) => {
    if (pv.matterCode) setMatterCode(pv.matterCode);
    if (pv.eventDate) setEventDate(pv.eventDate);
    if (pv.category) setCategory(pv.category);
    setImportance(pv.importance === "key" ? "key" : "normal");
    setTitle(pv.title);
    setDetail(pv.detail);
    if (pv.localFilePath) setLocalFilePath(pv.localFilePath);
    setFilledBanner(true);
    setTimeout(() => setFilledBanner(false), 2600);
  };

  const handleCommitFromValues = async (opts: {
    mc: string;
    dt: string;
    cat: string;
    imp: "key" | "normal";
    ttl: string;
    det: string;
    filePath: string;
    followupPv?: EventAiDraftPreview | null;
  }) => {
    if (!opts.mc.trim()) {
      setError("请选择所属案件。");
      return;
    }
    if (!opts.ttl.trim()) {
      setError("请填写事件标题（或点击「AI 辅助整理」生成）。");
      return;
    }
    setSaving(true);
    setError("");
    try {
      let savedEv: ProcessEvent;
      if (initialEvent) {
        savedEv = await api.updateEvent(initialEvent.id, {
          matterCode: opts.mc,
          eventDate: opts.dt || localTodayYmd(),
          category: opts.cat,
          title: opts.ttl.trim(),
          detail: opts.det,
          importance: opts.imp,
          localFilePath: opts.filePath,
        });
        onTriggerSeal("案件事件已更新", `${savedEv.matterCode} · ${savedEv.title}`, "gold");
      } else {
        const targetMatters = Array.from(new Set([opts.mc, ...selectedSiblingCodes].filter(Boolean)));
        savedEv = await api.createEvent({
          matterCode: targetMatters[0],
          eventDate: opts.dt || localTodayYmd(),
          category: opts.cat,
          title: opts.ttl.trim(),
          detail: opts.det.trim() || undefined,
          importance: opts.imp,
          localFilePath: opts.filePath.trim() || undefined,
        });
        for (const extraMc of targetMatters.slice(1)) {
          await api.createEvent({
            matterCode: extraMc,
            eventDate: opts.dt || localTodayYmd(),
            category: opts.cat,
            title: opts.ttl.trim(),
            detail: opts.det.trim() || undefined,
            importance: opts.imp,
            localFilePath: opts.filePath.trim() || undefined,
          });
        }

        // Optional follow-up task or todo from AI preview across all target matters
        if (opts.followupPv && alsoCreateFollowup) {
          if (opts.followupPv.suggestedNodeTitle) {
            await api.createNodesBatch({
              matterCodes: targetMatters,
              template: {
                matterCode: targetMatters[0],
                title: opts.followupPv.suggestedNodeTitle,
                nodeKind: opts.followupPv.category === "送达/官文" ? "法定期限" : "内部任务",
                dateCertainty: opts.followupPv.suggestedDueDate ? "内部目标" : "预计窗口",
                startDate: opts.dt || localTodayYmd(),
                dueDate: opts.followupPv.suggestedDueDate || undefined,
                status: "未开始",
                sourceRef: `过程事件 #${savedEv.id}`,
              },
            });
          } else if (opts.followupPv.suggestedTodoTitle) {
            await api.quickTodoCreate(
              opts.followupPv.suggestedTodoTitle,
              opts.mc,
              opts.followupPv.suggestedDueDate || ""
            );
          }
        }

        onTriggerSeal(
          targetMatters.length > 1 ? `过程事件已同步记入 ${targetMatters.length} 宗案件` : "过程事件已记入案件",
          `${targetMatters.join(" / ")} · ${savedEv.title}`,
          "gold"
        );
      }

      await onSaved(savedEv);
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const handlePromoteToNode = async () => {
    if (!initialEvent || promoting) return;
    setPromoting(true);
    setError("");
    try {
      const node = await api.promoteEventToNode(
        initialEvent.id,
        eventDate || localTodayYmd(),
        category === "送达/官文" ? "法定期限" : "内部任务"
      );
      await onSaved(initialEvent);
      onTriggerSeal("已升格为正式排期节点", `${node.nodeCode} · ${node.title}`, "gold");
      onClose();
      onInspectNode?.(node.nodeCode);
    } catch (e) {
      setError(String(e));
    } finally {
      setPromoting(false);
    }
  };

  const handleDelete = async () => {
    if (!initialEvent) return;
    setSaving(true);
    setError("");
    try {
      await api.deleteEvent(initialEvent.id);
      await onSaved();
      onTriggerSeal("过程事件已删除", initialEvent.title, "oxblood");
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const matterOptions = [
    { value: "__CREATE_NEW_MATTER__", label: "＋ 自动新建案件…" },
    ...allMatters.map((m) => ({
      value: m.matterCode,
      label: `${m.matterCode} · ${m.title}`,
    })),
  ];
  const categoryOptions = Array.from(
    new Set([category, ...EVENT_CATEGORY_OPTIONS].filter(Boolean))
  ).map((c) => ({ value: c, label: c }));

  return (
    <div
      className="casy-modal-backdrop"
      data-state={state}
      onClick={onClose}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 96,
        background: "var(--c-overlay)",
        display: "flex",
        justifyContent: "center",
        alignItems: "center",
        padding: 18,
      }}
    >
      <div
        className="ui-card casy-dialog"
        data-state={state}
        onClick={(e) => e.stopPropagation()}
        style={{
          width: "min(680px, 95vw)",
          maxHeight: "90vh",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
        }}
      >
        {/* Header */}
        <div
          style={{
            padding: "13px 18px",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 10,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span
              className="dl-chip"
              style={{
                background: "color-mix(in srgb, var(--c-accent) 16%, transparent)",
                color: "var(--c-accent)",
                borderColor: "color-mix(in srgb, var(--c-accent) 34%, transparent)",
              }}
            >
              {isEdit ? "编辑过程事件" : "过程事件记录"}
            </span>
            <strong style={{ fontSize: 14.5 }}>
              {isEdit
                ? `${initialEvent?.matterCode} · ${initialEvent?.eventDate}`
                : "选择案件 · 简述经过 · AI 辅助整理"}
            </strong>
          </div>
          <button
            type="button"
            className="btn-ghost"
            style={{ padding: 5 }}
            onClick={onClose}
            aria-label="关闭窗口"
          >
            <X size={15} />
          </button>
        </div>

        {/* Scrollable Body */}
        <div
          style={{
            padding: 16,
            overflowY: "auto",
            display: "flex",
            flexDirection: "column",
            gap: 12,
          }}
        >
          {error && (
            <div
              style={{
                padding: "8px 11px",
                borderRadius: 8,
                background: "var(--c-danger-light)",
                color: "var(--c-danger)",
                fontSize: 12,
              }}
            >
              {error}
            </div>
          )}

          {/* Step 1: Select Case + Rough Description + AI Enrich */}
          <div
            className="ui-panel-subtle"
            style={{
              padding: 12,
              display: "flex",
              flexDirection: "column",
              gap: 9,
            }}
          >
            <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
              <div style={{ flex: "1 1 280px", minWidth: 200 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 4 }}>
                  <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                    所属案件
                  </span>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11, padding: "0 5px", color: "var(--c-primary)", fontWeight: 600 }}
                    onClick={() => setShowQuickCase((v) => !v)}
                  >
                    <FolderPlus size={11} /> {showQuickCase ? "收起建案" : "＋ 新建案件"}
                  </button>
                </div>
                <CustomSelect
                  width="100%"
                  value={matterCode}
                  onChange={(val) => {
                    if (val === "__CREATE_NEW_MATTER__") {
                      setShowQuickCase(true);
                      return;
                    }
                    setMatterCode(val);
                  }}
                  options={matterOptions}
                  placeholder="选择案件..."
                />
              </div>
              <div style={{ width: 150 }}>
                <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                  发生日期
                </div>
                <input
                  type="date"
                  className="input-token font-mono-code"
                  style={{ width: "100%", fontSize: 12 }}
                  value={eventDate}
                  onChange={(e) => setEventDate(e.target.value)}
                />
              </div>
            </div>

            {!isEdit && siblingMatters.length > 0 && (
              <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                <span style={{ fontSize: 11, color: "var(--c-primary)", fontWeight: 600 }}>
                  同步记入并行案：
                </span>
                {siblingMatters.map((sib) => {
                  const checked = selectedSiblingCodes.includes(sib.matterCode);
                  return (
                    <button
                      key={sib.matterCode}
                      type="button"
                      className={checked ? "pill-btn is-active" : "pill-btn"}
                      style={{ fontSize: 11, padding: "2px 8px" }}
                      onClick={() =>
                        setSelectedSiblingCodes((prev) =>
                          checked ? prev.filter((x) => x !== sib.matterCode) : [...prev, sib.matterCode]
                        )
                      }
                    >
                      {checked && <Check size={10} />}
                      {checked ? sib.matterCode : `+ ${sib.matterCode} ${formatShortCaseName(sib)}`}
                    </button>
                  );
                })}
              </div>
            )}

            {showQuickCase && (
              <InlineQuickCaseCreator
                compact
                seedText={rawInput || title}
                seedFilePaths={localFilePath ? [localFilePath] : undefined}
                defaultCreateStarterNodes={false}
                onCancel={() => setShowQuickCase(false)}
                onCreated={(res) => {
                  setLocalCreatedMatters((prev) => [res.matter, ...prev]);
                  setMatterCode(res.matter.matterCode);
                  setShowQuickCase(false);
                  setError("");
                  onMatterCreated?.(res.matter);
                }}
              />
            )}

            <div>
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  marginBottom: 4,
                  gap: 8,
                }}
              >
                <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                  简述经过（支持口语输入，可由 AI 整理标题、分类与详情）
                </span>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11.5, padding: "2px 8px" }}
                  onClick={() => void handlePickFile()}
                >
                  <Paperclip size={12} /> {localFilePath ? "更换附件" : "关联送达/文书文件"}
                </button>
              </div>
              <textarea
                className="input-token"
                rows={3}
                style={{ width: "100%", fontSize: 12.5, lineHeight: 1.5, resize: "vertical" }}
                placeholder="例如：今天收到法院电子送达的举证通知书，要求15日内提交侵权比对证据；或刚与客户法务确认和解底线方案…"
                value={rawInput}
                onChange={(e) => setRawInput(e.target.value)}
                onKeyDown={(e) => {
                  if (isImeComposing(e)) return;
                  if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                    e.preventDefault();
                    void handleGenerateAiPreview();
                  }
                }}
              />
              {localFilePath && (
                <div
                  style={{
                    marginTop: 6,
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 8,
                    padding: "4px 8px",
                    borderRadius: 6,
                    background: "var(--c-bg-page)",
                    border: "1px solid var(--c-border-light)",
                    fontSize: 11.5,
                  }}
                >
                  <span
                    className="font-mono-code"
                    style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}
                    title={localFilePath}
                  >
                    <FileText size={11} style={{ verticalAlign: "middle", marginRight: 5 }} />
                    {localFilePath}
                  </span>
                  <div style={{ display: "flex", gap: 4, flexShrink: 0 }}>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11, padding: "2px 6px" }}
                      onClick={() => void api.openLocalPath(localFilePath, false).catch(() => {})}
                    >
                      <FolderOpen size={11} /> 打开
                    </button>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11, padding: "2px 6px" }}
                      onClick={() => setLocalFilePath("")}
                    >
                      移除
                    </button>
                  </div>
                </div>
              )}
            </div>

            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <span style={{ fontSize: 11, color: "var(--c-text-muted)" }}>
                快捷键 ⌘+Enter 生成预览（未配置大模型时使用本地规则整理）
              </span>
              <button
                type="button"
                className="btn-secondary"
                style={{
                  fontSize: 12,
                  padding: "5px 11px",
                  borderColor: "color-mix(in srgb, var(--c-primary) 45%, var(--c-border))",
                  color: "var(--c-primary)",
                }}
                disabled={aiLoading}
                onClick={() => void handleGenerateAiPreview()}
              >
                <Sparkles size={13} />
                {aiLoading ? "AI 整理中…" : "AI 辅助整理"}
              </button>
            </div>
          </div>

          {/* Step 2: AI Preview Card (Preview -> Fill) */}
          {preview && (
            <div className="event-ai-preview-card">
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                  <span className="dl-chip" style={{ fontSize: 10.5 }}>
                    {preview.aiUsed ? "AI 辅助整理" : "本地规则整理"}
                  </span>
                  <span className="dl-chip" style={{ fontSize: 10.5 }}>{preview.category}</span>
                  <span className="font-mono-code" style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-primary)" }}>
                    {preview.eventDate}
                  </span>
                  {preview.importance === "key" && (
                    <span className="dl-chip dl-chip--r2" style={{ fontSize: 10.5 }}>★ 重点留痕</span>
                  )}
                </div>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11, padding: "2px 6px" }}
                  onClick={() => setPreview(null)}
                >
                  <X size={12} />
                </button>
              </div>

              <div style={{ fontSize: 13.5, fontWeight: 700, color: "var(--c-text-heading)" }}>
                {preview.title}
              </div>
              <div
                style={{
                  fontSize: 12,
                  color: "var(--c-text-secondary)",
                  lineHeight: 1.5,
                  whiteSpace: "pre-wrap",
                  padding: "7px 9px",
                  borderRadius: 7,
                  background: "var(--c-bg-card)",
                  border: "1px solid var(--c-border-light)",
                }}
              >
                {preview.detail}
              </div>

              {(preview.suggestedNodeTitle || preview.suggestedTodoTitle) && (
                <label
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 7,
                    fontSize: 11.5,
                    color: "var(--c-text-main)",
                    cursor: "pointer",
                    padding: "5px 8px",
                    borderRadius: 6,
                    background: "color-mix(in srgb, var(--c-warning-light) 35%, transparent)",
                  }}
                >
                  <input
                    type="checkbox"
                    checked={alsoCreateFollowup}
                    onChange={(e) => setAlsoCreateFollowup(e.target.checked)}
                  />
                  <span>
                    {preview.suggestedNodeTitle
                      ? `顺带创建跟进排期节点：「${preview.suggestedNodeTitle}」${preview.suggestedDueDate ? `（截止 ${preview.suggestedDueDate}）` : ""}`
                      : `顺带加入随手待办：「${preview.suggestedTodoTitle}」${preview.suggestedDueDate ? `（${preview.suggestedDueDate}）` : ""}`}
                  </span>
                </label>
              )}

              <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 12 }}
                  onClick={() => applyPreviewToForm(preview)}
                >
                  <Wand2 size={12} /> 填入表单微调
                </button>
                {!isEdit && (
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ fontSize: 12 }}
                    disabled={saving}
                    onClick={() =>
                      void handleCommitFromValues({
                        mc: preview.matterCode || matterCode,
                        dt: preview.eventDate || eventDate,
                        cat: preview.category,
                        imp: preview.importance === "key" ? "key" : "normal",
                        ttl: preview.title,
                        det: preview.detail,
                        filePath: preview.localFilePath || localFilePath,
                        followupPv: preview,
                      })
                    }
                  >
                    <Check size={12} /> {saving ? "记入中…" : "采用预览直接记入"}
                  </button>
                )}
              </div>
            </div>
          )}

          {/* Step 3: Structured Form Fields */}
          <div
            style={{
              padding: 12,
              borderRadius: 10,
              border: filledBanner
                ? "1.5px solid var(--c-primary)"
                : "1px solid var(--c-border-light)",
              background: "var(--c-bg-page)",
              display: "flex",
              flexDirection: "column",
              gap: 9,
              transition: "border-color 0.2s",
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
              <span style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)" }}>
                事件正式字段 {filledBanner && <span style={{ color: "var(--c-primary)", fontWeight: 500 }}>· 已填入预览内容，可继续修改</span>}
              </span>
              <button
                type="button"
                className={importance === "key" ? "pill-btn is-active" : "pill-btn"}
                style={{ fontSize: 11, padding: "2px 9px", display: "inline-flex", alignItems: "center", gap: 4 }}
                onClick={() => setImportance((v) => (v === "key" ? "normal" : "key"))}
              >
                <Star size={11} fill={importance === "key" ? "currentColor" : "none"} />
                {importance === "key" ? "已标重点进展" : "标为重点"}
              </button>
            </div>

            <div style={{ display: "grid", gridTemplateColumns: "150px 1fr", gap: 8, alignItems: "center" }}>
              <CustomSelect
                width="100%"
                value={category}
                onChange={setCategory}
                options={categoryOptions}
              />
              <input
                className="input-token"
                style={{ fontSize: 12.5 }}
                placeholder="规范事件标题（如：收到法院送达《举证通知书》）"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                onKeyDown={(e) => {
                  if (isImeComposing(e)) e.preventDefault();
                }}
              />
            </div>

            <textarea
              className="input-token"
              rows={4}
              style={{ width: "100%", fontSize: 12, lineHeight: 1.5, resize: "vertical" }}
              placeholder="完整过程细节、快递/案号信息、沟通要点或后续注意事项…"
              value={detail}
              onChange={(e) => setDetail(e.target.value)}
            />
          </div>
        </div>

        {/* Footer */}
        <div
          style={{
            padding: "11px 18px",
            borderTop: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 8,
            flexWrap: "wrap",
          }}
        >
          <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
            {isEdit && initialEvent && !initialEvent.nodeId && (
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5 }}
                disabled={promoting}
                onClick={() => void handlePromoteToNode()}
                title="将本条过程事件直接升格为正式排期节点"
              >
                <ArrowUpRight size={12} /> {promoting ? "升格中…" : "升格为排期节点"}
              </button>
            )}
            {isEdit && initialEvent && (
              confirmDelete ? (
                <>
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ fontSize: 11.5, background: "var(--c-danger)", borderColor: "var(--c-danger)" }}
                    disabled={saving}
                    onClick={() => void handleDelete()}
                  >
                    确认删除
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11.5 }}
                    onClick={() => setConfirmDelete(false)}
                  >
                    取消
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11.5, color: "var(--c-danger)" }}
                  onClick={() => setConfirmDelete(true)}
                >
                  <Trash2 size={12} /> 删除
                </button>
              )
            )}
          </div>

          <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
            <button type="button" className="btn-secondary" onClick={onClose}>
              取消
            </button>
            <button
              type="button"
              className="btn-primary"
              disabled={saving || !matterCode.trim()}
              onClick={() =>
                void handleCommitFromValues({
                  mc: matterCode,
                  dt: eventDate,
                  cat: category,
                  imp: importance,
                  ttl: title.trim() || rawInput.trim().split("\n")[0]?.slice(0, 32) || "",
                  det: detail.trim() || rawInput.trim(),
                  filePath: localFilePath,
                })
              }
            >
              <CalendarPlus size={13} />
              {saving ? "保存中…" : isEdit ? "保存修改" : "确认记入事件"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
