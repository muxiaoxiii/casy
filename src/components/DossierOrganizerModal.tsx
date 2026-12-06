import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  FolderOpen,
  FolderSync,
  Globe,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Sparkles,
  Trash2,
  Wand2,
  X,
} from "lucide-react";
import { api } from "../lib/ipc";
import { useOverlayEscape } from "../lib/keyboard";
import { CustomSelect } from "./ui/Primitives";
import type {
  DossierSyncTarget,
  FolderTidyItem,
  FolderTidyPlan,
  Matter,
  OrganizerBatchSummary,
  OrganizerCondition,
  OrganizerOperationRecord,
  OrganizerRule,
  SyncExecuteResult,
  SyncPreviewResult,
} from "../lib/types";

interface Props {
  open: boolean;
  matters: Matter[];
  sandboxMode?: boolean;
  initialMatterCode?: string;
  initialTab?: "tidy" | "rules" | "sync";
  onClose: () => void;
  onDone: () => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

const CANONICAL_STAGES = [
  "01 官方文书",
  "02 代理文书",
  "03 证据材料",
  "04 检测与技术分析",
  "05 合同与委托手续",
  "06 往来函件与底稿",
];

function scoreTone(score: number): { color: string; bg: string; label: string } {
  if (score >= 85) {
    return { color: "var(--c-success)", bg: "color-mix(in srgb, var(--c-success) 12%, transparent)", label: "整洁" };
  }
  if (score >= 60) {
    return { color: "var(--c-warning)", bg: "color-mix(in srgb, var(--c-warning) 12%, transparent)", label: "待规范" };
  }
  return { color: "var(--c-primary)", bg: "color-mix(in srgb, var(--c-primary) 12%, transparent)", label: "杂乱待整卷" };
}

export const DossierOrganizerModal: React.FC<Props> = ({
  open,
  matters,
  sandboxMode = false,
  initialMatterCode = "",
  initialTab = "tidy",
  onClose,
  onDone,
  onTriggerSeal,
}) => {
  const [tab, setTab] = useState<"tidy" | "rules" | "sync">(initialTab);
  const [sandboxMockDir, setSandboxMockDir] = useState("");
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  // Tab 1: Arrayo Tidy State
  const [folderPath, setFolderPath] = useState("");
  const [namingStyle, setNamingStyle] = useState<"legal_standard" | "date_first">("legal_standard");
  const [organizeMode, setOrganizeMode] = useState<"in_place_stage" | "rename_only" | "vault_route">("in_place_stage");
  const [scanning, setScanning] = useState(false);
  const [applying, setApplying] = useState(false);
  const [plan, setPlan] = useState<FolderTidyPlan | null>(null);
  const [editableItems, setEditableItems] = useState<FolderTidyItem[]>([]);
  const [lastBatch, setLastBatch] = useState<OrganizerBatchSummary | null>(null);
  const [batches, setBatches] = useState<OrganizerOperationRecord[]>([]);

  // Tab 2: Forel Rules State
  const [rules, setRules] = useState<OrganizerRule[]>([]);
  const [ruleFolder, setRuleFolder] = useState("");
  const [rulePlan, setRulePlan] = useState<FolderTidyPlan | null>(null);
  const [ruleBusy, setRuleBusy] = useState(false);
  const [editingRuleId, setEditingRuleId] = useState<number | null>(null);
  const [rName, setRName] = useState("");
  const [rWatchedFolder, setRWatchedFolder] = useState("");
  const [rMatchMode, setRMatchMode] = useState<"all" | "any">("all");
  const [rCondField, setRCondField] = useState("filename_contains");
  const [rCondVal, setRCondVal] = useState("");
  const [rConditions, setRConditions] = useState<OrganizerCondition[]>([]);
  const [rActionMode, setRActionMode] = useState("move");
  const [rStageFolder, setRStageFolder] = useState("");
  const [rLangVariant, setRLangVariant] = useState("");
  const [rAudienceScope, setRAudienceScope] = useState("");
  const [rPinLabel, setRPinLabel] = useState("");
  const [rDestRoot, setRDestRoot] = useState("");
  const [rPriority, setRPriority] = useState(10);

  // Tab 3: Mirror Sync State
  const [syncTargets, setSyncTargets] = useState<DossierSyncTarget[]>([]);
  const [selectedTargetId, setSelectedTargetId] = useState<number | null>(null);
  const [syncPreview, setSyncPreview] = useState<SyncPreviewResult | null>(null);
  const [syncExecResult, setSyncExecResult] = useState<SyncExecuteResult | null>(null);
  const [pushMissing, setPushMissing] = useState(true);
  const [pushOutdated, setPushOutdated] = useState(true);
  const [pullExtra, setPullExtra] = useState(true);
  const [syncBusy, setSyncBusy] = useState(false);
  const [newSyncOpen, setNewSyncOpen] = useState(false);
  const [sName, setSName] = useState("");
  const [sMatter, setSMatter] = useState(initialMatterCode);
  const [sRole, setSRole] = useState<"firm_share" | "client_en_pack" | "custom">("firm_share");
  const [sSource, setSSource] = useState("");
  const [sTarget, setSTarget] = useState("");
  const [sPreserveSubdirs, setSPreserveSubdirs] = useState(true);

  useOverlayEscape(open, onClose);

  useEffect(() => {
    if (open) {
      setTab(initialTab);
      setErrorMsg(null);
      setStatusMsg(null);
    }
  }, [open, initialTab]);

  const loadAuxData = useCallback(async () => {
    try {
      const [bList, rList, tList] = await Promise.all([
        api.organizerListBatches(40).catch(() => []),
        api.organizerListRules().catch(() => []),
        api.syncTargetList().catch(() => []),
      ]);
      setBatches(bList);
      setRules(rList);
      setSyncTargets(tList);
      if (tList.length > 0 && selectedTargetId === null) {
        setSelectedTargetId(tList[0].id);
      }
      if (sandboxMode) {
        const sb = await api.getSandboxStatus().catch(() => null);
        if (sb?.mockDossiersDir) {
          setSandboxMockDir(sb.mockDossiersDir);
          const defaultMessy = `${sb.mockDossiersDir}/待整卷散乱收件夹`;
          setFolderPath((cur) => cur || defaultMessy);
          setRuleFolder((cur) => cur || defaultMessy);
        }
      }
    } catch {
      // ignore initial auxiliary error
    }
  }, [sandboxMode, selectedTargetId]);

  useEffect(() => {
    if (open) void loadAuxData();
  }, [open, loadAuxData]);

  const groupedBatches = useMemo(() => {
    const map = new Map<
      string,
      { batchId: string; ruleName: string; count: number; undone: boolean; createdAt: string; opKind: string }
    >();
    for (const op of batches) {
      const existing = map.get(op.batchId);
      if (!existing) {
        map.set(op.batchId, {
          batchId: op.batchId,
          ruleName: op.ruleName || op.opKind,
          count: 1,
          undone: op.undone,
          createdAt: op.createdAt,
          opKind: op.opKind,
        });
      } else {
        existing.count += 1;
        if (!op.undone) existing.undone = false;
      }
    }
    return Array.from(map.values()).slice(0, 8);
  }, [batches]);

  const handlePickFolder = async (setter: (val: string) => void) => {
    const picked = await api.pickLocalPaths(true, false).catch(() => []);
    if (picked.length > 0) setter(picked[0]);
  };

  const handleScanFolder = async () => {
    if (!folderPath.trim()) {
      setErrorMsg("请先选择或填写需要整理的本地文件夹路径");
      return;
    }
    setScanning(true);
    setErrorMsg(null);
    setStatusMsg(null);
    setLastBatch(null);
    try {
      const res = await api.organizerScanFolder(folderPath.trim(), namingStyle, organizeMode);
      setPlan(res);
      setEditableItems(res.items);
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setScanning(false);
    }
  };

  const handleExecuteTidyPlan = async () => {
    const selected = editableItems.filter((i) => i.selected);
    if (selected.length === 0) return;
    setApplying(true);
    setErrorMsg(null);
    try {
      const sum = await api.organizerExecutePlan(
        selected.map((it) => ({
          entryId: it.entryId ?? null,
          originalPath: it.originalPath,
          proposedDir: it.proposedDir,
          proposedName: it.proposedName,
          actionMode: it.actionMode,
          matterCode: it.matterCode,
          stageFolder: it.stageFolder,
          langVariant: it.langVariant,
          audienceScope: it.audienceScope,
          pinLabel: it.pinLabel,
          docDate: it.docDate,
          matchedRuleName: it.matchedRuleName ?? null,
        }))
      );
      setLastBatch(sum);
      setStatusMsg(
        `已完成物理整卷：移动 ${sum.movedCount}，改名 ${sum.renamedCount}，复制 ${sum.copiedCount}（支持下方 1-Click 撤销）`
      );
      onTriggerSeal("智能物理整卷已完成", `批次 ${sum.batchId} · 处理 ${sum.appliedCount} 份文件`, "gold");
      await loadAuxData();
      onDone();
      // Rescan to reflect new Tidy Score cleanly
      const updatedPlan = await api.organizerScanFolder(folderPath.trim(), namingStyle, organizeMode).catch(() => null);
      if (updatedPlan) {
        setPlan(updatedPlan);
        setEditableItems(updatedPlan.items);
      }
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setApplying(false);
    }
  };

  const handleUndoBatch = async (batchId: string) => {
    setErrorMsg(null);
    try {
      const res = await api.organizerUndoBatch(batchId);
      setStatusMsg(`已撤销批次 ${batchId}：恢复 ${res.restoredCount} 项文件与备份`);
      onTriggerSeal("已一键撤销整卷操作", `还原 ${res.restoredCount} 份原文件与元数据`, "gold");
      await loadAuxData();
      onDone();
      if (folderPath.trim() && tab === "tidy") {
        const rescan = await api.organizerScanFolder(folderPath.trim(), namingStyle, organizeMode).catch(() => null);
        if (rescan) {
          setPlan(rescan);
          setEditableItems(rescan.items);
        }
      }
      if (selectedTargetId && tab === "sync") {
        const prev = await api.syncTargetPreview(selectedTargetId).catch(() => null);
        if (prev) setSyncPreview(prev);
      }
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const resetRuleForm = () => {
    setEditingRuleId(null);
    setRName("");
    setRWatchedFolder("");
    setRMatchMode("all");
    setRConditions([]);
    setRCondVal("");
    setRActionMode("move");
    setRStageFolder("");
    setRLangVariant("");
    setRAudienceScope("");
    setRPinLabel("");
    setRDestRoot("");
    setRPriority(10);
  };

  const handleSaveRule = async () => {
    if (!rName.trim()) {
      setErrorMsg("请填写规则名称");
      return;
    }
    const conds =
      rConditions.length > 0
        ? rConditions
        : rCondVal.trim()
          ? [{ field: rCondField, value: rCondVal.trim() }]
          : [];
    setErrorMsg(null);
    try {
      await api.organizerUpsertRule({
        id: editingRuleId,
        name: rName.trim(),
        watchedFolder: rWatchedFolder.trim(),
        enabled: true,
        matchMode: rMatchMode,
        conditions: conds,
        actions: {
          actionMode: rActionMode,
          stageFolder: rStageFolder,
          namingStyle: "legal_standard",
          pinLabel: rPinLabel,
          langVariant: rLangVariant,
          audienceScope: rAudienceScope,
          destRoot: rDestRoot.trim(),
        },
        priority: rPriority,
      });
      resetRuleForm();
      await loadAuxData();
      setStatusMsg("自动整理规则已保存");
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleDryRunRules = async () => {
    if (!ruleFolder.trim()) {
      setErrorMsg("请先指定要测试规则的文件夹路径");
      return;
    }
    setRuleBusy(true);
    setErrorMsg(null);
    try {
      const res = await api.organizerDryRunRules(ruleFolder.trim());
      setRulePlan(res);
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setRuleBusy(false);
    }
  };

  const handleRunRulesNow = async () => {
    if (!ruleFolder.trim()) return;
    setRuleBusy(true);
    setErrorMsg(null);
    try {
      const sum = await api.organizerRunRules(ruleFolder.trim());
      setStatusMsg(`Forel 规则已执行：命中处理 ${sum.appliedCount} 项（批次 ${sum.batchId} 可撤销）`);
      onTriggerSeal("自动规则执行完成", `命中 ${sum.appliedCount} 份文件 · 批次 ${sum.batchId}`, "gold");
      await loadAuxData();
      onDone();
      const after = await api.organizerDryRunRules(ruleFolder.trim()).catch(() => null);
      setRulePlan(after);
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setRuleBusy(false);
    }
  };

  const handlePreviewSyncTarget = async (targetId: number) => {
    setSelectedTargetId(targetId);
    setSyncBusy(true);
    setErrorMsg(null);
    setSyncExecResult(null);
    try {
      const res = await api.syncTargetPreview(targetId);
      setSyncPreview(res);
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setSyncBusy(false);
    }
  };

  const handleExecuteSyncTarget = async () => {
    if (!selectedTargetId) return;
    setSyncBusy(true);
    setErrorMsg(null);
    try {
      const res = await api.syncTargetExecute(selectedTargetId, pushMissing, pushOutdated, pullExtra);
      setSyncExecResult(res);
      setStatusMsg(
        `镜像同步完成：新推 ${res.pushedCount}，安全覆盖 ${res.updatedCount}，拉回 ${res.pulledCount}${
          res.backupDir ? "（旧版已备份至 .casy_backup）" : ""
        }`
      );
      onTriggerSeal(
        "双轨镜像同步完成",
        `推送 ${res.pushedCount + res.updatedCount} · 拉回 ${res.pulledCount}`,
        "gold"
      );
      await loadAuxData();
      onDone();
      await handlePreviewSyncTarget(selectedTargetId);
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setSyncBusy(false);
    }
  };

  const handleCreateSyncTarget = async () => {
    if (!sName.trim() || !sTarget.trim()) {
      setErrorMsg("请填写同步目标名称与共享/交付目录路径");
      return;
    }
    setErrorMsg(null);
    try {
      const saved = await api.syncTargetUpsert({
        id: null,
        name: sName.trim(),
        matterCode: sMatter.trim(),
        targetRole: sRole,
        sourceRootPath: sSource.trim(),
        targetRootPath: sTarget.trim(),
        filterStage: "",
        filterPin: "",
        preserveStageSubdirs: sPreserveSubdirs,
        enabled: true,
      });
      setNewSyncOpen(false);
      setSName("");
      setSTarget("");
      await loadAuxData();
      await handlePreviewSyncTarget(saved.id);
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  if (!open) return null;

  const selectedCount = editableItems.filter((x) => x.selected).length;
  const tone = plan ? scoreTone(plan.tidyScore) : null;

  return (
    <div
      className="casy-backdrop"
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 88,
        background: "var(--c-overlay)",
        display: "flex",
        justifyContent: "center",
        alignItems: "center",
        padding: 20,
      }}
      onClick={onClose}
    >
      <div
        className="casy-dialog ui-card"
        onClick={(e) => e.stopPropagation()}
        style={{
          width: "min(1140px, 95vw)",
          height: "min(86vh, 840px)",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
        }}
      >
        {/* Header */}
        <div
          style={{
            padding: "12px 18px",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 12,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <Wand2 size={16} style={{ color: "var(--c-primary)" }} />
            <strong style={{ fontSize: 15 }}>本地物理整卷、自动规则与双轨镜像中心</strong>
            <div className="seg-tabs" role="tablist" style={{ marginLeft: 8 }}>
              <button
                type="button"
                className={`seg-tab ${tab === "tidy" ? "is-active" : ""}`}
                onClick={() => setTab("tidy")}
              >
                <Sparkles size={12} /> 智能物理整卷
              </button>
              <button
                type="button"
                className={`seg-tab ${tab === "rules" ? "is-active" : ""}`}
                onClick={() => setTab("rules")}
              >
                <Play size={12} /> 自动整理规则
              </button>
              <button
                type="button"
                className={`seg-tab ${tab === "sync" ? "is-active" : ""}`}
                onClick={() => setTab("sync")}
              >
                <FolderSync size={12} /> 镜像同步与双语交付
              </button>
            </div>
          </div>
          <button type="button" className="btn-ghost" onClick={onClose}>
            <X size={15} />
          </button>
        </div>

        {(errorMsg || statusMsg) && (
          <div
            style={{
              padding: "8px 18px",
              fontSize: 12,
              background: errorMsg
                ? "color-mix(in srgb, var(--c-danger) 10%, var(--c-bg-page))"
                : "color-mix(in srgb, var(--c-success) 10%, var(--c-bg-page))",
              color: errorMsg ? "var(--c-danger)" : "var(--c-success)",
              borderBottom: "1px solid var(--c-border-light)",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
            }}
          >
            <span>{errorMsg || statusMsg}</span>
            <button
              type="button"
              className="btn-ghost"
              style={{ padding: 2 }}
              onClick={() => {
                setErrorMsg(null);
                setStatusMsg(null);
              }}
            >
              <X size={12} />
            </button>
          </div>
        )}

        {/* Body */}
        <div style={{ flex: 1, overflowY: "auto", padding: 16, display: "flex", flexDirection: "column", gap: 12 }}>
          {/* TAB 1: Arrayo Smart Physical Tidy */}
          {tab === "tidy" && (
            <>
              <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
                <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                  <input
                    className="input-token font-mono-code"
                    style={{ flex: 1, minWidth: 260, fontSize: 12 }}
                    placeholder="输入或选择需要物理整卷的本地目录（如 NAS 拷贝文件夹 / 下载散件箱）"
                    value={folderPath}
                    onChange={(e) => setFolderPath(e.target.value)}
                  />
                  <button type="button" className="btn-secondary" onClick={() => void handlePickFolder(setFolderPath)}>
                    <FolderOpen size={13} /> 选择目录
                  </button>
                  {sandboxMockDir && (
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => setFolderPath(`${sandboxMockDir}/待整卷散乱收件夹`)}
                    >
                      填入沙盒散乱收件夹
                    </button>
                  )}
                  <CustomSelect
                    compact
                    value={namingStyle}
                    onChange={(v) => setNamingStyle(v as "legal_standard" | "date_first")}
                    options={[
                      { value: "legal_standard", label: "命名风格：办案规范（案号_角色_标题_日期）" },
                      { value: "date_first", label: "命名风格：日期前置（YYYY-MM-DD_案号_EN_标题）" },
                    ]}
                  />
                  <CustomSelect
                    compact
                    value={organizeMode}
                    onChange={(v) =>
                      setOrganizeMode(v as "in_place_stage" | "rename_only" | "vault_route")
                    }
                    options={[
                      { value: "in_place_stage", label: "归整模式：原地分案/六阶段子目录" },
                      { value: "rename_only", label: "归整模式：仅规范文件名（不移动路径）" },
                      { value: "vault_route", label: "归整模式：归入 Casy 主归档库" },
                    ]}
                  />
                  <button type="button" className="btn-primary" disabled={scanning} onClick={() => void handleScanFolder()}>
                    <RefreshCw size={13} /> {scanning ? "扫描评分中..." : "扫描并生成整卷方案"}
                  </button>
                </div>
              </div>

              {plan && tone && (
                <div
                  className="ui-card"
                  style={{
                    padding: 12,
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    flexWrap: "wrap",
                    gap: 10,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 14 }}>
                    <div
                      style={{
                        padding: "6px 12px",
                        borderRadius: 10,
                        background: tone.bg,
                        color: tone.color,
                        fontWeight: 700,
                        fontSize: 14,
                      }}
                    >
                      Tidy Score: <span className="tabular-nums">{plan.tidyScore}</span> / 100 · {tone.label}
                    </div>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", display: "flex", gap: 12 }}>
                      <span>共 {plan.totalFiles} 份</span>
                      <span>待重命名 {plan.messyNameCount}</span>
                      <span>从正文/mtime补日期 {plan.missingDateCount}</span>
                      <span>散落根目录 {plan.looseRootCount}</span>
                      <span>SHA重复 {plan.duplicateShaCount}</span>
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 12 }}
                      onClick={() =>
                        setEditableItems((prev) =>
                          prev.map((x) => ({ ...x, selected: !prev.every((p) => p.selected) }))
                        )
                      }
                    >
                      全选 / 取消
                    </button>
                    <button
                      type="button"
                      className="btn-primary"
                      disabled={applying || selectedCount === 0}
                      onClick={() => void handleExecuteTidyPlan()}
                    >
                      <CheckCircle2 size={13} /> {applying ? "物理整卷执行中..." : `确认物理执行 (${selectedCount})`}
                    </button>
                  </div>
                </div>
              )}

              {lastBatch && (
                <div
                  className="ui-panel-subtle"
                  style={{
                    padding: "8px 12px",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    fontSize: 12,
                  }}
                >
                  <span>
                    已生成批次 <code className="font-mono-code">{lastBatch.batchId}</code>：成功 {lastBatch.appliedCount} 项
                    {lastBatch.errors.length > 0 ? `，异常 ${lastBatch.errors.length} 项` : ""}
                  </span>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5 }}
                    onClick={() => void handleUndoBatch(lastBatch.batchId)}
                  >
                    <RotateCcw size={12} /> 1-Click 撤销本批
                  </button>
                </div>
              )}

              {editableItems.length > 0 && (
                <div className="ui-card" style={{ overflowX: "auto" }}>
                  <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 12 }}>
                    <thead>
                      <tr style={{ background: "var(--c-bg-subtle)", textAlign: "left" }}>
                        <th style={{ padding: "8px 10px", width: 32 }} />
                        <th style={{ padding: "8px 10px" }}>原文件名 & 线索</th>
                        <th style={{ padding: "8px 10px" }}>建议新文件名（可直接改写）</th>
                        <th style={{ padding: "8px 10px" }}>目标归置目录</th>
                      </tr>
                    </thead>
                    <tbody>
                      {editableItems.map((it, idx) => (
                        <tr key={it.originalPath} style={{ borderTop: "1px solid var(--c-border-light)" }}>
                          <td style={{ padding: "7px 10px", verticalAlign: "top" }}>
                            <input
                              type="checkbox"
                              checked={it.selected}
                              onChange={(e) => {
                                const ck = e.target.checked;
                                setEditableItems((prev) =>
                                  prev.map((x, j) => (j === idx ? { ...x, selected: ck } : x))
                                );
                              }}
                            />
                          </td>
                          <td style={{ padding: "7px 10px", maxWidth: 280 }}>
                            <div style={{ fontWeight: 600, wordBreak: "break-all" }}>{it.originalName}</div>
                            <div style={{ display: "flex", gap: 5, flexWrap: "wrap", marginTop: 3 }}>
                              {it.matterCode && <span className="dl-chip">{it.matterCode}</span>}
                              <span className="dl-chip">{it.langVariant} / {it.audienceScope}</span>
                              {it.docDate && <span className="dl-chip">{it.docDate} ({it.dateSource})</span>}
                              {it.isDuplicate && (
                                <span className="dl-chip dl-chip--r1">SHA重复</span>
                              )}
                            </div>
                          </td>
                          <td style={{ padding: "7px 10px", minWidth: 260 }}>
                            <input
                              className="input-token font-mono-code"
                              style={{ width: "100%", fontSize: 11.5 }}
                              value={it.proposedName}
                              onChange={(e) => {
                                const val = e.target.value;
                                setEditableItems((prev) =>
                                  prev.map((x, j) =>
                                    j === idx
                                      ? {
                                          ...x,
                                          proposedName: val,
                                          proposedPath: `${x.proposedDir}/${val}`,
                                        }
                                      : x
                                  )
                                );
                              }}
                            />
                          </td>
                          <td style={{ padding: "7px 10px", fontSize: 11, color: "var(--c-text-secondary)" }}>
                            <div>{it.stageFolder}</div>
                            <div className="font-mono-code" style={{ wordBreak: "break-all" }}>
                              {it.proposedDir}
                            </div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}

              {groupedBatches.length > 0 && (
                <div className="ui-panel-subtle" style={{ padding: 10 }}>
                  <div style={{ fontSize: 12, fontWeight: 700, marginBottom: 6 }}>最近物理整卷与同步批次（支持 1-Click 撤销）</div>
                  <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                    {groupedBatches.map((b) => (
                      <div
                        key={b.batchId}
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          fontSize: 11.5,
                          padding: "4px 6px",
                          background: "var(--c-bg-page)",
                          borderRadius: 6,
                        }}
                      >
                        <span>
                          <code className="font-mono-code">{b.batchId}</code> · {b.ruleName} · {b.count} 项 ·{" "}
                          {b.createdAt.slice(0, 16)}
                        </span>
                        {b.undone ? (
                          <span style={{ color: "var(--c-text-muted)" }}>已撤销</span>
                        ) : (
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ fontSize: 11, padding: "2px 8px" }}
                            onClick={() => void handleUndoBatch(b.batchId)}
                          >
                            <RotateCcw size={11} /> 撤销还原
                          </button>
                        )}
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </>
          )}

          {/* TAB 2: Forel Automation Rules */}
          {tab === "rules" && (
            <>
              <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                <input
                  className="input-token font-mono-code"
                  style={{ flex: 1, minWidth: 260, fontSize: 12 }}
                  placeholder="输入待运行 Forel 规则的监听目录路径"
                  value={ruleFolder}
                  onChange={(e) => setRuleFolder(e.target.value)}
                />
                <button type="button" className="btn-secondary" onClick={() => void handlePickFolder(setRuleFolder)}>
                  <FolderOpen size={13} /> 选择目录
                </button>
                {sandboxMockDir && (
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => setRuleFolder(`${sandboxMockDir}/待整卷散乱收件夹`)}
                  >
                    填入沙盒收件夹
                  </button>
                )}
                <button type="button" className="btn-secondary" disabled={ruleBusy} onClick={() => void handleDryRunRules()}>
                  🧪 Dry Run 零写入预演
                </button>
                <button type="button" className="btn-primary" disabled={ruleBusy} onClick={() => void handleRunRulesNow()}>
                  <Play size={13} /> 立即执行规则 (Run Now)
                </button>
              </div>

              {rulePlan && (
                <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", fontSize: 12.5 }}>
                    <strong>规则匹配预演结果：命中 {rulePlan.items.length} 份文件（零磁盘改动）</strong>
                    <span className="font-mono-code">{rulePlan.folderPath}</span>
                  </div>
                  {rulePlan.warnings.map((w, i) => (
                    <div
                      key={i}
                      style={{
                        padding: "6px 10px",
                        borderRadius: 6,
                        background: "color-mix(in srgb, var(--c-warning) 12%, transparent)",
                        color: "var(--c-warning)",
                        fontSize: 12,
                        display: "flex",
                        alignItems: "center",
                        gap: 6,
                      }}
                    >
                      <AlertTriangle size={13} /> {w}
                    </div>
                  ))}
                  {rulePlan.items.map((it) => (
                    <div
                      key={it.originalPath}
                      style={{
                        display: "flex",
                        justifyContent: "space-between",
                        alignItems: "center",
                        gap: 8,
                        fontSize: 12,
                        padding: "5px 8px",
                        borderTop: "1px solid var(--c-border-light)",
                      }}
                    >
                      <div>
                        <span style={{ fontWeight: 600 }}>{it.originalName}</span>{" "}
                        <span className="dl-chip">{it.matchedRuleName}</span>{" "}
                        <span className="dl-chip">{it.actionMode}</span>
                      </div>
                      <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                        <ArrowRight size={11} style={{ verticalAlign: "-2px" }} /> {it.proposedPath}
                      </span>
                    </div>
                  ))}
                </div>
              )}

              {/* Saved Rules + Creator */}
              <div style={{ display: "grid", gridTemplateColumns: "1.15fr 0.85fr", gap: 12 }}>
                <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
                  <strong style={{ fontSize: 13 }}>已配置规则 ({rules.length})</strong>
                  {rules.map((r) => (
                    <div
                      key={r.id}
                      style={{
                        border: "1px solid var(--c-border-light)",
                        borderRadius: 8,
                        padding: "8px 10px",
                        display: "flex",
                        flexDirection: "column",
                        gap: 4,
                        fontSize: 12,
                      }}
                    >
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                        <strong>
                          #{r.priority} {r.name}
                        </strong>
                        <div style={{ display: "flex", gap: 6 }}>
                          <span className="dl-chip">{r.matchMode === "any" ? "满足任一" : "全部满足"}</span>
                          <span className="dl-chip">{r.actions.actionMode || "move"}</span>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: 2 }}
                            onClick={async () => {
                              try {
                                await api.organizerDeleteRule(r.id);
                                await loadAuxData();
                              } catch (e) {
                                setErrorMsg(String(e));
                              }
                            }}
                          >
                            <Trash2 size={12} />
                          </button>
                        </div>
                      </div>
                      <div style={{ color: "var(--c-text-secondary)", fontSize: 11 }}>
                        条件：
                        {r.conditions.map((c) => `${c.field}="${c.value}"`).join(r.matchMode === "any" ? " OR " : " AND ")}
                      </div>
                      <div style={{ color: "var(--c-text-secondary)", fontSize: 11 }}>
                        动作：
                        {[
                          r.actions.stageFolder && `目录→${r.actions.stageFolder}`,
                          r.actions.langVariant && `语言→${r.actions.langVariant}`,
                          r.actions.audienceScope && `面向→${r.actions.audienceScope}`,
                          r.actions.pinLabel && `标签→${r.actions.pinLabel}`,
                          r.actions.destRoot && `目标→${r.actions.destRoot}`,
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </div>
                    </div>
                  ))}
                </div>

                <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8, fontSize: 12 }}>
                  <strong style={{ fontSize: 13 }}>新建自动归档规则</strong>
                  <input
                    className="input-token"
                    placeholder="规则名称，如：法院传票自动标庭审必带"
                    value={rName}
                    onChange={(e) => setRName(e.target.value)}
                  />
                  <input
                    className="input-token font-mono-code"
                    placeholder="监听目录（留空则对所有扫描目录生效）"
                    value={rWatchedFolder}
                    onChange={(e) => setRWatchedFolder(e.target.value)}
                  />
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
                    <CustomSelect
                      compact
                      width="100%"
                      value={rMatchMode}
                      onChange={(v) => setRMatchMode(v as "all" | "any")}
                      options={[
                        { value: "all", label: "匹配模式：全部满足 (ALL)" },
                        { value: "any", label: "匹配模式：任一满足 (ANY)" },
                      ]}
                    />
                    <input
                      type="number"
                      className="input-token"
                      value={rPriority}
                      onChange={(e) => setRPriority(Number(e.target.value) || 10)}
                      placeholder="优先级"
                    />
                  </div>
                  <div style={{ display: "flex", gap: 6 }}>
                    <CustomSelect
                      compact
                      width={130}
                      value={rCondField}
                      onChange={setRCondField}
                      options={[
                        { value: "filename_contains", label: "文件名包含" },
                        { value: "content_contains", label: "正文包含" },
                        { value: "ext_equals", label: "扩展名等于" },
                        { value: "name_regex", label: "正则匹配" },
                      ]}
                    />
                    <input
                      className="input-token"
                      style={{ flex: 1 }}
                      placeholder="关键字（支持 | 分隔多词）"
                      value={rCondVal}
                      onChange={(e) => setRCondVal(e.target.value)}
                    />
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => {
                        if (!rCondVal.trim()) return;
                        setRConditions((prev) => [...prev, { field: rCondField, value: rCondVal.trim() }]);
                        setRCondVal("");
                      }}
                    >
                      <Plus size={12} /> 加条件
                    </button>
                  </div>
                  {rConditions.length > 0 && (
                    <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                      {rConditions.map((c, idx) => (
                        <span key={idx} className="dl-chip">
                          {c.field}:{c.value}
                        </span>
                      ))}
                    </div>
                  )}
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
                    <CustomSelect
                      compact
                      width="100%"
                      value={rActionMode}
                      onChange={setRActionMode}
                      options={[
                        { value: "move", label: "动作：移动并改名" },
                        { value: "copy", label: "动作：复制备份" },
                        { value: "rename_only", label: "动作：仅规范改名" },
                        { value: "tag_only", label: "动作：仅打标不移动" },
                      ]}
                    />
                    <CustomSelect
                      compact
                      width="100%"
                      value={rStageFolder}
                      onChange={setRStageFolder}
                      options={[
                        { value: "", label: "自动识别六阶段目录" },
                        ...CANONICAL_STAGES.map((s) => ({ value: s, label: s })),
                      ]}
                    />
                  </div>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 6 }}>
                    <CustomSelect
                      compact
                      width="100%"
                      value={rLangVariant}
                      onChange={setRLangVariant}
                      options={[
                        { value: "", label: "语言不强制" },
                        { value: "ZH", label: "ZH 中文" },
                        { value: "EN", label: "EN 英文" },
                        { value: "BI", label: "BI 双语" },
                      ]}
                    />
                    <CustomSelect
                      compact
                      width="100%"
                      value={rAudienceScope}
                      onChange={setRAudienceScope}
                      options={[
                        { value: "", label: "面向不强制" },
                        { value: "official", label: "official 官方" },
                        { value: "client", label: "client 客户" },
                        { value: "internal", label: "internal 内部" },
                      ]}
                    />
                    <input
                      className="input-token"
                      placeholder="重点标签，如 庭审必带"
                      value={rPinLabel}
                      onChange={(e) => setRPinLabel(e.target.value)}
                    />
                  </div>
                  <input
                    className="input-token font-mono-code"
                    placeholder="自定义目标根目录（留空=Casy归档库/{matterCode}）"
                    value={rDestRoot}
                    onChange={(e) => setRDestRoot(e.target.value)}
                  />
                  <button type="button" className="btn-primary" onClick={() => void handleSaveRule()}>
                    保存规则
                  </button>
                </div>
              </div>
            </>
          )}

