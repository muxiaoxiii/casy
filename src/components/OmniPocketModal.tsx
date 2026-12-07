import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  Check,
  FolderCog,
  FolderPlus,
  History,
  Inbox,
  RefreshCw,
  Scale,
  Search,
  Send,
  Sparkles,
  Undo2,
  UserCheck,
  X,
} from "lucide-react";
import { api } from "../lib/ipc";
import { useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import type {
  Matter,
  PocketCommitResult,
  PocketItemPlan,
  PocketOperationRecord,
  PocketRuleConfig,
  UniversalSubmitResult,
} from "../lib/types";
import { InlineQuickCaseCreator } from "./InlineQuickCaseCreator";
import { OmniComposer } from "./OmniComposer";
import { CustomSelect } from "./ui/Primitives";

const STAGE_OPTIONS = [
  "01 官方文书",
  "02 代理文书",
  "03 证据材料",
  "04 检测与技术分析",
  "05 合同与委托手续",
  "06 往来函件与底稿",
];

interface EditablePocketItem extends PocketItemPlan {
  checked: boolean;
}

interface OmniPocketModalProps {
  open: boolean;
  initialPaths?: string[];
  initialNote?: string;
  defaultMatterCode?: string;
  matters: Matter[];
  dadaduckRunningCount?: number;
  onClose: () => void;
  onMutated: () => void;
  onRefreshWorkbench: () => Promise<void>;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
  onSubmittedCourtSms: (rawSms: string) => Promise<void>;
  onOpenRecommenderForCommitted: (filePath: string, matterCode?: string) => void;
  onOpenProfilesPreset?: () => void;
  onOpenMatter?: (matterCode: string) => void;
  onOpenTaskCreate?: (preset?: {
    matterCodes?: string[];
    initialText?: string;
    mode?: "single" | "extract";
  }) => void;
}

function sanitizeSeg(s: string): string {
  return s.replace(/[<>:"/\\|?*]/g, "_").replace(/^[.\s]+|[.\s]+$/g, "") || "未命名";
}

function recomputeItemPreviewPath(
  item: EditablePocketItem,
  rules: PocketRuleConfig | null,
  matters: Matter[]
): EditablePocketItem {
  if (!rules) return item;
  const matter = matters.find((m) => m.matterCode === item.matterCode);
  const root = rules.archiveRoot.replace(/\/+$/, "");
  const folder = matter
    ? `${root}/${rules.folderTemplate
        .replace("{clientGroup}", sanitizeSeg(matter.clientGroup))
        .replace("{matterCode}", sanitizeSeg(matter.matterCode))
        .replace("{shortTitle}", sanitizeSeg((matter.title.split("｜")[0] || matter.title).slice(0, 24)))
        .replace("{stageFolder}", item.stageFolder)}`
    : `${root}/00_待归案收件箱/${item.stageFolder}`;

  const stemRaw = rules.fileNameTemplate
    .replace("{matterCode}", item.matterCode.trim())
    .replace("{partyOrRole}", item.partyRole.trim())
    .replace("{evidenceOrRef}", item.evidenceNo.trim())
    .replace("{docTitle}", item.canonicalTitle.trim())
    .replace("{docDate}", item.docDate.trim());
  const stemParts = stemRaw
    .split("_")
    .map((p) => p.trim())
    .filter(Boolean)
    .map(sanitizeSeg);
  const stem = stemParts.join("_").slice(0, 120) || sanitizeSeg(item.canonicalTitle);
  const dotExt = item.ext ? `.${item.ext.toLowerCase()}` : "";
  const fileName = `${stem}${dotExt}`;
  return {
    ...item,
    clientGroup: matter?.clientGroup ?? "待归案",
    matterTitle: matter?.title ?? "",
    proposedFolder: folder,
    proposedFileName: fileName,
    proposedFullPath: `${folder}/${fileName}`,
  };
}

export const OmniPocketModal: React.FC<OmniPocketModalProps> = ({
  open,
  initialPaths,
  initialNote,
  defaultMatterCode,
  matters,
  dadaduckRunningCount = 0,
  onClose,
  onMutated,
  onRefreshWorkbench,
  onTriggerSeal,
  onSubmittedCourtSms,
  onOpenRecommenderForCommitted,
  onOpenProfilesPreset,
  onOpenMatter,
  onOpenTaskCreate,
}) => {
  const [paths, setPaths] = useState<string[]>([]);
  const [noteText, setNoteText] = useState("");
  const [items, setItems] = useState<EditablePocketItem[]>([]);
  const [rules, setRules] = useState<PocketRuleConfig | null>(null);
  const [showRuleEditor, setShowRuleEditor] = useState(false);
  const [analyzing, setAnalyzing] = useState(false);
  const [aiAnalyzing, setAiAnalyzing] = useState(false);
  const [committing, setCommitting] = useState(false);
  const [error, setError] = useState("");
  const [committedResult, setCommittedResult] = useState<PocketCommitResult | null>(null);
  const [doneHintCodes, setDoneHintCodes] = useState<Record<string, boolean>>({});
  const [showHistory, setShowHistory] = useState(false);
  const [recentBatches, setRecentBatches] = useState<PocketOperationRecord[]>([]);
  const [batchMatterCode, setBatchMatterCode] = useState("");
  const [batchStageFolder, setBatchStageFolder] = useState("");
  const [batchActionMode, setBatchActionMode] = useState("");
  const [autoRecordEvent, setAutoRecordEvent] = useState(true);
  const [localCreatedMatters, setLocalCreatedMatters] = useState<Matter[]>([]);
  const [creatingCaseFor, setCreatingCaseFor] = useState<{ target: "batch" | number } | null>(null);
  const { shouldRender, state } = useAnimatedPresence(open, 170);

  const allMatters = useMemo(() => {
    const map = new Map<string, Matter>();
    for (const m of localCreatedMatters) map.set(m.matterCode, m);
    for (const m of matters) {
      if (!map.has(m.matterCode)) map.set(m.matterCode, m);
    }
    return Array.from(map.values());
  }, [localCreatedMatters, matters]);

  useOverlayEscape(open, onClose);

  const loadRecentBatches = useCallback(() => {
    api
      .pocketListRecentBatches(12)
      .then(setRecentBatches)
      .catch(() => {});
  }, []);

  const runAnalyze = useCallback(
    async (targetPaths: string[], useAi: boolean, note?: string) => {
      if (targetPaths.length === 0) {
        setItems([]);
        return;
      }
      if (useAi) setAiAnalyzing(true);
      else setAnalyzing(true);
      setError("");
      try {
        const res = await api.pocketAnalyzeFiles(
          targetPaths,
          useAi,
          defaultMatterCode || undefined,
          note?.trim() || undefined
        );
        setRules(res.rules);
        setItems(
          res.items.map((it) => ({
            ...it,
            checked: true,
          }))
        );
      } catch (e) {
        setError(String(e));
      } finally {
        setAnalyzing(false);
        setAiAnalyzing(false);
      }
    },
    [defaultMatterCode]
  );

  useEffect(() => {
    if (!open) return;
    setCommittedResult(null);
    setDoneHintCodes({});
    setShowHistory(false);
    setBatchMatterCode("");
    setBatchStageFolder("");
    setBatchActionMode("");
    setCreatingCaseFor(null);
    setError("");
    api.pocketGetRules().then(setRules).catch(() => {});
    loadRecentBatches();
    const init = initialPaths ?? [];
    const initNote = initialNote ?? "";
    setPaths(init);
    setNoteText(initNote);
    if (init.length > 0) {
      void runAnalyze(init, false, initNote);
    } else {
      setItems([]);
    }
  }, [open, initialPaths, initialNote, runAnalyze, loadRecentBatches]);

  if (!shouldRender) return null;

  const selectedItems = items.filter((it) => it.checked);

  const patchItem = (idx: number, patch: Partial<EditablePocketItem>) => {
    setItems((prev) =>
      prev.map((x, i) =>
        i === idx ? recomputeItemPreviewPath({ ...x, ...patch }, rules, allMatters) : x
      )
    );
  };

  const batchPatchItems = (patch: Partial<EditablePocketItem>) => {
    const hasChecked = items.some((x) => x.checked);
    setItems((prev) =>
      prev.map((x) =>
        !hasChecked || x.checked
          ? recomputeItemPreviewPath({ ...x, ...patch }, rules, allMatters)
          : x
      )
    );
  };

  const handleAttachFiles = (picked: string[]) => {
    const merged = Array.from(new Set([...paths, ...picked]));
    setPaths(merged);
    setCommittedResult(null);
    void runAnalyze(merged, false, noteText);
  };

  const handleSaveRules = async () => {
    if (!rules) return;
    try {
      const saved = await api.pocketSaveRules(rules);
      setRules(saved);
      setShowRuleEditor(false);
      if (paths.length > 0) {
        await runAnalyze(paths, false, noteText);
      }
      onTriggerSeal("大口袋归档公式已保存", saved.archiveRoot, "gold");
    } catch (e) {
      setError(String(e));
    }
  };

  const handleCommit = async () => {
    if (selectedItems.length === 0) {
      setError("请至少勾选一份文件再执行分拣归位。");
      return;
    }
    setCommitting(true);
    setError("");
    try {
      const res = await api.pocketExecutePlan(
        selectedItems.map((it) => ({
          originalPath: it.originalPath,
          actionMode: it.actionMode,
          matterCode: it.matterCode,
          stageFolder: it.stageFolder,
          partyRole: it.partyRole,
          evidenceNo: it.evidenceNo,
          canonicalTitle: it.canonicalTitle,
          docDate: it.docDate,
          evidenceQuote: it.evidenceQuote,
          recordEvent: autoRecordEvent,
        }))
      );
      if (res.errors.length > 0) {
        setError(res.errors.join("；"));
      }
      setCommittedResult(res);
      setPaths([]);
      setItems([]);
      setNoteText("");
      onMutated();
      loadRecentBatches();
      await onRefreshWorkbench();
      const eventHint =
        res.createdEventIds && res.createdEventIds.length > 0
          ? ` · 已记入 ${res.createdEventIds.length} 条过程事件`
          : "";
      onTriggerSeal(
        `大口袋已分拣归位 ${res.committedCount} 份材料`,
        (res.primaryMatterCode
          ? `主归属 ${res.primaryMatterCode}（批次 ${res.batchId}）`
          : `批次 ${res.batchId}`) + eventHint,
        "gold",
        {
          label: "撤销本次归位",
          onUndo: () => {
            void api
              .pocketUndoBatch(res.batchId)
              .then(async (u) => {
                onMutated();
                await onRefreshWorkbench();
                onTriggerSeal(
                  "已撤销大口袋归位",
                  `已恢复 ${u.restoredCount} 份原文件并联动回撤事件`,
                  "oxblood"
                );
              })
              .catch((err) => {
                setError(String(err));
                onTriggerSeal("撤销大口袋归位失败", String(err), "oxblood");
              });
          },
        }
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setCommitting(false);
    }
  };

  const handleUniversalSubmitted = (
    res: UniversalSubmitResult,
    undoFn?: () => Promise<void>
  ) => {
    onMutated();
    void onRefreshWorkbench();
    onTriggerSeal(
      res.summary,
      res.matterCode ? `关联案件 ${res.matterCode}` : "已记入今日工作台",
      "gold",
      undoFn
        ? {
            label: "撤销",
            onUndo: () => {
              void undoFn()
                .then(() => {
                  onMutated();
                  void onRefreshWorkbench();
                })
                .catch((err) => {
                  onTriggerSeal("撤销操作失败", String(err), "oxblood");
                });
            },
          }
        : undefined
    );
    onClose();
  };

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 98,
        background: "var(--c-overlay)",
        display: "flex",
        justifyContent: "center",
        alignItems: "center",
        padding: 18,
      }}
      onClick={onClose}
    >
      <div
        className="ui-card casy-dialog"
        data-state={state}
        style={{
          width: "min(960px, 94vw)",
          maxHeight: "90vh",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
        }}
        onClick={(e) => e.stopPropagation()}
      >
        {/* Minimal Muse/Grok Header */}
        <div
          style={{
            padding: "12px 18px",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 10,
            flexWrap: "wrap",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Inbox size={18} style={{ color: "var(--c-primary)" }} />
            <div>
              <strong style={{ fontSize: 15.5 }}>Casy 大口袋</strong>
              <span
                style={{
                  fontSize: 11.5,
                  color: "var(--c-text-secondary)",
                  marginLeft: 10,
                }}
              >
                全局检索与归档 · 收纳文件 / 待办 / 排期 / 过程记录 / 12368
              </span>
            </div>
          </div>

          <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
            {dadaduckRunningCount > 0 && (
              <span className="dl-chip dl-chip--r4" style={{ fontSize: 11 }}>
                <Send size={11} /> 12368 取件中 ({dadaduckRunningCount})
              </span>
            )}
            <button
              type="button"
              className={showHistory ? "btn-secondary" : "btn-ghost"}
              style={{ fontSize: 12 }}
              onClick={() => {
                setShowHistory((v) => !v);
                loadRecentBatches();
              }}
              title="查看并一键撤回历史入袋批次"
            >
              <History size={13} /> 历史批次 ({new Set(recentBatches.filter((r) => !r.undone).map((r) => r.batchId)).size})
            </button>
            <button
              type="button"
              className={showRuleEditor ? "btn-secondary" : "btn-ghost"}
              style={{ fontSize: 12 }}
              onClick={() => setShowRuleEditor((v) => !v)}
              title="查看或修改归档公式与 12368 核验尾号预设"
            >
              <FolderCog size={13} /> 规则预设
            </button>
            {paths.length > 0 && (
              <>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 12 }}
                  disabled={aiAnalyzing || analyzing}
                  onClick={() => void runAnalyze(paths, false, noteText)}
                  title="结合备注重新检索案件与要素"
                >
                  <RefreshCw size={12} className={analyzing ? "icon-spin" : undefined} /> 结合备注再匹配
                </button>
                <button
                  type="button"
                  className="btn-primary"
                  style={{ fontSize: 12 }}
                  disabled={aiAnalyzing || analyzing}
                  onClick={() => void runAnalyze(paths, true, noteText)}
                  title="AI 提取线索并在全库候选中检索匹配"
                >
                  <Sparkles size={13} /> {aiAnalyzing ? "检索匹配中…" : "AI 检索匹配"}
                </button>
              </>
            )}
            <button type="button" className="btn-ghost" onClick={onClose}>
              <X size={15} />
            </button>
          </div>
        </div>

        {/* Body */}
        <div style={{ padding: 16, overflowY: "auto", display: "flex", flexDirection: "column", gap: 12 }}>
          {/* Single Muse/Grok Composer at Top */}
          <OmniComposer
            matters={allMatters}
            defaultMatterCode={defaultMatterCode}
            onMatterCreated={(m) => {
              setLocalCreatedMatters((prev) => [m, ...prev]);
              onMutated();
            }}
            variant="modal"
            autoFocus={paths.length === 0}
            externalText={noteText}
            onTextChange={setNoteText}
            hasAttachedFiles={paths.length > 0}
            attachedFilesCount={paths.length}
            onAttachFiles={handleAttachFiles}
            onTriggerFilesSubmit={() => void handleCommit()}
            onSubmittedUniversal={handleUniversalSubmitted}
            onSubmittedCourtSms={async (sms) => {
              await onSubmittedCourtSms(sms);
              onClose();
            }}
            onOpenMatter={
              onOpenMatter
                ? (mc) => {
                    onClose();
                    onOpenMatter(mc);
                  }
                : undefined
            }
            onOpenTaskCreate={
              onOpenTaskCreate
                ? (preset) => {
                    onClose();
                    onOpenTaskCreate(preset);
                  }
                : undefined
            }
          />

          {error && (
            <div
              style={{
                padding: "8px 10px",
                borderRadius: 7,
                background: "var(--c-danger-light)",
                color: "var(--c-danger)",
                fontSize: 12,
              }}
            >
              {error}
            </div>
          )}

          {/* Recent Batches History (with 1-Click Undo) */}
          {showHistory && (
            <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontWeight: 700, fontSize: 12.5 }}>最近入袋归档批次（支持跨窗口一键撤回）</span>
                <button type="button" className="btn-ghost" style={{ fontSize: 11 }} onClick={() => setShowHistory(false)}>
                  收起
                </button>
              </div>
              {recentBatches.length === 0 ? (
                <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>暂无近期入袋批次记录。</div>
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: 6, maxHeight: 170, overflowY: "auto" }}>
                  {Array.from(
                    recentBatches.reduce((acc, rec) => {
                      const arr = acc.get(rec.batchId) ?? [];
                      arr.push(rec);
                      acc.set(rec.batchId, arr);
                      return acc;
                    }, new Map<string, PocketOperationRecord[]>())
                  ).map(([batchId, ops]) => {
                    const undone = ops.every((o) => o.undone);
                    const mattersList = Array.from(new Set(ops.map((o) => o.matterCode || "收件箱"))).join("、");
                    return (
                      <div
                        key={batchId}
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          gap: 8,
                          padding: "6px 9px",
                          borderRadius: 7,
                          background: "var(--c-bg-card)",
                          border: "1px solid var(--c-border-light)",
                          opacity: undone ? 0.55 : 1,
                        }}
                      >
                        <div style={{ fontSize: 12, minWidth: 0 }}>
                          <span className="font-mono-code" style={{ fontWeight: 700 }}>{batchId}</span>
                          <span style={{ color: "var(--c-text-secondary)", marginLeft: 8 }}>
                            {ops.length} 份 → {mattersList} · {ops[0]?.createdAt.slice(0, 16).replace("T", " ")}
                          </span>
                        </div>
                        {undone ? (
                          <span className="dl-chip" style={{ fontSize: 10.5 }}>已撤回</span>
                        ) : (
                          <button
                            type="button"
                            className="btn-secondary"
                            style={{ fontSize: 11.5, padding: "2px 8px" }}
                            onClick={async () => {
                              try {
                                const u = await api.pocketUndoBatch(batchId);
                                onMutated();
                                loadRecentBatches();
                                await onRefreshWorkbench();
                                onTriggerSeal("已撤回该归档批次", `恢复 ${u.restoredCount} 份原文件状态`, "oxblood");
                              } catch (err) {
                                setError(String(err));
                              }
                            }}
                          >
                            <Undo2 size={11} /> 撤回批次
                          </button>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          )}

          {/* Optional Preset Drawer */}
          {showRuleEditor && rules && (
            <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontWeight: 700, fontSize: 12.5 }}>
                  归档 3 公式（~/.casy-next/pocket_rules.json）
                </span>
                {onOpenProfilesPreset && (
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5, padding: "3px 8px" }}
                    onClick={onOpenProfilesPreset}
                  >
                    <UserCheck size={12} /> 12368 律师尾号预设
                  </button>
                )}
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "1fr auto", gap: 8 }}>
                <input
                  className="input-token font-mono-code"
                  style={{ fontSize: 12 }}
                  value={rules.archiveRoot}
                  onChange={(e) => setRules({ ...rules, archiveRoot: e.target.value })}
                />
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 12 }}
                  onClick={async () => {
                    try {
                      const dirs = await api.pickLocalPaths(true, false);
                      if (dirs[0]) setRules({ ...rules, archiveRoot: dirs[0] });
                    } catch (err) {
                      setError(String(err));
                    }
                  }}
                >
                  选目录
                </button>
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 150px", gap: 8 }}>
                <input
                  className="input-token font-mono-code"
                  style={{ fontSize: 11.5 }}
                  value={rules.folderTemplate}
                  onChange={(e) => setRules({ ...rules, folderTemplate: e.target.value })}
                />
                <input
                  className="input-token font-mono-code"
                  style={{ fontSize: 11.5 }}
                  value={rules.fileNameTemplate}
                  onChange={(e) => setRules({ ...rules, fileNameTemplate: e.target.value })}
                />
                <CustomSelect
                  compact
                  width="100%"
                  value={rules.defaultAction}
                  onChange={(v) => setRules({ ...rules, defaultAction: v })}
                  options={[
                    { value: "copy", label: "复制归档（保留原件）" },
                    { value: "move", label: "移动整理" },
                    { value: "index_only", label: "仅原地索引" },
                  ]}
                />
              </div>
              <div style={{ display: "flex", justifyContent: "flex-end" }}>
                <button type="button" className="btn-primary" style={{ fontSize: 12 }} onClick={() => void handleSaveRules()}>
                  <Check size={13} /> 保存公式
                </button>
              </div>
            </div>
          )}

          {/* Post-commit Banner */}
          {committedResult && (
            <div
              className="ui-panel-subtle"
              style={{
                padding: 12,
                background: "var(--c-success-light)",
                border: "1px solid var(--c-success)",
                display: "flex",
                flexDirection: "column",
                gap: 8,
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
                <div style={{ fontSize: 12.5, color: "var(--c-success)" }}>
                  <strong>归位完成：</strong>共入卷 {committedResult.committedCount} 份
                  （复制 {committedResult.copiedCount} · 移动 {committedResult.movedCount} · 原地索引 {committedResult.indexedCount}）
                </div>
                <div style={{ display: "flex", gap: 6 }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 12 }}
                    onClick={async () => {
                      try {
                        const u = await api.pocketUndoBatch(committedResult.batchId);
                        onMutated();
                        await onRefreshWorkbench();
                        setCommittedResult(null);
                        onTriggerSeal("已撤销本次归位", `恢复 ${u.restoredCount} 份文件`, "oxblood");
                      } catch (err) {
                        setError(String(err));
                        onTriggerSeal("撤销本次归位失败", String(err), "oxblood");
                      }
                    }}
                  >
                    <Undo2 size={13} /> 撤销本次归位
                  </button>
                  {committedResult.primaryFinalPath && (
                    <button
                      type="button"
                      className="btn-primary"
                      style={{ fontSize: 12 }}
                      onClick={() => {
                        const fp = committedResult.primaryFinalPath!;
                        const mc = committedResult.primaryMatterCode || undefined;
                        onClose();
                        onOpenRecommenderForCommitted(fp, mc);
                      }}
                    >
                      <Scale size={13} /> 推演法定排期
                    </button>
                  )}
                </div>
              </div>

              {(committedResult.completableNodes?.length ?? 0) > 0 && (
                <div
                  style={{
                    paddingTop: 8,
                    borderTop: "1px dashed rgba(39,103,73,0.35)",
                    display: "flex",
                    alignItems: "center",
                    gap: 8,
                    flexWrap: "wrap",
                  }}
                >
                  <span style={{ fontSize: 11.5, fontWeight: 600, color: "var(--c-success)" }}>
                    反向节点核销 · 归档文书匹配以下未办结节点：
                  </span>
                  {committedResult.completableNodes!.map((hint) => {
                    const checked = Boolean(doneHintCodes[hint.nodeCode]);
                    return (
                      <button
                        key={hint.nodeCode}
                        type="button"
                        disabled={checked}
                        className={checked ? "btn-ghost" : "btn-secondary"}
                        style={{ fontSize: 11.5, padding: "3px 9px" }}
                        title={`${hint.matchReason} · 绝限 ${hint.dueDate || "待定"}`}
                        onClick={async () => {
                          try {
                            await api.completeNodes([hint.nodeCode], "归档文书联动完成");
                            setDoneHintCodes((p) => ({ ...p, [hint.nodeCode]: true }));
                            onMutated();
                            await onRefreshWorkbench();
                            onTriggerSeal(
                              `已标记完成 ${hint.nodeCode}`,
                              `${hint.matterCode} · ${hint.title}`,
                              "gold"
                            );
                          } catch (err) {
                            setError(String(err));
                            onTriggerSeal("标记完成失败", String(err), "oxblood");
                          }
                        }}
                      >
                        <Check size={12} /> {checked ? `已完成 ${hint.nodeCode}` : `标记完成 ${hint.nodeCode} ${hint.title.slice(0, 14)}`}
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          )}

          {/* Staged Files Two-Round Retrieval Cards */}
          {analyzing && items.length === 0 ? (
            <div style={{ padding: 20, textAlign: "center", color: "var(--c-text-secondary)", fontSize: 13 }}>
              正在提取文书线索并检索关联案件…
            </div>
          ) : (
            items.length > 0 && (
              <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                {items.length > 1 && (
                  <div
                    className="ui-panel-subtle"
                    style={{
                      padding: "8px 12px",
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: 8,
                      flexWrap: "wrap",
                      border: "1px dashed var(--c-border-strong)",
                    }}
                  >
                    <span style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-primary)" }}>
                      批量统调栏（作用于{selectedItems.length > 0 ? `已勾选 ${selectedItems.length}` : `全部 ${items.length}`} 份）
                    </span>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                      <CustomSelect
                        compact
                        width={165}
                        value={batchMatterCode}
                        onChange={(v) => {
                          if (v === "__CREATE_NEW_MATTER__") {
                            setCreatingCaseFor({ target: "batch" });
                            return;
                          }
                          setBatchMatterCode(v);
                          if (v === "__inbox__") {
                            batchPatchItems({ matterCode: "" });
                          } else if (v) {
                            batchPatchItems({ matterCode: v });
                          }
                        }}
                        placeholder="全部归入同一案件…"
                        options={[
                          { value: "", label: "全部归入同一案件…" },
                          { value: "__CREATE_NEW_MATTER__", label: "＋ 自动新建案件并归入…" },
                          { value: "__inbox__", label: "全部暂存收件箱" },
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
                        style={{ fontSize: 11.5, padding: "3px 7px", color: "var(--c-primary)", fontWeight: 600 }}
                        onClick={() =>
                          setCreatingCaseFor((prev) =>
                            prev?.target === "batch" ? null : { target: "batch" }
                          )
                        }
                      >
                        <FolderPlus size={12} /> 新建案件
                      </button>
                      <CustomSelect
                        compact
                        width={150}
                        value={batchStageFolder}
                        onChange={(v) => {
                          setBatchStageFolder(v);
                          if (v) batchPatchItems({ stageFolder: v });
                        }}
                        placeholder="统一阶段目录…"
                        options={[
                          { value: "", label: "统一阶段目录…" },
                          ...STAGE_OPTIONS.map((s) => ({ value: s, label: s })),
                        ]}
                      />
                      <CustomSelect
                        compact
                        width={160}
                        value={batchActionMode}
                        onChange={(v) => {
                          setBatchActionMode(v);
                          if (v) batchPatchItems({ actionMode: v });
                        }}
                        placeholder="统一动作模式…"
                        options={[
                          { value: "", label: "统一动作模式…" },
                          { value: "copy", label: "复制归档（保留原件）" },
                          { value: "move", label: "移动整理" },
                          { value: "index_only", label: "原地零拷贝登记" },
                        ]}
                      />
                    </div>
                  </div>
                )}
                {creatingCaseFor?.target === "batch" && (
                  <InlineQuickCaseCreator
                    compact
                    seedText={noteText}
                    seedFilePaths={paths}
                    defaultCreateStarterNodes={false}
                    titleLabel="自动新建案件并批量归入已选文件"
                    onCancel={() => setCreatingCaseFor(null)}
                    onCreated={(res) => {
                      setLocalCreatedMatters((prev) => [res.matter, ...prev]);
                      setBatchMatterCode(res.matter.matterCode);
                      setCreatingCaseFor(null);
                      const hasChecked = items.some((x) => x.checked);
                      const updatedMatters = [
                        res.matter,
                        ...allMatters.filter((m) => m.matterCode !== res.matter.matterCode),
                      ];
                      setItems((prev) =>
                        prev.map((x) =>
                          !hasChecked || x.checked
                            ? recomputeItemPreviewPath(
                                { ...x, matterCode: res.matter.matterCode },
                                rules,
                                updatedMatters
                              )
                            : x
                        )
                      );
                      onMutated();
                    }}
                  />
                )}
                {items.map((it, idx) => (
                  <div
                    key={it.originalPath}
                    className="ui-panel-subtle"
                    style={{
                      padding: 12,
                      border: `1px solid ${it.checked ? "var(--c-border)" : "var(--c-border-light)"}`,
                      opacity: it.checked ? 1 : 0.65,
                      display: "flex",
                      flexDirection: "column",
                      gap: 8,
                    }}
                  >
                    <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                      <input
                        type="checkbox"
                        checked={it.checked}
                        onChange={(e) => patchItem(idx, { checked: e.target.checked })}
                      />
                      <strong style={{ fontSize: 13 }}>{it.originalName}</strong>
                      <span
                        className={
                          it.confidence === "high"
                            ? "dl-chip dl-chip--r4"
                            : it.confidence === "medium"
                            ? "dl-chip dl-chip--r2"
                            : "dl-chip"
                        }
                        style={{ fontSize: 10.5 }}
                      >
                        {it.confidence === "high"
                          ? "精准匹配"
                          : it.confidence === "medium"
                          ? "需点选候选确认"
                          : "暂未直接匹配"}
                      </span>
                      {it.aiUsed && <span className="dl-chip dl-chip--r3">AI 匹配</span>}
                      {it.matchedPlaybookName && (
                        <span className="dl-chip dl-chip--r2">
                          联动：{it.matchedPlaybookName.slice(0, 18)} ({it.recommendedNodesCount} 节点)
                        </span>
                      )}
                      <div style={{ marginLeft: "auto", display: "flex", alignItems: "center", gap: 6 }}>
                        <CustomSelect
                          compact
                          width={165}
                          value={it.actionMode}
                          onChange={(v) => patchItem(idx, { actionMode: v })}
                          options={[
                            { value: "copy", label: "复制归档（保留原件）" },
                            { value: "move", label: "移动整理" },
                            { value: "index_only", label: "仅登记索引" },
                          ]}
                        />
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 3 }}
                          title="从本次暂存区移除此文件"
                          onClick={() => {
                            const removed = it.originalPath;
                            setPaths((prev) => prev.filter((p) => p !== removed));
                            setItems((prev) => prev.filter((_, i) => i !== idx));
                          }}
                        >
                          <X size={13} />
                        </button>
                      </div>
                    </div>

                    {/* Two-Round Federated Retrieval Candidate Pills */}
                    {(it.candidateMatters.length > 0 || it.resolutionReasoning) && (
                      <div
                        style={{
                          padding: "6px 9px",
                          borderRadius: 8,
                          background: "var(--c-bg-page)",
                          border: "1px solid var(--c-border-light)",
                          display: "flex",
                          flexDirection: "column",
                          gap: 5,
                          fontSize: 11.5,
                        }}
                      >
                        {it.resolutionReasoning && (
                          <div style={{ color: "var(--c-text-secondary)" }}>
                            <Search size={11} style={{ verticalAlign: "middle", marginRight: 4, color: "var(--c-primary)" }} />
                            {it.resolutionReasoning}
                          </div>
                        )}
                        {it.candidateMatters.length > 0 && (
                          <div style={{ display: "flex", gap: 5, flexWrap: "wrap", alignItems: "center" }}>
                            <span style={{ color: "var(--c-text-secondary)", fontSize: 11 }}>
                              全库检索候选：
                            </span>
                            {it.candidateMatters.map((cand) => {
                              const active = it.matterCode === cand.matterCode;
                              const topHit = cand.hits[0];
                              return (
                                <button
                                  key={cand.matterCode}
                                  type="button"
                                  className={active ? "pill-btn is-active" : "pill-btn"}
                                  style={{ fontSize: 11, padding: "2px 8px" }}
                                  title={
                                    cand.hits
                                      .map((h) => `[${h.source}] ${h.matchedClue} → ${h.snippet}`)
                                      .join("\n")
                                  }
                                  onClick={() => patchItem(idx, { matterCode: cand.matterCode })}
                                >
                                  <span className="font-mono-code" style={{ fontWeight: 700 }}>
                                    {cand.matterCode}
                                  </span>
                                  {topHit && (
                                    <span style={{ opacity: 0.82 }}>
                                      · {topHit.source}:{topHit.matchedClue}
                                    </span>
                                  )}
                                </button>
                              );
                            })}
                            <button
                              type="button"
                              className={it.matterCode === "" ? "pill-btn is-active" : "pill-btn"}
                              style={{ fontSize: 11, padding: "2px 8px" }}
                              onClick={() => patchItem(idx, { matterCode: "" })}
                            >
                              暂存收件箱
                            </button>
                            <button
                              type="button"
                              className="pill-btn"
                              style={{ fontSize: 11, padding: "2px 8px", color: "var(--c-primary)" }}
                              onClick={() => setCreatingCaseFor({ target: idx })}
                            >
                              ＋ 新建案件
                            </button>
                          </div>
                        )}
                      </div>
                    )}

                    {/* 7-Slot Editable Bar (Responsive 2-row wrap at narrower widths) */}
                    <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(136px, 1fr))", gap: 6 }}>
                      <div style={{ display: "flex", alignItems: "center", gap: 4, minWidth: 0 }}>
                        <div style={{ flex: 1, minWidth: 0 }}>
                          <CustomSelect
                            compact
                            width="100%"
                            value={it.matterCode}
                            onChange={(v) => {
                              if (v === "__CREATE_NEW_MATTER__") {
                                setCreatingCaseFor({ target: idx });
                                return;
                              }
                              patchItem(idx, { matterCode: v });
                            }}
                            options={[
                              { value: "", label: "未归案（收件箱）" },
                              { value: "__CREATE_NEW_MATTER__", label: "＋ 自动新建案件…" },
                              ...allMatters.map((m) => ({ value: m.matterCode, label: m.matterCode })),
                            ]}
                          />
                        </div>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 11, padding: "2px 5px", color: "var(--c-primary)", flexShrink: 0 }}
                          title="为此文件自动新建案件"
                          onClick={() =>
                            setCreatingCaseFor((prev) =>
                              prev?.target === idx ? null : { target: idx }
                            )
                          }
                        >
                          <FolderPlus size={12} />
                        </button>
                      </div>
                      <CustomSelect
                        compact
                        width="100%"
                        value={it.stageFolder}
                        onChange={(v) => patchItem(idx, { stageFolder: v })}
                        options={STAGE_OPTIONS.map((s) => ({ value: s, label: s }))}
                      />
                      <input
                        className="input-token"
                        style={{ fontSize: 11.5, padding: "3px 6px" }}
                        value={it.partyRole}
                        placeholder="身份/提交方"
                        onChange={(e) => patchItem(idx, { partyRole: e.target.value })}
                      />
                      <input
                        className="input-token"
                        style={{ fontSize: 11.5, padding: "3px 6px" }}
                        value={it.evidenceNo}
                        placeholder="证据号"
                        onChange={(e) => patchItem(idx, { evidenceNo: e.target.value })}
                      />
                      <input
                        className="input-token"
                        style={{ fontSize: 11.5, padding: "3px 6px" }}
                        value={it.canonicalTitle}
                        placeholder="规范文件名主体"
                        onChange={(e) => patchItem(idx, { canonicalTitle: e.target.value })}
                      />
                      <input
                        className="input-token font-mono-code"
                        style={{ fontSize: 11.5, padding: "3px 6px" }}
                        value={it.docDate}
                        placeholder="YYYY-MM-DD"
                        onChange={(e) => patchItem(idx, { docDate: e.target.value })}
                      />
                    </div>

                    {creatingCaseFor?.target === idx && (
                      <InlineQuickCaseCreator
                        compact
                        seedText={noteText}
                        seedFilePaths={[it.originalPath]}
                        defaultCreateStarterNodes={false}
                        onCancel={() => setCreatingCaseFor(null)}
                        onCreated={(res) => {
                          setLocalCreatedMatters((prev) => [res.matter, ...prev]);
                          setCreatingCaseFor(null);
                          const updatedMatters = [
                            res.matter,
                            ...allMatters.filter((m) => m.matterCode !== res.matter.matterCode),
                          ];
                          setItems((prev) =>
                            prev.map((x, i) =>
                              i === idx
                                ? recomputeItemPreviewPath(
                                    { ...x, matterCode: res.matter.matterCode },
                                    rules,
                                    updatedMatters
                                  )
                                : x
                            )
                          );
                          onMutated();
                        }}
                      />
                    )}

                    <div style={{ fontSize: 11, color: "var(--c-text-secondary)", display: "flex", flexDirection: "column", gap: 3 }}>
                      <div className="font-mono-code" style={{ wordBreak: "break-all" }}>
                        <strong>落点：</strong>
                        {it.actionMode === "index_only" ? it.originalPath : it.proposedFullPath}
                      </div>
                      {it.evidenceQuote && (
                        <div>
                          <strong>原文依据：</strong>“{it.evidenceQuote}”
                        </div>
                      )}
                      {it.warnings.length > 0 && (
                        <div style={{ color: "var(--c-warning)" }}>{it.warnings.join("；")}</div>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            )
          )}
        </div>

        {/* Footer (only shows file commit bar when files are staged) */}
        {items.length > 0 && (
          <div
            style={{
              padding: "11px 18px",
              borderTop: "1px solid var(--c-border-light)",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: 10,
              flexWrap: "wrap",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
              <label
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: 6,
                  fontSize: 12,
                  fontWeight: 600,
                  color: "var(--c-text-main)",
                  cursor: "pointer",
                }}
              >
                <input
                  type="checkbox"
                  checked={autoRecordEvent}
                  onChange={(e) => setAutoRecordEvent(e.target.checked)}
                />
                <span>归档后自动记入案件过程事件（支持随批次撤回）</span>
              </label>
              <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                安全命名（不覆盖原文件）· 不自动编造日期
              </span>
            </div>
            <div style={{ display: "flex", gap: 8 }}>
              <button type="button" className="btn-secondary" onClick={onClose}>
                关闭
              </button>
              <button
                type="button"
                className="btn-primary"
                disabled={committing || selectedItems.length === 0}
                onClick={() => void handleCommit()}
              >
                <Check size={14} />{" "}
                {committing ? "分拣归位中…" : `确认分拣归位 (${selectedItems.length})`}
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
};
