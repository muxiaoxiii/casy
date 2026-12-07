import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUp,
  Calendar,
  CalendarClock,
  CheckCircle2,
  FolderPlus,
  GitBranch,
  Layers,
  ListPlus,
  MessageSquareText,
  Paperclip,
  Plus,
  Search,
  Send,
  Sparkles,
  X,
} from "lucide-react";
import { InlineQuickCaseCreator } from "./InlineQuickCaseCreator";
import { CustomSelect } from "./ui/Primitives";
import { api, localTodayYmd } from "../lib/ipc";
import { isImeComposing } from "../lib/keyboard";
import { findSiblingMatters } from "../lib/nodeSemantics";
import { isOmniPreviewStale } from "../views/dossier/dossierHelpers";
import type {
  Matter,
  QuickQueryAnswer,
  UniversalInputPreview,
  UniversalSubmitResult,
} from "../lib/types";

interface Props {
  matters: Matter[];
  defaultMatterCode?: string;
  variant: "inline" | "modal";
  autoFocus?: boolean;
  externalText?: string;
  onTextChange?: (next: string) => void;
  hasAttachedFiles?: boolean;
  attachedFilesCount?: number;
  onAttachFiles: (paths: string[]) => void;
  onOpenModalWithFiles?: (paths: string[], note?: string) => void;
  onTriggerFilesSubmit?: () => void;
  onSubmittedUniversal: (
    res: UniversalSubmitResult,
    undoFn?: () => Promise<void>
  ) => void;
  onSubmittedCourtSms: (rawSms: string) => Promise<void>;
  onOpenNewCaseIntake?: (seedText?: string) => void;
  onOpenAiDrawerWithQuery?: (query: string, matterCode?: string) => void;
  onOpenMatter?: (matterCode: string) => void;
  onOpenTaskCreate?: (preset?: {
    matterCodes?: string[];
    initialText?: string;
    mode?: "single" | "extract";
  }) => void;
  onMatterCreated?: (matter: Matter) => void;
}

const INTENT_META: Array<{
  id: "todo" | "schedule_node" | "process_event";
  label: string;
  icon: React.ComponentType<{ size?: number }>;
}> = [
  { id: "todo", label: "随手待办", icon: CheckCircle2 },
  { id: "schedule_node", label: "正式排期", icon: Calendar },
  { id: "process_event", label: "沟通动态", icon: MessageSquareText },
];