          {/* TAB 3: Mirror Sync & Bilingual Delivery */}
          {tab === "sync" && (
            <>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontSize: 12.5, color: "var(--c-text-secondary)" }}>
                  管理「律所共享盘（自动排除内部草稿）」与「客户英文交付目录（仅同步 EN / BI / client 件）」，每次覆盖前自动备份至{" "}
                  <code className="font-mono-code">.casy_backup</code>。
                </span>
                <button type="button" className="btn-secondary" onClick={() => setNewSyncOpen((v) => !v)}>
                  <Plus size={13} /> {newSyncOpen ? "收起新建" : "新建镜像同步目标"}
                </button>
              </div>

              {newSyncOpen && (
                <div className="ui-card" style={{ padding: 12, display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8, fontSize: 12 }}>
                  <input
                    className="input-token"
                    placeholder="名称，如：XL-103 律所共享盘"
                    value={sName}
                    onChange={(e) => setSName(e.target.value)}
                  />
                  <CustomSelect
                    compact
                    width="100%"
                    value={sMatter}
                    onChange={setSMatter}
                    options={[
                      { value: "", label: "全部案件" },
                      ...matters.map((m) => ({
                        value: m.matterCode,
                        label: `${m.matterCode} · ${m.clientGroup}`,
                      })),
                    ]}
                  />
                  <CustomSelect
                    compact
                    width="100%"
                    value={sRole}
                    onChange={(v) => setSRole(v as "firm_share" | "client_en_pack" | "custom")}
                    options={[
                      { value: "firm_share", label: "律所共享盘（排除 internal 草稿）" },
                      { value: "client_en_pack", label: "客户英文交付（仅 EN/BI/client）" },
                      { value: "custom", label: "全量镜像（custom）" },
                    ]}
                  />
                  <div style={{ display: "flex", gap: 4 }}>
                    <input
                      className="input-token font-mono-code"
                      style={{ flex: 1 }}
                      placeholder="本地主案卷拉回目录（可选）"
                      value={sSource}
                      onChange={(e) => setSSource(e.target.value)}
                    />
                    <button type="button" className="btn-secondary" onClick={() => void handlePickFolder(setSSource)}>
                      浏览
                    </button>
                  </div>
                  <div style={{ display: "flex", gap: 4 }}>
                    <input
                      className="input-token font-mono-code"
                      style={{ flex: 1 }}
                      placeholder="目标共享盘 / 客户交付目录路径"
                      value={sTarget}
                      onChange={(e) => setSTarget(e.target.value)}
                    />
                    <button type="button" className="btn-secondary" onClick={() => void handlePickFolder(setSTarget)}>
                      浏览
                    </button>
                  </div>
                  <div style={{ display: "flex", gap: 8, alignItems: "center", justifyContent: "space-between" }}>
                    <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
                      <input
                        type="checkbox"
                        checked={sPreserveSubdirs}
                        onChange={(e) => setSPreserveSubdirs(e.target.checked)}
                      />
                      保持六阶段子目录
                    </label>
                    <button type="button" className="btn-primary" onClick={() => void handleCreateSyncTarget()}>
                      保存同步目标
                    </button>
                  </div>
                </div>
              )}

