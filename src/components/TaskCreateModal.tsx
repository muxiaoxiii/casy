import React, { useEffect, useMemo, useState } from "react";
import {
  Check,
  CheckCircle2,
  FolderPlus,
  ListPlus,
  Plus,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { api, localTodayYmd } from "../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import {
  addCalendarDays,
  findSameClientActiveMatters,
  findSiblingMatters,
  formatShortCaseName,
} from "../lib/nodeSemantics";
import type { ExtractedTaskDraft, Matter, NodeItem } from "../lib/types";
import { resolveTaskCreateInitialState } from "../views/schedule/scheduleHelpers";
import { InlineQuickCaseCreator } from "./InlineQuickCaseCreator";
import { CustomSelect } from "./ui/Primitives";

export interface TaskCreatePreset {
  matterCodes?: string[];
  dueDate?: string;
  startDate?: string;
  status?: string;
  initialText?: string;
  mode?: "single" | "extract";
}

interface Props {
  open: boolean;
  matters: Matter[];
  preset?: TaskCreatePreset | null;
  onClose: () => void;
  onCreated: (createdNodes: NodeItem[]) => void;
  onMatterCreated?: (matter: Matter) => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

interface EditableExtractedDraft extends ExtractedTaskDraft {
  id: string;
  checked: boolean;
}

const STATUS_PILLS = ["未开始", "进行中", "待客户确认", "待召开", "待核验"] as const;
const KIND_OPTIONS = ["内部任务", "待客户决策", "法定期限", "开庭/口审", "待澄清事项", "WBS工作项"];
const CERTAINTY_OPTIONS = ["正式日期", "客户约定", "内部目标", "预计窗口", "期限待核", "待通知"];

function nextMondayYmd(todayYmd: string): string {
  const d = new Date(`${todayYmd}T00:00:00`);
  const dow = d.getDay(); // 0=Sun,1=Mon...
  const add = dow === 0 ? 1 : 8 - dow;
  return addCalendarDays(todayYmd, add);
}

export const TaskCreateModal: React.FC<Props> = ({
  open,
  matters,
  preset,
  onClose,
  onCreated,
  onMatterCreated,
  onTriggerSeal,
}) => {
  const today = localTodayYmd();
  const [mode, setMode] = useState<"single" | "extract">("single");
  const { shouldRender, state } = useAnimatedPresence(open, 170);

  // Single task state
  const [selectedMatters, setSelectedMatters] = useState<string[]>([]);
  const [matterSearch, setMatterSearch] = useState("");
  const [title, setTitle] = useState("");
  const [status, setStatus] = useState<string>("进行中");
  const [nodeKind, setNodeKind] = useState<string>("内部任务");
  const [dateCertainty, setDateCertainty] = useState<string>("正式日期");
  const [startDate, setStartDate] = useState<string>(today);
  const [dueDate, setDueDate] = useState<string>("");
  const [windowLabel, setWindowLabel] = useState("");
  const [nextAction, setNextAction] = useState("");
  const [assignee, setAssignee] = useState("");
  const [clientVisible, setClientVisible] = useState(true);
  const [savingSingle, setSavingSingle] = useState(false);

  // Extract-from-email state
  const [rawText, setRawText] = useState("");
  const [extracting, setExtracting] = useState(false);
  const [drafts, setDrafts] = useState<EditableExtractedDraft[]>([]);
  const [savingBatch, setSavingBatch] = useState(false);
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

  useOverlayEscape(open, onClose);

  useEffect(() => {
    if (!open) return;
    setErrorMsg(null);
    setShowQuickCase(false);
    const initial = resolveTaskCreateInitialState(preset, matters);
    setSelectedMatters(initial.selectedMatters);
    setMatterSearch("");
    setMode(initial.mode);
    setTitle(initial.title);
    setStatus(preset?.status || "进行中");
    setNodeKind("内部任务");
    setDateCertainty(initial.dateCertainty);
    setStartDate(preset?.startDate || today);
    setDueDate(preset?.dueDate || "");
    setWindowLabel("");
    setNextAction("");
    setAssignee("");
    setClientVisible(true);
    setRawText(initial.rawText);
    setDrafts([]);
  }, [open, preset, today, matters]);

  const filteredMatters = useMemo(() => {
    const q = matterSearch.trim().toLowerCase();
    return allMatters.filter(
      (m) =>
        !q ||
        `${m.matterCode} ${m.clientGroup} ${m.title} ${m.docketNo}`.toLowerCase().includes(q)
    );
  }, [allMatters, matterSearch]);

  const toggleMatter = (mc: string) => {
    setSelectedMatters((prev) =>
      prev.includes(mc) ? prev.filter((x) => x !== mc) : [...prev, mc]
    );
  };

  const companionSuggestions = useMemo(() => {
    const selectedSet = new Set(selectedMatters);
    const primary = allMatters.find((m) => selectedSet.has(m.matterCode));
    if (!primary) return { siblings: [] as Matter[], sameClient: [] as Matter[] };
    const siblings = findSiblingMatters(primary, allMatters).filter(
      (m) => !selectedSet.has(m.matterCode)
    );
    const sibSet = new Set(siblings.map((s) => s.matterCode));
    const sameClient = findSameClientActiveMatters(primary, allMatters, selectedSet).filter(
      (m) => !sibSet.has(m.matterCode)
    );
    return { siblings, sameClient };
  }, [allMatters, selectedMatters]);

  if (!shouldRender) return null;

  const handleSaveSingle = async () => {
    const cleanTitle = title.trim();
    if (!cleanTitle) {
      setErrorMsg("请填写任务标题");
      return;
    }
    if (selectedMatters.length === 0) {
      setErrorMsg("请至少选择 1 个关联案件");
      return;
    }
    setSavingSingle(true);
    setErrorMsg(null);
    try {
      const created = await api.createNodesBatch({
        matterCodes: selectedMatters,
        template: {
          matterCode: selectedMatters[0],
          title: cleanTitle,
          nodeKind,
          dateCertainty: dueDate.trim() ? dateCertainty : "待通知",
          startDate: startDate.trim() || undefined,
          dueDate: dueDate.trim() || undefined,
          windowLabel: windowLabel.trim() || undefined,
          status,
          assignee: assignee.trim() || undefined,
          nextAction: nextAction.trim() || undefined,
          reviewStatus: "✅ 已核对",
          clientVisible,
        },
      });
      onCreated(created);
      onTriggerSeal(
        `已新建 ${created.length} 条案件任务`,
        `${selectedMatters.join("、")} · ${cleanTitle}`,
        "gold"
      );
      onClose();
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setSavingSingle(false);
    }
  };

  const handleExtract = async (textOverride?: string) => {
    const txt = (textOverride ?? rawText).trim();
    if (!txt) {
      setErrorMsg("请先粘贴邮件、会议纪要或待办原文");
      return;
    }
    setExtracting(true);
    setErrorMsg(null);
    try {
      const res = await api.extractTasksFromText(txt, selectedMatters);
      setDrafts(
        res.map((it, idx) => ({
          ...it,
          matterCodes: it.matterCodes.length > 0 ? it.matterCodes : selectedMatters,
          id: `draft-${Date.now()}-${idx}`,
          checked: true,
        }))
      );
      if (res.length === 0) {
        setErrorMsg("未能识别明确的任务条目，可点击下方「+ 手动加一行」自行补充。");
      }
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setExtracting(false);
    }
  };

  const checkedDrafts = drafts.filter((d) => d.checked && d.title.trim() && d.matterCodes.length > 0);
  const totalExpandedCount = checkedDrafts.reduce((acc, d) => acc + d.matterCodes.length, 0);

  const handleCommitBatch = async () => {
    if (checkedDrafts.length === 0) {
      setErrorMsg("请至少勾选 1 条包含标题与关联案件的任务");
      return;
    }
    setSavingBatch(true);
    setErrorMsg(null);
    try {
      const allCreated: NodeItem[] = [];
      for (const d of checkedDrafts) {
        const res = await api.createNodesBatch({
          matterCodes: d.matterCodes,
          template: {
            matterCode: d.matterCodes[0],
            title: d.title.trim(),
            nodeKind: d.nodeKind || "内部任务",
            dateCertainty: d.dueDate.trim() ? d.dateCertainty || "客户约定" : "待通知",
            startDate: d.startDate.trim() || today,
            dueDate: d.dueDate.trim() || undefined,
            windowLabel: d.windowLabel.trim() || undefined,
            status: d.status || "进行中",
            nextAction: d.nextAction.trim() || undefined,
            sourceRef: d.sourceRef.trim() || "邮件/纪要批量拆解",
            reviewStatus: "✅ 已核对",
            clientVisible: true,
          },
        });
        allCreated.push(...res);
      }
      onCreated(allCreated);
      onTriggerSeal(
        `批量新增 ${allCreated.length} 条任务成功`,
        `涵盖 ${Array.from(new Set(allCreated.map((n) => n.matterCode))).join("、")}`,
        "gold"
      );
      onClose();
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setSavingBatch(false);
    }
  };

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      onClick={onClose}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 112,
        background: "var(--c-overlay)",
        backdropFilter: "blur(5px)",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        padding: 18,
      }}
    >
      <div
        className="ui-card casy-dialog"
        data-state={state}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (isImeComposing(e)) return;
          if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
            e.preventDefault();
            if (mode === "single") {
              void handleSaveSingle();
            } else if (totalExpandedCount > 0) {
              void handleCommitBatch();
            } else if (rawText.trim()) {
              void handleExtract();
            }
          }
        }}
        style={{
          width: "min(920px, 95vw)",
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
            background: "var(--c-bg-sidebar)",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
            <span style={{ display: "inline-flex", alignItems: "center", gap: 6, fontWeight: 700, fontSize: 15 }}>
              <ListPlus size={16} style={{ color: "var(--c-primary)" }} />
              新建正式节点
            </span>
            <div className="seg-tabs">
              <button
                type="button"
                className={`seg-tab ${mode === "single" ? "is-active" : ""}`}
                onClick={() => setMode("single")}
              >
                单条新建
              </button>
              <button
                type="button"
                className={`seg-tab ${mode === "extract" ? "is-active" : ""}`}
                onClick={() => setMode("extract")}
              >
                <Sparkles size={12} style={{ marginRight: 4 }} />
                文本批量拆解
              </button>
            </div>
          </div>
          <button type="button" className="btn-ghost" onClick={onClose} aria-label="关闭">
            <X size={16} />
          </button>
        </div>

        {/* Body */}
        <div style={{ flex: 1, overflowY: "auto", padding: 18, display: "flex", flexDirection: "column", gap: 14 }}>
          {errorMsg && (
            <div style={{ padding: "8px 12px", borderRadius: 8, background: "var(--c-danger-light)", color: "var(--c-danger)", fontSize: 12.5 }}>
              {errorMsg}
            </div>
          )}

          {/* Target Matter Multi-Picker (shared) */}
          <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <span style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)" }}>
                目标案件（支持同时多选并行案件，已选 {selectedMatters.length} 宗）
              </span>
              <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5, padding: "4px 9px" }}
                  onClick={() => setShowQuickCase((v) => !v)}
                >
                  <FolderPlus size={12} /> {showQuickCase ? "收起新建" : "＋ 自动新建案件"}
                </button>
                <input
                  className="input-token"
                  style={{ width: 210, fontSize: 11.5, padding: "4px 8px" }}
                  placeholder="筛选案号 / 客户 / 名称..."
                  value={matterSearch}
                  onChange={(e) => setMatterSearch(e.target.value)}
                />
              </div>
            </div>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap", maxHeight: 110, overflowY: "auto" }}>
              {filteredMatters.map((m) => {
                const picked = selectedMatters.includes(m.matterCode);
                return (
                  <button
                    key={m.matterCode}
                    type="button"
                    className={picked ? "pill-btn is-active" : "pill-btn"}
                    style={{ fontSize: 11.5, padding: "4px 9px" }}
                    onClick={() => toggleMatter(m.matterCode)}
                    title={`${m.matterCode} · ${m.title}`}
                  >
                    {picked && <Check size={11} />}
                    <span>{formatShortCaseName(m)}</span>
                    <span className="font-mono-code" style={{ opacity: 0.72, fontSize: 10.5 }}>
                      {m.matterCode}
                    </span>
                  </button>
                );
              })}
            </div>
            {(companionSuggestions.siblings.length > 0 || companionSuggestions.sameClient.length > 0) && (
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 6,
                  flexWrap: "wrap",
                  paddingTop: 4,
                  borderTop: "1px dashed var(--c-border-light)",
                }}
              >
                <span style={{ fontSize: 11, fontWeight: 600, color: "var(--c-primary)" }}>
                  ⚡ 并选关联案：
                </span>
                {companionSuggestions.siblings.length > 0 && (
                  <button
                    type="button"
                    className="pill-btn"
                    style={{
                      fontSize: 11,
                      padding: "2px 8px",
                      borderColor: "var(--c-primary)",
                      color: "var(--c-primary)",
                      fontWeight: 600,
                    }}
                    onClick={() =>
                      setSelectedMatters((prev) =>
                        Array.from(
                          new Set([
                            ...prev,
                            ...companionSuggestions.siblings.map((s) => s.matterCode),
                          ])
                        )
                      )
                    }
                  >
                    + 并行关联案 ({companionSuggestions.siblings.map((s) => s.matterCode).join(" / ")})
                  </button>
                )}
                {companionSuggestions.siblings.slice(0, 4).map((s) => (
                  <button
                    key={`sib-${s.matterCode}`}
                    type="button"
                    className="pill-btn"
                    style={{ fontSize: 10.5, padding: "2px 7px" }}
                    onClick={() => toggleMatter(s.matterCode)}
                  >
                    + {s.matterCode} {formatShortCaseName(s)}
                  </button>
                ))}
                {companionSuggestions.sameClient.length > 0 && (
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 10.5, padding: "2px 6px", color: "var(--c-text-secondary)" }}
                    onClick={() =>
                      setSelectedMatters((prev) =>
                        Array.from(
                          new Set([
                            ...prev,
                            ...companionSuggestions.siblings.map((s) => s.matterCode),
                            ...companionSuggestions.sameClient.map((s) => s.matterCode),
                          ])
                        )
                      )
                    }
                  >
                    + 同客户全部 ({selectedMatters.length + companionSuggestions.siblings.length + companionSuggestions.sameClient.length}案)
                  </button>
                )}
              </div>
            )}
            {showQuickCase && (
              <InlineQuickCaseCreator
                compact
                seedText={mode === "extract" ? rawText : title}
                defaultCreateStarterNodes={false}
                onCancel={() => setShowQuickCase(false)}
                onCreated={(res) => {
                  setLocalCreatedMatters((prev) => [res.matter, ...prev]);
                  setSelectedMatters((prev) =>
                    prev.includes(res.matter.matterCode) ? prev : [...prev, res.matter.matterCode]
                  );
                  setDrafts((prev) =>
                    prev.map((d) =>
                      d.matterCodes.length === 0 ? { ...d, matterCodes: [res.matter.matterCode] } : d
                    )
                  );
                  setShowQuickCase(false);
                  setErrorMsg(null);
                  onMatterCreated?.(res.matter);
                }}
              />
            )}
          </div>

          {mode === "single" ? (
            <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
              <div>
                <div style={{ fontSize: 12, fontWeight: 600, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                  任务标题 *
                </div>
                <input
                  className="input-token"
                  style={{ width: "100%", fontSize: 13.5, fontWeight: 600 }}
                  placeholder="如：向法院提交《司法鉴定方案》 / 跟进客户确认补充检测意见"
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  onKeyDown={(e) => {
                    if (isImeComposing(e)) return;
                    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                      e.preventDefault();
                      void handleSaveSingle();
                    }
                  }}
                />
              </div>

              <div>
                <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginBottom: 5 }}>任务状态</div>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  {STATUS_PILLS.map((st) => (
                    <button
                      key={st}
                      type="button"
                      className={status === st ? "pill-btn is-active" : "pill-btn"}
                      onClick={() => setStatus(st)}
                    >
                      {st}
                    </button>
                  ))}
                </div>
              </div>

              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr 1fr", gap: 10 }}>
                <div>
                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>节点性质</div>
                  <CustomSelect
                    compact
                    width="100%"
                    value={nodeKind}
                    onChange={setNodeKind}
                    options={KIND_OPTIONS.map((v) => ({ value: v, label: v }))}
                  />
                </div>
                <div>
                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>日期口径</div>
                  <CustomSelect
                    compact
                    width="100%"
                    value={dateCertainty}
                    onChange={setDateCertainty}
                    options={CERTAINTY_OPTIONS.map((v) => ({ value: v, label: v }))}
                  />
                </div>
                <div>
                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>开始日期</div>
                  <input
                    type="date"
                    className="input-token"
                    style={{ width: "100%", fontSize: 12 }}
                    value={startDate}
                    onChange={(e) => setStartDate(e.target.value)}
                  />
                </div>
                <div>
                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>截止 / 排期日</div>
                  <input
                    type="date"
                    className="input-token"
                    style={{ width: "100%", fontSize: 12 }}
                    value={dueDate}
                    onChange={(e) => setDueDate(e.target.value)}
                  />
                </div>
              </div>

              <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>快捷截止日：</span>
                {[
                  { label: "今天", val: today },
                  { label: "明天", val: addCalendarDays(today, 1) },
                  { label: "+3天", val: addCalendarDays(today, 3) },
                  { label: "下周一", val: nextMondayYmd(today) },
                  { label: "+7天", val: addCalendarDays(today, 7) },
                  { label: "清除日期", val: "" },
                ].map((q) => (
                  <button
                    key={q.label}
                    type="button"
                    className={dueDate === q.val && q.val ? "pill-btn is-active" : "pill-btn"}
                    style={{ fontSize: 11, padding: "2px 8px" }}
                    onClick={() => setDueDate(q.val)}
                  >
                    {q.label}
                  </button>
                ))}
              </div>

              <div style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr", gap: 10 }}>
                <div>
                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>窗口 / 节奏备注（可选）</div>
                  <input
                    className="input-token"
                    style={{ width: "100%", fontSize: 12 }}
                    placeholder="如：12/08初稿 → 12/14反馈 → 12/17递交"
                    value={windowLabel}
                    onChange={(e) => setWindowLabel(e.target.value)}
                  />
                </div>
                <div>
                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>负责人（可选）</div>
                  <input
                    className="input-token"
                    style={{ width: "100%", fontSize: 12 }}
                    placeholder="如：主办团队 / 对接律师"
                    value={assignee}
                    onChange={(e) => setAssignee(e.target.value)}
                  />
                </div>
              </div>

              <div>
                <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>具体行动要求（Next Action，可选）</div>
                <textarea
                  className="input-token"
                  rows={3}
                  style={{ width: "100%", fontSize: 12.5, resize: "vertical" }}
                  placeholder="写明需要跟进或交付的具体要点..."
                  value={nextAction}
                  onChange={(e) => setNextAction(e.target.value)}
                />
              </div>

              <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12, cursor: "pointer" }}>
                <input
                  type="checkbox"
                  checked={clientVisible}
                  onChange={(e) => setClientVisible(e.target.checked)}
                />
                对外客户进展报告可见
              </label>
            </div>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
              <textarea
                className="input-token"
                rows={5}
                style={{ width: "100%", fontSize: 12.5, resize: "vertical" }}
                placeholder="粘贴邮件、会议纪要或待办原文（支持按序号自动拆分并识别日期与案件）…"
                value={rawText}
                onChange={(e) => setRawText(e.target.value)}
              />
              <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="btn-primary"
                  disabled={extracting || !rawText.trim()}
                  onClick={() => void handleExtract()}
                >
                  <Sparkles size={13} />
                  {extracting ? "拆解中…" : "拆解为多条任务"}
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  onClick={() =>
                    setDrafts((prev) => [
                      ...prev,
                      {
                        id: `manual-${Date.now()}`,
                        checked: true,
                        title: "",
                        matterCodes: selectedMatters,
                        nodeKind: "内部任务",
                        dateCertainty: "客户约定",
                        startDate: today,
                        dueDate: "",
                        windowLabel: "",
                        status: "进行中",
                        nextAction: "",
                        sourceRef: "手动补充",
                      },
                    ])
                  }
                >
                  <Plus size={13} /> 手动加一行
                </button>
                <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                  可直接编辑校对拆出的条目，确认后写入所选案件
                </span>
              </div>

              {drafts.length > 0 && (
                <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                  {drafts.map((d, idx) => (
                    <div
                      key={d.id}
                      className="ui-card"
                      style={{
                        padding: 10,
                        background: d.checked ? "var(--c-bg-card)" : "var(--c-bg-subtle)",
                        opacity: d.checked ? 1 : 0.65,
                        display: "flex",
                        flexDirection: "column",
                        gap: 8,
                      }}
                    >
                      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                        <input
                          type="checkbox"
                          checked={d.checked}
                          onChange={(e) =>
                            setDrafts((prev) =>
                              prev.map((x) => (x.id === d.id ? { ...x, checked: e.target.checked } : x))
                            )
                          }
                        />
                        <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                          #{idx + 1}
                        </span>
                        <input
                          className="input-token"
                          style={{ flex: 1, fontSize: 13, fontWeight: 600 }}
                          value={d.title}
                          placeholder="任务标题..."
                          onChange={(e) =>
                            setDrafts((prev) =>
                              prev.map((x) => (x.id === d.id ? { ...x, title: e.target.value } : x))
                            )
                          }
                        />
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ color: "var(--c-danger)", padding: 4 }}
                          onClick={() => setDrafts((prev) => prev.filter((x) => x.id !== d.id))}
                        >
                          <Trash2 size={13} />
                        </button>
                      </div>

                      <div style={{ display: "grid", gridTemplateColumns: "1.2fr 0.9fr 0.9fr 0.9fr 0.9fr", gap: 6, alignItems: "center" }}>
                        <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                          {allMatters.slice(0, 12).map((m) => {
                            const on = d.matterCodes.includes(m.matterCode);
                            return (
                              <button
                                key={m.matterCode}
                                type="button"
                                className={on ? "pill-btn is-active" : "pill-btn"}
                                style={{ fontSize: 10.5, padding: "2px 6px" }}
                                onClick={() =>
                                  setDrafts((prev) =>
                                    prev.map((x) =>
                                      x.id === d.id
                                        ? {
                                            ...x,
                                            matterCodes: on
                                              ? x.matterCodes.filter((c) => c !== m.matterCode)
                                              : [...x.matterCodes, m.matterCode],
                                          }
                                        : x
                                    )
                                  )
                                }
                              >
                                {m.matterCode}
                              </button>
                            );
                          })}
                        </div>
                        <input
                          type="date"
                          className="input-token"
                          style={{ fontSize: 11.5 }}
                          value={d.dueDate}
                          onChange={(e) =>
                            setDrafts((prev) =>
                              prev.map((x) => (x.id === d.id ? { ...x, dueDate: e.target.value } : x))
                            )
                          }
                        />
                        <CustomSelect
                          compact
                          width="100%"
                          value={d.nodeKind}
                          onChange={(val) =>
                            setDrafts((prev) =>
                              prev.map((x) => (x.id === d.id ? { ...x, nodeKind: val } : x))
                            )
                          }
                          options={KIND_OPTIONS.map((v) => ({ value: v, label: v }))}
                        />
                        <CustomSelect
                          compact
                          width="100%"
                          value={d.dateCertainty}
                          onChange={(val) =>
                            setDrafts((prev) =>
                              prev.map((x) => (x.id === d.id ? { ...x, dateCertainty: val } : x))
                            )
                          }
                          options={CERTAINTY_OPTIONS.map((v) => ({ value: v, label: v }))}
                        />
                        <CustomSelect
                          compact
                          width="100%"
                          value={d.status}
                          onChange={(val) =>
                            setDrafts((prev) =>
                              prev.map((x) => (x.id === d.id ? { ...x, status: val } : x))
                            )
                          }
                          options={STATUS_PILLS.map((v) => ({ value: v, label: v }))}
                        />
                      </div>

                      <div style={{ display: "grid", gridTemplateColumns: "1fr 1.6fr", gap: 6 }}>
                        <input
                          className="input-token"
                          style={{ fontSize: 11.5 }}
                          placeholder="时间窗口/节奏说明"
                          value={d.windowLabel}
                          onChange={(e) =>
                            setDrafts((prev) =>
                              prev.map((x) => (x.id === d.id ? { ...x, windowLabel: e.target.value } : x))
                            )
                          }
                        />
                        <input
                          className="input-token"
                          style={{ fontSize: 11.5 }}
                          placeholder="具体行动要求 (Next Action)"
                          value={d.nextAction}
                          onChange={(e) =>
                            setDrafts((prev) =>
                              prev.map((x) => (x.id === d.id ? { ...x, nextAction: e.target.value } : x))
                            )
                          }
                        />
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>

        {/* Footer */}
        <div
          style={{
            padding: "11px 18px",
            borderTop: "1px solid var(--c-border-light)",
            background: "var(--c-bg-sidebar)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 10,
          }}
        >
          <span style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
            {mode === "single"
              ? `将在 ${selectedMatters.length} 宗案件下新建任务节点`
              : `已勾选 ${checkedDrafts.length} 项（共将入库 ${totalExpandedCount} 条节点）`}
          </span>
          <div style={{ display: "flex", gap: 8 }}>
            <button type="button" className="btn-secondary" onClick={onClose}>
              取消
            </button>
            {mode === "single" ? (
              <button
                type="button"
                className="btn-primary"
                disabled={savingSingle || !title.trim() || selectedMatters.length === 0}
                onClick={() => void handleSaveSingle()}
              >
                <CheckCircle2 size={14} /> {savingSingle ? "保存中..." : "保存并写入案件 (⌘↵)"}
              </button>
            ) : (
              <button
                type="button"
                className="btn-primary"
                disabled={savingBatch || totalExpandedCount === 0}
                onClick={() => void handleCommitBatch()}
              >
                <CheckCircle2 size={14} />
                {savingBatch ? "批量入库中..." : `确认批量入库 (${totalExpandedCount} 条)`}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