export const OmniComposer: React.FC<Props> = ({
  matters,
  defaultMatterCode,
  variant,
  autoFocus = false,
  externalText,
  onTextChange,
  hasAttachedFiles = false,
  attachedFilesCount = 0,
  onAttachFiles,
  onOpenModalWithFiles,
  onTriggerFilesSubmit,
  onSubmittedUniversal,
  onSubmittedCourtSms,
  onOpenNewCaseIntake,
  onOpenAiDrawerWithQuery,
  onOpenMatter,
  onOpenTaskCreate,
  onMatterCreated,
}) => {
  const [innerText, setInnerText] = useState("");
  const text = externalText !== undefined ? externalText : innerText;
  const setText = (next: string) => {
    setInnerText(next);
    onTextChange?.(next);
    if (!next && textareaRef.current) {
      textareaRef.current.style.height = "auto";
    }
  };

  const [preview, setPreview] = useState<UniversalInputPreview | null>(null);
  const [intentOverride, setIntentOverride] = useState<string | null>(null);
  const [matterOverride, setMatterOverride] = useState<string | null>(null);
  const [dueDateOverride, setDueDateOverride] = useState<string | null>(null);
  const [includeSiblings, setIncludeSiblings] = useState(false);
  const [aiLoading, setAiLoading] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [quickAnswer, setQuickAnswer] = useState<QuickQueryAnswer | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [localCreatedMatters, setLocalCreatedMatters] = useState<Matter[]>([]);
  const [showQuickCase, setShowQuickCase] = useState(false);

  const allMatters = useMemo(() => {
    const map = new Map<string, Matter>();
    for (const m of localCreatedMatters) map.set(m.matterCode, m);
    for (const m of matters) {
      if (!map.has(m.matterCode)) map.set(m.matterCode, m);
    }
    return Array.from(map.values());
  }, [localCreatedMatters, matters]);

  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const previewTextRef = useRef<string | null>(null);
  const previewSeqRef = useRef(0);

  useEffect(() => {
    if (autoFocus) {
      const t = window.setTimeout(() => textareaRef.current?.focus(), 40);
      return () => window.clearTimeout(t);
    }
  }, [autoFocus]);

  // Reset overrides when text is cleared
  useEffect(() => {
    if (!text.trim()) {
      previewSeqRef.current += 1;
      previewTextRef.current = null;
      setPreview(null);
      setIntentOverride(null);
      setMatterOverride(null);
      setDueDateOverride(null);
      setIncludeSiblings(false);
      setErrorMsg(null);
    }
  }, [text]);

  // Debounced < 5ms local retrieval & intent classification preview
  useEffect(() => {
    const trimmed = text.trim();
    if (!trimmed || hasAttachedFiles) {
      return;
    }
    let active = true;
    const seq = ++previewSeqRef.current;
    const handle = window.setTimeout(() => {
      api
        .pocketPreviewInput(trimmed, defaultMatterCode || undefined)
        .then((res) => {
          if (!active || seq !== previewSeqRef.current) return;
          previewTextRef.current = trimmed;
          setPreview(res);
        })
        .catch(() => {});
    }, 85);
    return () => {
      active = false;
      window.clearTimeout(handle);
    };
  }, [text, defaultMatterCode, hasAttachedFiles]);

  const effectiveIntent = intentOverride ?? preview?.intent ?? "todo";

  const effectiveMatter =
    matterOverride !== null
      ? matterOverride
      : preview?.matterCode ?? defaultMatterCode ?? "";

  const effectiveDueDate =
    dueDateOverride !== null
      ? dueDateOverride
      : preview?.dueDate || (effectiveIntent === "schedule_node" ? localTodayYmd() : "");

  const currentMatterObj = useMemo(
    () => matters.find((m) => m.matterCode === effectiveMatter) ?? null,
    [matters, effectiveMatter]
  );

  const siblings = useMemo(
    () => (currentMatterObj ? findSiblingMatters(currentMatterObj, matters) : []),
    [currentMatterObj, matters]
  );

  const handlePickFiles = async () => {
    try {
      const picked = await api.pickLocalPaths(false, true);
      if (picked.length === 0) return;
      if (variant === "inline" && onOpenModalWithFiles) {
        const note = text.trim() || undefined;
        setText("");
        onOpenModalWithFiles(picked, note);
      } else {
        onAttachFiles(picked);
      }
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleAiRefine = async () => {
    const trimmed = text.trim();
    if (!trimmed || aiLoading) return;
    setAiLoading(true);
    setErrorMsg(null);
    const seq = ++previewSeqRef.current;
    try {
      const res = await api.pocketEnrichInputAi(trimmed, defaultMatterCode || undefined);
      if (seq === previewSeqRef.current) {
        previewTextRef.current = trimmed;
        setPreview(res);
      }
      setIntentOverride(null);
      setMatterOverride(null);
      setDueDateOverride(null);
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setAiLoading(false);
    }
  };

  const handleSubmit = async () => {
    if (submitting) return;
    if (hasAttachedFiles) {
      onTriggerFilesSubmit?.();
      return;
    }
    const trimmed = text.trim();
    if (!trimmed) return;

    setSubmitting(true);
    setErrorMsg(null);
    try {
      let currentPrev = preview;
      if (!currentPrev || isOmniPreviewStale(previewTextRef.current, trimmed)) {
        const seq = ++previewSeqRef.current;
        currentPrev = await api.pocketPreviewInput(trimmed, defaultMatterCode || undefined);
        if (seq === previewSeqRef.current) {
          previewTextRef.current = trimmed;
          setPreview(currentPrev);
        }
      }
      const intentToUse = intentOverride ?? currentPrev.intent;

      if (intentToUse === "court_sms") {
        await onSubmittedCourtSms(trimmed);
        setText("");
        return;
      }

      if (intentToUse === "new_case") {
        const seed = currentPrev.detail || trimmed;
        setText("");
        onOpenNewCaseIntake?.(seed);
        return;
      }

      if (intentToUse === "ask_ai") {
        const targetMatter = matterOverride !== null ? matterOverride : currentPrev.matterCode;
        const qa = await api.pocketAnswerQuery(trimmed, targetMatter || undefined);
        setQuickAnswer(qa);
        return;
      }

      if (intentToUse === "deadline_calc" && currentPrev.deadlinePreview) {
        const targetMatter = matterOverride !== null ? matterOverride : currentPrev.matterCode;
        if (!targetMatter) {
          setErrorMsg("请先选择右侧归属案件后再一键写入排期节点");
          setSubmitting(false);
          return;
        }
        const dp = currentPrev.deadlinePreview;
        const res = await api.pocketSubmitInput({
          intent: "schedule_node",
          title: dp.suggestedTitle || currentPrev.cleanTitle,
          detail: dp.basis,
          matterCode: targetMatter,
          siblingMatterCodes: includeSiblings ? siblings.map((s) => s.matterCode) : [],
          dueDate: dueDateOverride !== null ? dueDateOverride : dp.finalDueDate,
          dueTime: "",
          nodeKind: dp.defaultNodeKind || "法定期限",
          eventCategory: "工作推进",
          pinToday: false,
          syncStageSummary: false,
        });
        setText("");
        onSubmittedUniversal(res, async () => {
          if (res.createdNodeCodes.length > 0) await api.deleteNodes(res.createdNodeCodes);
        });
        return;
      }

      const targetMatter =
        matterOverride !== null ? matterOverride : currentPrev.matterCode;
      if (
        (intentToUse === "schedule_node" || intentToUse === "process_event") &&
        !targetMatter
      ) {
        setErrorMsg("记入正式排期或沟通动态需先指定归属案件（可点选下方检索候选或切换为「随手待办」）");
        setSubmitting(false);
        return;
      }

      const siblingCodes =
        (intentToUse === "schedule_node" || intentToUse === "process_event") && includeSiblings
          ? siblings.map((s) => s.matterCode)
          : [];

      const res = await api.pocketSubmitInput({
        intent: intentToUse,
        title: currentPrev.cleanTitle || trimmed,
        detail: currentPrev.detail || "",
        matterCode: targetMatter,
        siblingMatterCodes: siblingCodes,
        dueDate: dueDateOverride !== null ? dueDateOverride : currentPrev.dueDate,
        dueTime: currentPrev.dueTime,
        nodeKind: currentPrev.nodeKind,
        eventCategory: currentPrev.eventCategory,
        pinToday: currentPrev.pinToday,
        syncStageSummary: currentPrev.syncStageSummary,
      });

      const undoFn = async () => {
        if (res.kind === "todo" && res.createdTodoId) {
          await api.quickTodoDelete(res.createdTodoId);
        } else if (res.kind === "schedule_node" && res.createdNodeCodes.length > 0) {
          await api.deleteNodes(res.createdNodeCodes);
        } else if (res.kind === "process_event" && res.createdEventId) {
          await api.deleteEvent(res.createdEventId);
        }
      };

      const canUndo =
        (res.kind === "todo" && Boolean(res.createdTodoId)) ||
        (res.kind === "schedule_node" && res.createdNodeCodes.length > 0) ||
        (res.kind === "process_event" && Boolean(res.createdEventId));

      previewSeqRef.current += 1;
      previewTextRef.current = null;
      setText("");
      onSubmittedUniversal(res, canUndo ? undoFn : undefined);
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setSubmitting(false);
    }
  };

  const handlePaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const items = Array.from(e.clipboardData?.items ?? []);
    const imgItem = items.find((it) => it.type.startsWith("image/"));
    if (!imgItem) return;
    const file = imgItem.getAsFile();
    if (!file) return;
    e.preventDefault();
    const reader = new FileReader();
    reader.onload = async () => {
      try {
        const dataUrl = String(reader.result || "");
        if (!dataUrl) return;
        const savedPath = await api.pocketSaveClipboardImage(dataUrl);
        if (variant === "inline" && onOpenModalWithFiles) {
          const note = text.trim() || undefined;
          setText("");
          onOpenModalWithFiles([savedPath], note);
        } else {
          onAttachFiles([savedPath]);
        }
      } catch (err) {
        setErrorMsg(String(err));
      }
    };
    reader.readAsDataURL(file);
  };

  const canSend = hasAttachedFiles || text.trim().length > 0;

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
      <div
        className={variant === "inline" ? "ui-card" : "ui-panel-subtle"}
        style={{
          borderRadius: 14,
          padding: "8px 10px",
          border: "1.5px solid var(--c-border-strong)",
          background: "var(--c-bg-elevated)",
          boxShadow: variant === "inline" ? "0 6px 20px rgba(0,0,0,0.06)" : undefined,
          display: "flex",
          flexDirection: "column",
          gap: 8,
        }}
      >
        <div style={{ display: "flex", alignItems: "flex-end", gap: 8 }}>
          <button
            type="button"
            className="btn-ghost"
            style={{
              padding: "6px 8px",
              borderRadius: 9,
              color: "var(--c-text-secondary)",
              flexShrink: 0,
            }}
            onClick={() => void handlePickFiles()}
            title="选择文件或文件夹加入大口袋"
          >
            <Paperclip size={16} />
          </button>

          <textarea
            ref={textareaRef}
            rows={1}
            value={text}
            onPaste={handlePaste}
            onChange={(e) => {
              setText(e.target.value);
              const el = e.currentTarget;
              el.style.height = "auto";
              el.style.height = `${Math.min(el.scrollHeight, 128)}px`;
            }}
            onKeyDown={(e) => {
              if (isImeComposing(e)) return;
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                void handleSubmit();
              }
            }}
            placeholder={
              hasAttachedFiles
                ? `补充文件备注（可选）或回车归档 ${attachedFilesCount} 份文件…`
                : "输入待办、排期、过程记录，算期限、问案件(?)或粘贴 12368 短信…"
            }
            style={{
              flex: 1,
              border: 0,
              outline: 0,
              resize: "none",
              background: "transparent",
              color: "var(--c-text)",
              fontSize: 13.5,
              lineHeight: 1.5,
              padding: "4px 2px",
              minHeight: 28,
              maxHeight: 128,
              fontFamily: "inherit",
            }}
          />

          <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
            {!hasAttachedFiles && onOpenTaskCreate && (
              <button
                type="button"
                className="btn-ghost"
                onClick={() => {
                  const trimmed = text.trim();
                  const isMulti = trimmed.includes("\n") || trimmed.length > 72;
                  onOpenTaskCreate({
                    matterCodes: defaultMatterCode ? [defaultMatterCode] : undefined,
                    initialText: trimmed || undefined,
                    mode: isMulti ? "extract" : "single",
                  });
                }}
                style={{ fontSize: 11.5, padding: "4px 8px", color: "var(--c-text-secondary)" }}
                title="打开结构化新建任务 / 粘贴邮件批量拆多条任务窗口 (⌘N)"
              >
                <ListPlus size={13} /> {text.includes("\n") || text.trim().length > 60 ? "拆多条任务" : "完整建任务"}
              </button>
            )}
            {!hasAttachedFiles && text.trim().length > 0 && (
              <button
                type="button"
                className="btn-ghost"
                disabled={aiLoading || submitting}
                onClick={() => void handleAiRefine()}
                style={{ fontSize: 11.5, padding: "4px 8px", color: "var(--c-primary)" }}
                title="AI 辅助识别意图、案号与日期"
              >
                <Sparkles size={13} /> {aiLoading ? "解析中" : "AI"}
              </button>
            )}
            <button
              type="button"
              onClick={() => void handleSubmit()}
              disabled={!canSend || submitting}
              style={{
                width: 30,
                height: 30,
                borderRadius: 99,
                border: 0,
                display: "grid",
                placeItems: "center",
                cursor: canSend && !submitting ? "pointer" : "default",
                background: canSend ? "var(--c-primary)" : "var(--c-bg-subtle)",
                color: canSend ? "var(--c-primary-contrast)" : "var(--c-text-secondary)",
                transition: "background 0.15s ease",
              }}
              title={hasAttachedFiles ? "确认归档所选文件" : "回车立即收纳 (Enter)"}
            >
              <ArrowUp size={15} />
            </button>
          </div>
        </div>

        {/* Dynamic Live Retrieval & Intent Strip (Only shows while typing text without files) */}
        {!hasAttachedFiles && text.trim().length > 0 && preview && (
          <div
            style={{
              paddingTop: 6,
              borderTop: "1px dashed var(--c-border-light)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 8,
              flexWrap: "wrap",
              fontSize: 11.5,
            }}
          >
            {effectiveIntent === "court_sms" ? (
              <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", flex: 1 }}>
                <span className="dl-chip dl-chip--r4" style={{ fontSize: 11 }}>
                  <Send size={11} /> 12368 电子送达短信 · 回车后台自动取件
                </span>
                {preview.matterCode && (
                  <span className="font-mono-code" style={{ fontWeight: 700, color: "var(--c-primary)" }}>
                    关联 {preview.matterCode}
                  </span>
                )}
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11, padding: "2px 6px" }}
                  onClick={() => setIntentOverride("todo")}
                >
                  改为普通待办
                </button>
              </div>
            ) : effectiveIntent === "new_case" ? (
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flex: 1, flexWrap: "wrap" }}>
                <span className="dl-chip dl-chip--r3" style={{ fontSize: 11 }}>
                  <FolderPlus size={11} /> {preview.summaryBadge}
                </span>
                <div style={{ display: "flex", gap: 6 }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11, padding: "2px 6px" }}
                    onClick={() => setIntentOverride("todo")}
                  >
                    改为普通待办
                  </button>
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ fontSize: 11.5, padding: "3px 9px" }}
                    onClick={() => void handleSubmit()}
                  >
                    打开一屏立案向导 →
                  </button>
                </div>
              </div>
            ) : effectiveIntent === "deadline_calc" && preview.deadlinePreview ? (
              <div style={{ display: "flex", flexDirection: "column", gap: 6, flex: 1 }}>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                    <span className="dl-chip dl-chip--r3" style={{ fontSize: 11 }}>
                      <CalendarClock size={11} /> {preview.deadlinePreview.ruleLabel}
                    </span>
                    <span style={{ fontSize: 12 }}>
                      起算 <strong className="font-mono-code">{preview.deadlinePreview.baseDate}</strong> → 法定届满{" "}
                      <strong className="font-mono-code" style={{ color: "var(--c-primary)", fontSize: 13 }}>
                        {preview.deadlinePreview.finalDueDate}
                      </strong>
                    </span>
                    {preview.deadlinePreview.extendedReasons.length > 0 && (
                      <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                        ({preview.deadlinePreview.extendedReasons.join(" / ")})
                      </span>
                    )}
                  </div>
                  <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                    <CustomSelect
                      compact
                      width={170}
                      value={effectiveMatter}
                      onChange={(val) => {
                        if (val === "__CREATE_NEW_MATTER__") {
                          setShowQuickCase(true);
                          return;
                        }
                        setMatterOverride(val);
                      }}
                      placeholder="选择案件建入排期…"
                      options={[
                        { value: "", label: "选择案件建入排期…" },
                        { value: "__CREATE_NEW_MATTER__", label: "＋ 自动新建案件…" },
                        ...allMatters.map((m) => ({
                          value: m.matterCode,
                          label: m.matterCode,
                          sublabel: m.clientGroup,
                        })),
                      ]}
                    />
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11, padding: "2px 6px", color: "var(--c-primary)", fontWeight: 600 }}
                      onClick={() => setShowQuickCase((v) => !v)}
                    >
                      <FolderPlus size={11} /> 新建案件
                    </button>
                    <button
                      type="button"
                      className="btn-primary"
                      style={{ fontSize: 11.5, padding: "3px 9px" }}
                      disabled={submitting || !effectiveMatter}
                      onClick={() => void handleSubmit()}
                    >
                      <Plus size={11} /> 建入排期
                    </button>
                  </div>
                </div>
                <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                  依据：{preview.deadlinePreview.basis}
                </div>
              </div>
            ) : effectiveIntent === "ask_ai" ? (
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flex: 1, flexWrap: "wrap" }}>
                <span className="dl-chip dl-chip--r2" style={{ fontSize: 11 }}>
                  <Sparkles size={11} /> {preview.summaryBadge}
                </span>
                <div style={{ display: "flex", gap: 6 }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11, padding: "2px 6px" }}
                    onClick={() => setIntentOverride("todo")}
                  >
                    改为待办/排期
                  </button>
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ fontSize: 11.5, padding: "3px 9px" }}
                    disabled={submitting}
                    onClick={() => void handleSubmit()}
                  >
                    {submitting ? "检索中…" : "回车秒答"}
                  </button>
                </div>
              </div>
            ) : (
              <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", flex: 1 }}>
                {/* Intent selector pills */}
                <div style={{ display: "inline-flex", gap: 3, background: "var(--c-bg-subtle)", padding: 2, borderRadius: 8 }}>
                  {INTENT_META.map((item) => {
                    const Icon = item.icon;
                    const active = effectiveIntent === item.id;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        onClick={() => setIntentOverride(item.id)}
                        style={{
                          border: 0,
                          borderRadius: 6,
                          padding: "2px 7px",
                          fontSize: 11,
                          cursor: "pointer",
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 4,
                          background: active ? "var(--c-bg-elevated)" : "transparent",
                          color: active ? "var(--c-primary)" : "var(--c-text-secondary)",
                          fontWeight: active ? 700 : 500,
                          boxShadow: active ? "0 1px 3px rgba(0,0,0,0.08)" : undefined,
                        }}
                      >
                        <Icon size={11} /> {item.label}
                      </button>
                    );
                  })}
                </div>

                {/* Candidate matter retrieval chips */}
                {preview.candidateMatters.length > 0 && (
                  <div style={{ display: "inline-flex", alignItems: "center", gap: 4, flexWrap: "wrap" }}>
                    <Search size={11} style={{ color: "var(--c-primary)" }} />
                    {preview.candidateMatters.slice(0, 3).map((cand) => {
                      const active = effectiveMatter === cand.matterCode;
                      const topHit = cand.hits[0];
                      return (
                        <button
                          key={cand.matterCode}
                          type="button"
                          onClick={() =>
                            setMatterOverride(active ? "" : cand.matterCode)
                          }
                          title={
                            topHit
                              ? `${cand.matterTitle} · 命中 [${topHit.source}: ${topHit.matchedClue}] ${topHit.snippet}`
                              : cand.matterTitle
                          }
                          className={active ? "pill-btn is-active" : "pill-btn"}
                          style={{ fontSize: 11, padding: "2px 7px" }}
                        >
                          <span className="font-mono-code" style={{ fontWeight: 700 }}>
                            {cand.matterCode}
                          </span>
                          {topHit && (
                            <span style={{ opacity: 0.78 }}>
                              · {topHit.source}:{topHit.matchedClue}
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                )}

                {/* Always allow full matter selector */}
                <CustomSelect
                  compact
                  width={165}
                  value={effectiveMatter}
                  onChange={(val) => {
                    if (val === "__CREATE_NEW_MATTER__") {
                      setShowQuickCase(true);
                      return;
                    }
                    setMatterOverride(val);
                  }}
                  options={[
                    { value: "", label: "不关联案件（通用）" },
                    { value: "__CREATE_NEW_MATTER__", label: "＋ 自动新建案件…" },
                    ...allMatters.map((m) => ({
                      value: m.matterCode,
                      label: m.matterCode,
                      sublabel: m.clientGroup,
                    })),
                  ]}
                />
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 11, padding: "2px 6px", color: "var(--c-primary)", fontWeight: 600 }}
                  onClick={() => setShowQuickCase((v) => !v)}
                >
                  <FolderPlus size={11} /> {showQuickCase ? "收起建案" : "＋ 建案"}
                </button>

                {(effectiveDueDate || effectiveIntent === "schedule_node") && (
                  <input
                    type="date"
                    className="input-token font-mono-code"
                    style={{ fontSize: 11, padding: "1px 6px", width: 122 }}
                    value={effectiveDueDate}
                    onChange={(e) => setDueDateOverride(e.target.value)}
                  />
                )}
                {preview.dueTime && (
                  <span className="font-mono-code" style={{ color: "var(--c-text-secondary)" }}>
                    {preview.dueTime}
                  </span>
                )}

                {(effectiveIntent === "schedule_node" ||
                  effectiveIntent === "process_event" ||
                  effectiveIntent === "deadline_calc") &&
                  siblings.length > 0 && (
                    <button
                      type="button"
                      className={includeSiblings ? "pill-btn is-active" : "pill-btn"}
                      style={{ fontSize: 11, padding: "2px 8px" }}
                      onClick={() => setIncludeSiblings((v) => !v)}
                      title={`同时写入关联并行案：${siblings.map((s) => s.matterCode).join(" / ")}`}
                    >
                      <Layers size={11} />
                      {includeSiblings
                        ? `已并选 ${siblings.map((s) => s.matterCode).join(" / ")}`
                        : `+ 并选 ${siblings.map((s) => s.matterCode).join("/")}`}
                    </button>
                  )}
              </div>
            )}

            <span style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
              <GitBranch size={10} style={{ verticalAlign: "middle" }} /> 回车收录
            </span>
          </div>
        )}
      </div>

      {showQuickCase && (
        <div style={{ marginTop: 6 }}>
          <InlineQuickCaseCreator
            compact
            seedText={text}
            defaultCreateStarterNodes={false}
            onCancel={() => setShowQuickCase(false)}
            onCreated={(res) => {
              setLocalCreatedMatters((prev) => [res.matter, ...prev]);
              setMatterOverride(res.matter.matterCode);
              setShowQuickCase(false);
              onMatterCreated?.(res.matter);
            }}
          />
        </div>
      )}

      {quickAnswer && (
        <div
          className="ui-panel-subtle"
          style={{
            padding: "10px 12px",
            display: "flex",
            flexDirection: "column",
            gap: 6,
            border: "1px solid var(--c-primary)",
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
            <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-primary)", display: "flex", alignItems: "center", gap: 5 }}>
              <Sparkles size={13} /> 即时案卷检索答复 {quickAnswer.aiUsed ? "(AI 综合)" : "(台账实录)"}
            </div>
            <div style={{ display: "flex", gap: 6 }}>
              {onOpenAiDrawerWithQuery && (
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11, padding: "2px 8px" }}
                  onClick={() => {
                    onOpenAiDrawerWithQuery(
                      quickAnswer.query,
                      quickAnswer.relatedMatters[0]?.matterCode
                    );
                    setQuickAnswer(null);
                  }}
                >
                  继续深聊 (⌘J)
                </button>
              )}
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: 2 }}
                onClick={() => setQuickAnswer(null)}
              >
                <X size={13} />
              </button>
            </div>
          </div>
          <div style={{ fontSize: 12.5, lineHeight: 1.65, whiteSpace: "pre-wrap" }}>
            {quickAnswer.answer}
          </div>
          {quickAnswer.relatedMatters.length > 0 && (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                flexWrap: "wrap",
                paddingTop: 6,
                borderTop: "1px dashed var(--c-border-light)",
              }}
            >
              <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>关联案件：</span>
              {quickAnswer.relatedMatters.map((rm) => (
                <button
                  key={rm.matterCode}
                  type="button"
                  className="pill-btn"
                  style={{ fontSize: 11, padding: "2px 8px" }}
                  title={
                    onOpenMatter
                      ? `跳转到案件 ${rm.matterCode}（${rm.matterTitle}）`
                      : `设为关联案件 ${rm.matterCode}（${rm.matterTitle}）`
                  }
                  onClick={() => {
                    if (onOpenMatter) {
                      onOpenMatter(rm.matterCode);
                    } else {
                      setMatterOverride(rm.matterCode);
                    }
                  }}
                >
                  <span className="font-mono-code" style={{ fontWeight: 700 }}>
                    {rm.matterCode}
                  </span>
                  {rm.matterTitle && (
                    <span style={{ opacity: 0.8 }}> · {rm.matterTitle.slice(0, 14)}</span>
                  )}
                </button>
              ))}
            </div>
          )}
        </div>
      )}

      {errorMsg && (
        <div style={{ fontSize: 11.5, color: "var(--c-danger)", paddingLeft: 6 }}>
          {errorMsg}
        </div>
      )}
    </div>
  );
};