              <div style={{ display: "grid", gridTemplateColumns: "0.9fr 1.1fr", gap: 12 }}>
                <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
                  <strong style={{ fontSize: 13 }}>同步目标 ({syncTargets.length})</strong>
                  {syncTargets.length === 0 ? (
                    <div style={{ fontSize: 12, color: "var(--c-text-muted)" }}>
                      暂无同步目标，点击右上角「新建镜像同步目标」添加。
                    </div>
                  ) : (
                    syncTargets.map((t) => (
                      <div
                        key={t.id}
                        style={{
                          padding: "8px 10px",
                          borderRadius: 8,
                          border:
                            selectedTargetId === t.id
                              ? "1.5px solid var(--c-primary)"
                              : "1px solid var(--c-border-light)",
                          background: selectedTargetId === t.id ? "var(--c-bg-selected)" : "var(--c-bg-page)",
                          fontSize: 12,
                          display: "flex",
                          flexDirection: "column",
                          gap: 4,
                        }}
                      >
                        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                          <strong>{t.name}</strong>
                          <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                            <span className="dl-chip">
                              {t.targetRole === "firm_share" ? "共享盘" : t.targetRole === "client_en_pack" ? "英文交付" : "自定义"}
                            </span>
                            {t.matterCode && <span className="dl-chip">{t.matterCode}</span>}
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ padding: 2 }}
                              onClick={async () => {
                                try {
                                  await api.syncTargetDelete(t.id);
                                  if (selectedTargetId === t.id) {
                                    setSelectedTargetId(null);
                                    setSyncPreview(null);
                                  }
                                  await loadAuxData();
                                } catch (e) {
                                  setErrorMsg(String(e));
                                }
                              }}
                            >
                              <Trash2 size={12} />
                            </button>
                          </div>
                        </div>
                        <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", wordBreak: "break-all" }}>
                          {t.targetRootPath}
                        </div>
                        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginTop: 2 }}>
                          <span style={{ fontSize: 11, color: t.targetOnline ? "var(--c-success)" : "var(--c-danger)" }}>
                            {t.targetOnline ? "● 挂载路径在线" : "○ 目标离线/不可写"}
                          </span>
                          <button
                            type="button"
                            className="btn-secondary"
                            style={{ fontSize: 11, padding: "2px 8px" }}
                            disabled={syncBusy}
                            onClick={() => void handlePreviewSyncTarget(t.id)}
                          >
                            对比 Diff 预演
                          </button>
                        </div>
                      </div>
                    ))
                  )}
                </div>

                <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
                  <strong style={{ fontSize: 13 }}>同步差异预演与安全执行</strong>
                  {!syncPreview ? (
                    <div style={{ fontSize: 12, color: "var(--c-text-muted)", padding: 16 }}>
                      请点击左侧任意同步目标的「对比 Diff 预演」查看本地与共享/交付目录的精确差异。
                    </div>
                  ) : (
                    <>
                      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", fontSize: 12 }}>
                        <span className="dl-chip dl-chip--r2">待推送新增 {syncPreview.missingCount}</span>
                        <span className="dl-chip dl-chip--r1">待覆盖更新 {syncPreview.outdatedCount}</span>
                        <span className="dl-chip dl-chip--r3">共享盘新增待拉回 {syncPreview.extraCount}</span>
                        <span className="dl-chip">已对齐 {syncPreview.syncedCount}</span>
                      </div>

                      {syncPreview.warnings.map((w, idx) => (
                        <div key={idx} style={{ fontSize: 12, color: "var(--c-warning)" }}>
                          <AlertTriangle size={12} style={{ verticalAlign: "-2px" }} /> {w}
                        </div>
                      ))}

                      <div style={{ display: "flex", gap: 12, fontSize: 12, flexWrap: "wrap" }}>
                        <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
                          <input type="checkbox" checked={pushMissing} onChange={(e) => setPushMissing(e.target.checked)} />
                          推送新增文件
                        </label>
                        <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
                          <input type="checkbox" checked={pushOutdated} onChange={(e) => setPushOutdated(e.target.checked)} />
                          覆盖旧版（备份至 .casy_backup）
                        </label>
                        <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
                          <input type="checkbox" checked={pullExtra} onChange={(e) => setPullExtra(e.target.checked)} />
                          拉回同事新增文件入 Casy
                        </label>
                      </div>

                      <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                        <button
                          type="button"
                          className="btn-primary"
                          disabled={syncBusy || !syncPreview.target.targetOnline}
                          onClick={() => void handleExecuteSyncTarget()}
                        >
                          <Globe size={13} /> {syncBusy ? "同步执行中..." : "执行安全镜像同步"}
                        </button>
                        {syncExecResult && (
                          <button
                            type="button"
                            className="btn-secondary"
                            onClick={() => void handleUndoBatch(syncExecResult.batchId)}
                          >
                            <RotateCcw size={12} /> 撤销本次同步
                          </button>
                        )}
                      </div>

                      <div style={{ maxHeight: 300, overflowY: "auto", borderTop: "1px solid var(--c-border-light)", paddingTop: 6 }}>
                        {syncPreview.items.map((it) => (
                          <div
                            key={`${it.status}-${it.relPath}`}
                            style={{
                              display: "flex",
                              justifyContent: "space-between",
                              alignItems: "center",
                              gap: 8,
                              padding: "5px 4px",
                              borderBottom: "1px solid var(--c-border-light)",
                              fontSize: 11.5,
                            }}
                          >
                            <div style={{ minWidth: 0 }}>
                              <div className="font-mono-code" style={{ fontWeight: 600, wordBreak: "break-all" }}>
                                {it.relPath}
                              </div>
                              <div style={{ color: "var(--c-text-secondary)", fontSize: 10.5 }}>
                                {it.langVariant || "ZH"} · {it.audienceScope}
                              </div>
                            </div>
                            <span
                              className={`dl-chip ${
                                it.status === "outdated_in_target"
                                  ? "dl-chip--r1"
                                  : it.status === "missing_in_target"
                                    ? "dl-chip--r2"
                                    : it.status === "extra_in_target"
                                      ? "dl-chip--r3"
                                      : ""
                              }`}
                            >
                              {it.status === "missing_in_target"
                                ? "待推送"
                                : it.status === "outdated_in_target"
                                  ? "待更新(需备份)"
                                  : it.status === "extra_in_target"
                                    ? "同事新增"
                                    : "已同步"}
                            </span>
                          </div>
                        ))}
                      </div>
                    </>
                  )}
                </div>
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
};
