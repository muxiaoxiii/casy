import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Calculator,
  CalendarClock,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  FileText,
  FolderKanban,
  GitBranch,
  Link2,
  Plus,
  RotateCcw,
  Save,
  Shield,
  Trash2,
  X,
} from "lucide-react";
import {
  CustomSelect,
  DeadlineChip,
  LinearPriorityBars,
  LinearStatusGlyph,
  NodeNatureBadge,
  ProjectProgressRing,
} from "./ui/Primitives";
import { api, localTodayYmd } from "../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import {
  addCalendarDays,
  formatSmartNodeDate,
  isNodeClosed,
  isWbsL1,
  subtractCalendarDays,
} from "../lib/nodeSemantics";
import {
  buildNodeInspectorSnapshot,
  isNodeInspectorDirty,
  type NodeInspectorFormFields,
} from "../views/schedule/scheduleHelpers";
import type {
  DeadlineResult,
  DossierEntry,
  NodeDependency,
  NodeDossierLinkItem,
  NodeItem,
  StatutoryRuleMeta,
} from "../lib/types";

interface Props {
  node: NodeItem | null;
  allNodes: NodeItem[];
  dossierEntries: DossierEntry[];
  onClose: () => void;
  onSaved: () => void;
  onOpenMatter: (matterCode: string) => void;
  onJumpToDossier?: (matterCode: string, entryId?: number) => void;
  onSelectNode?: (nodeCode: string) => void;
  onCompleteWithUndo: (node: NodeItem) => void;
  onDeleted: (nodeCode: string) => void;
  onTriggerSeal?: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

const KIND_OPTIONS = [
  "法定期限",
  "开庭/口审",
  "内部任务",
  "待客户决策",
  "待澄清事项",
  "工作包/阶段(WP)",
  "WBS工作项",
];
const CERTAINTY_OPTIONS = [
  "正式日期",
  "客户约定",
  "内部目标",
  "预计窗口",
  "期限待核",
  "待通知",
];
const STATUS_OPTIONS = [
  "未开始",
  "进行中",
  "待召开",
  "待核验",
  "待通知",
  "待客户确认",
  "已完成",
  "已取消",
];
const REVIEW_OPTIONS = [
  "✅ 已核对",
  "🔍 待人工核对",
  "⚠️ 期限待核",
  "⚪ 历史留痕",
];
const WBS_LEVEL_OPTIONS = [
  { value: "独立节点", label: "独立节点" },
  { value: "L1-阶段(Phase)", label: "L1-阶段(Phase)" },
  { value: "L2-模块(Module)", label: "L2-模块(Module)" },
];

export const NodeInspectorDrawer: React.FC<Props> = ({
  node,
  allNodes,
  dossierEntries,
  onClose,
  onSaved,
  onOpenMatter,
  onJumpToDossier,
  onSelectNode,
  onCompleteWithUndo,
  onDeleted,
  onTriggerSeal,
}) => {
  const [title, setTitle] = useState("");
  const [nodeKind, setNodeKind] = useState("内部任务");
  const [dateCertainty, setDateCertainty] = useState("预计窗口");
  const [status, setStatus] = useState("未开始");
  const [reviewStatus, setReviewStatus] = useState("🔍 待人工核对");
  const [startDate, setStartDate] = useState("");
  const [dueDate, setDueDate] = useState("");
  const [dueTime, setDueTime] = useState("");
  const [windowLabel, setWindowLabel] = useState("");
  const [assignee, setAssignee] = useState("");
  const [nextAction, setNextAction] = useState("");
  const [progressNote, setProgressNote] = useState("");
  const [sourceRef, setSourceRef] = useState("");
  const [wbsLevel, setWbsLevel] = useState("独立节点");
  const [parentIdStr, setParentIdStr] = useState<string>("-1");
  const [progressPct, setProgressPct] = useState<number>(0);
  const [clientVisible, setClientVisible] = useState(true);
  const [draftStart, setDraftStart] = useState("");
  const [reviewDate, setReviewDate] = useState("");
  const [sendClientDate, setSendClientDate] = useState("");

  const [saving, setSaving] = useState(false);
  const [quickSavingMsg, setQuickSavingMsg] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [baselineSnapshot, setBaselineSnapshot] = useState<NodeInspectorFormFields | null>(null);
  const [pendingDiscardAction, setPendingDiscardAction] = useState<{
    label: string;
    run: () => void;
  } | null>(null);
  const loadedNodeCodeRef = useRef<string | null>(null);
  const [scopedDocs, setScopedDocs] = useState<DossierEntry[] | null>(null);
  const [newSubtaskTitle, setNewSubtaskTitle] = useState("");
  const [addingSubtask, setAddingSubtask] = useState(false);

  // Bidirectional Node Dependencies & Dossier Links
  const [nodeDeps, setNodeDeps] = useState<NodeDependency[]>([]);
  const [depPickCode, setDepPickCode] = useState("");
  const [depError, setDepError] = useState<string | null>(null);
  const [nodeDossierLinks, setNodeDossierLinks] = useState<NodeDossierLinkItem[]>([]);
  const [bindDocId, setBindDocId] = useState("");
  const [bindDocRole, setBindDocRole] = useState("依据文书");

  // Inline statutory rule calculator
  const [calcOpen, setCalcOpen] = useState(false);
  const [rules, setRules] = useState<StatutoryRuleMeta[]>([]);
  const [ruleId, setRuleId] = useState("patent_invalid_response_1m");
  const [baseDate, setBaseDate] = useState("");
  const [calcResult, setCalcResult] = useState<DeadlineResult | null>(null);

  const lastNodeRef = useRef<NodeItem | null>(null);
  if (node) lastNodeRef.current = node;
  const activeNode = node ?? lastNodeRef.current;
  const { shouldRender, state } = useAnimatedPresence(Boolean(node), 200);

  const isDirty = useMemo(
    () =>
      isNodeInspectorDirty(
        {
          title,
          nodeKind,
          dateCertainty,
          status,
          reviewStatus,
          startDate,
          dueDate,
          dueTime,
          windowLabel,
          assignee,
          nextAction,
          progressNote,
          sourceRef,
          wbsLevel,
          parentIdStr,
          progressPct,
          clientVisible,
          draftStart,
          reviewDate,
          sendClientDate,
        },
        baselineSnapshot
      ),
    [
      title,
      nodeKind,
      dateCertainty,
      status,
      reviewStatus,
      startDate,
      dueDate,
      dueTime,
      windowLabel,
      assignee,
      nextAction,
      progressNote,
      sourceRef,
      wbsLevel,
      parentIdStr,
      progressPct,
      clientVisible,
      draftStart,
      reviewDate,
      sendClientDate,
      baselineSnapshot,
    ]
  );

  const requestCloseRef = useRef<() => void>(() => {});
  const requestSelectNodeRef = useRef<(nodeCode: string) => void>(() => {});

  useOverlayEscape(Boolean(node), () => requestCloseRef.current());

  useEffect(() => {
    if (!node) {
      loadedNodeCodeRef.current = null;
      setBaselineSnapshot(null);
      setPendingDiscardAction(null);
      return;
    }
    const isSameNode = loadedNodeCodeRef.current === node.nodeCode;
    // Never overwrite unsaved user edits on background updatedAt refresh
    if (isSameNode && isDirty) return;

    loadedNodeCodeRef.current = node.nodeCode;
    const snap = buildNodeInspectorSnapshot(node);
    setTitle(snap.title);
    setNodeKind(snap.nodeKind);
    setDateCertainty(snap.dateCertainty);
    setStatus(snap.status);
    setReviewStatus(snap.reviewStatus);
    setStartDate(snap.startDate);
    setDueDate(snap.dueDate);
    setDueTime(snap.dueTime);
    setWindowLabel(snap.windowLabel);
    setAssignee(snap.assignee);
    setNextAction(snap.nextAction);
    setProgressNote(snap.progressNote);
    setSourceRef(snap.sourceRef);
    setWbsLevel(snap.wbsLevel);
    setParentIdStr(snap.parentIdStr);
    setProgressPct(snap.progressPct);
    setClientVisible(snap.clientVisible);
    setDraftStart(snap.draftStart);
    setReviewDate(snap.reviewDate);
    setSendClientDate(snap.sendClientDate);
    setBaselineSnapshot(snap);
    setBaseDate(node.dueDate || localTodayYmd());
    setConfirmDelete(false);
    setPendingDiscardAction(null);
    setErrorMsg(null);
    setCalcOpen(false);
    setCalcResult(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [node?.nodeCode, node?.updatedAt]);

  useEffect(() => {
    if (!calcOpen || rules.length > 0) return;
    api.listDeadlineRules().then(setRules).catch(() => {});
  }, [calcOpen, rules.length]);

  const handleSaveRef = useRef<() => void>(() => {});

  const siblingNodes = useMemo(() => {
    if (!activeNode) return allNodes;
    const sameMatter = allNodes.filter((n) => n.matterCode === activeNode.matterCode);
    return sameMatter.length > 0 ? sameMatter : allNodes;
  }, [allNodes, activeNode]);

  const siblingIndex = useMemo(() => {
    if (!activeNode) return -1;
    return siblingNodes.findIndex((n) => n.nodeCode === activeNode.nodeCode);
  }, [siblingNodes, activeNode]);

  useEffect(() => {
    if (!node) return;
    const onKey = (e: KeyboardEvent) => {
      if (isImeComposing(e)) return;
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        handleSaveRef.current();
        return;
      }
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (onSelectNode && siblingNodes.length > 1 && siblingIndex >= 0) {
        if (e.key === "[") {
          e.preventDefault();
          const prev = siblingNodes[(siblingIndex - 1 + siblingNodes.length) % siblingNodes.length];
          if (prev) requestSelectNodeRef.current(prev.nodeCode);
        } else if (e.key === "]") {
          e.preventDefault();
          const next = siblingNodes[(siblingIndex + 1) % siblingNodes.length];
          if (next) requestSelectNodeRef.current(next.nodeCode);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [node, onSelectNode, siblingNodes, siblingIndex]);

  const l1Parents = useMemo(() => {
    if (!activeNode) return [];
    return allNodes.filter(
      (n) => n.matterCode === activeNode.matterCode && n.nodeCode !== activeNode.nodeCode && isWbsL1(n)
    );
  }, [allNodes, activeNode]);

  const parentPhaseNode = useMemo(() => {
    if (!activeNode?.parentId) return null;
    return allNodes.find((n) => n.id === activeNode.parentId) ?? null;
  }, [allNodes, activeNode]);

  const childNodes = useMemo(() => {
    if (!activeNode) return [];
    return allNodes.filter((n) => n.parentId === activeNode.id);
  }, [allNodes, activeNode]);

  useEffect(() => {
    const mc = activeNode?.matterCode;
    if (!mc) {
      setScopedDocs(null);
      return;
    }
    let cancelled = false;
    api
      .dossierList({ matterCode: mc, limit: 200 })
      .then((rows) => {
        if (!cancelled) setScopedDocs(rows);
      })
      .catch(() => {
        if (!cancelled) setScopedDocs(null);
      });
    return () => {
      cancelled = true;
    };
  }, [activeNode?.matterCode, dossierEntries]);

  useEffect(() => {
    const nc = node?.nodeCode;
    const mc = node?.matterCode;
    if (!nc || !mc) return;
    let cancelled = false;
    setDepError(null);
    setDepPickCode("");
    setBindDocId("");
    Promise.all([
      api.nodeDepList(mc).catch(() => [] as NodeDependency[]),
      api.nodeLinkDossierList(nc).catch(() => [] as NodeDossierLinkItem[]),
    ]).then(([deps, links]) => {
      if (!cancelled) {
        setNodeDeps(deps);
        setNodeDossierLinks(links);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [node?.nodeCode, node?.matterCode]);

  const relatedDocs = useMemo(() => {
    if (!activeNode) return [];
    const pool = scopedDocs ?? dossierEntries;
    return pool
      .filter(
        (d) =>
          d.matterCode === activeNode.matterCode ||
          d.secondaryMatters.includes(activeNode.matterCode) ||
          d.sharedMatters.includes(activeNode.matterCode)
      )
      .sort((a, b) => a.stageFolder.localeCompare(b.stageFolder))
      .slice(0, 6);
  }, [scopedDocs, dossierEntries, activeNode]);

  if (!shouldRender || !activeNode) return null;
  const displayNode = activeNode;

  const smart = formatSmartNodeDate(displayNode);
  const closed = isNodeClosed(status);

  const flashSaved = (msg: string) => {
    setQuickSavingMsg(msg);
    window.setTimeout(() => {
      setQuickSavingMsg((cur) => (cur === msg ? null : cur));
    }, 1800);
  };

  const requestGuardAction = (label: string, action: () => void) => {
    if (isDirty) {
      setPendingDiscardAction({ label, run: action });
      return;
    }
    setPendingDiscardAction(null);
    action();
  };

  const requestClose = () => {
    requestGuardAction("关闭抽屉", onClose);
  };
  requestCloseRef.current = requestClose;

  const requestSelectNode = (targetCode: string) => {
    if (!onSelectNode || targetCode === displayNode.nodeCode) return;
    requestGuardAction(`切换到 ${targetCode}`, () => onSelectNode(targetCode));
  };
  requestSelectNodeRef.current = requestSelectNode;

  const handleOpenLocalPath = (fullPath: string) => {
    void api.openLocalPath(fullPath, false).catch((e) => {
      const msg = `打开本地路径失败：${String(e)}`;
      setErrorMsg(msg);
      onTriggerSeal?.(msg, undefined, "oxblood");
    });
  };

  const handleInstantPatch = async (
    patch: Parameters<typeof api.updateNode>[1],
    msg: string
  ) => {
    try {
      await api.updateNode(displayNode.nodeCode, patch);
      if (patch.status !== undefined) setStatus(patch.status);
      if (patch.startDate !== undefined) setStartDate(patch.startDate);
      if (patch.dueDate !== undefined) setDueDate(patch.dueDate);
      if (patch.dateCertainty !== undefined) setDateCertainty(patch.dateCertainty);
      if (patch.progressPct !== undefined) setProgressPct(patch.progressPct);
      if (patch.reviewStatus !== undefined) setReviewStatus(patch.reviewStatus);
      setBaselineSnapshot((prev) =>
        prev
          ? {
              ...prev,
              ...(patch.status !== undefined ? { status: patch.status } : {}),
              ...(patch.startDate !== undefined ? { startDate: patch.startDate } : {}),
              ...(patch.dueDate !== undefined ? { dueDate: patch.dueDate } : {}),
              ...(patch.dateCertainty !== undefined ? { dateCertainty: patch.dateCertainty } : {}),
              ...(patch.progressPct !== undefined ? { progressPct: patch.progressPct } : {}),
              ...(patch.reviewStatus !== undefined ? { reviewStatus: patch.reviewStatus } : {}),
            }
          : prev
      );
      onSaved();
      flashSaved(msg);
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const computeNextMonday = () => {
    const t = localTodayYmd();
    const d = new Date(`${t}T00:00:00`);
    const dow = d.getDay();
    return addCalendarDays(t, dow === 0 ? 1 : 8 - dow);
  };

  const handleSave = async (afterSave?: () => void) => {
    if (!title.trim() || saving) return;
    setSaving(true);
    setErrorMsg(null);
    try {
      await api.updateNode(displayNode.nodeCode, {
        title: title.trim(),
        nodeKind,
        dateCertainty,
        status,
        reviewStatus,
        startDate,
        dueDate,
        dueTime,
        windowLabel,
        assignee,
        nextAction,
        progressPct,
        progressNote,
        sourceRef,
        wbsLevel,
        parentId: Number(parentIdStr),
        clientVisible,
        internalDraftStart: draftStart,
        internalReviewDate: reviewDate,
        sendClientDate,
      });
      setPendingDiscardAction(null);
      setBaselineSnapshot({
        title: title.trim(),
        nodeKind,
        dateCertainty,
        status,
        reviewStatus,
        startDate,
        dueDate,
        dueTime,
        windowLabel,
        assignee,
        nextAction,
        progressNote,
        sourceRef,
        wbsLevel,
        parentIdStr,
        progressPct,
        clientVisible,
        draftStart,
        reviewDate,
        sendClientDate,
      });
      onSaved();
      if (afterSave) {
        afterSave();
      } else {
        onClose();
      }
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setSaving(false);
    }
  };
  handleSaveRef.current = () => {
    void handleSave();
  };

  const handleCalcPreview = async () => {
    if (!baseDate) return;
    try {
      const res = await api.calculateDeadline(ruleId, baseDate);
      setCalcResult(res);
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleApplyCalc = () => {
    if (!calcResult) return;
    setDueDate(calcResult.finalDueDate);
    setDateCertainty("正式日期");
    setDraftStart(calcResult.internalDraftStart);
    setReviewDate(calcResult.internalReviewDate);
    setSendClientDate(calcResult.sendClientDate);
    const note = `依 ${calcResult.basis} 自 ${calcResult.baseDate} 起算至 ${calcResult.finalDueDate}`;
    setWindowLabel((prev) => (prev.trim() ? prev : note));
    setCalcOpen(false);
  };

  const handleAutoBackward = () => {
    if (!dueDate || dueDate.length < 10) return;
    setDraftStart(subtractCalendarDays(dueDate, 7));
    setReviewDate(subtractCalendarDays(dueDate, 4));
    setSendClientDate(subtractCalendarDays(dueDate, 2));
  };

  const handleToggleQuickDone = async () => {
    if (closed) {
      try {
        await api.updateNode(displayNode.nodeCode, { status: "进行中", progressPct: 50 });
        setStatus("进行中");
        setProgressPct(50);
        setBaselineSnapshot((prev) => (prev ? { ...prev, status: "进行中", progressPct: 50 } : prev));
        onSaved();
        flashSaved("✓ 已重新开启");
      } catch (e) {
        setErrorMsg(String(e));
      }
    } else {
      onCompleteWithUndo(displayNode);
      onClose();
    }
  };

  const handleConfirmDelete = async () => {
    try {
      await api.deleteNodes([displayNode.nodeCode]);
      onDeleted(displayNode.nodeCode);
      onClose();
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleAddSubtask = async () => {
    const t = newSubtaskTitle.trim();
    if (!t || addingSubtask) return;
    setAddingSubtask(true);
    setErrorMsg(null);
    try {
      await api.createNode({
        matterCode: displayNode.matterCode,
        parentId: displayNode.id,
        wbsLevel: "L2-模块(Module)",
        nodeKind: "WBS工作项",
        dateCertainty: "内部目标",
        title: t,
        status: "未开始",
      });
      setNewSubtaskTitle("");
      onSaved();
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setAddingSubtask(false);
    }
  };

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 75,
        background: "var(--c-overlay)",
        display: "flex",
        justifyContent: "flex-end",
      }}
      onClick={requestClose}
    >
      <aside
        onClick={(e) => e.stopPropagation()}
        className="paper-grain-surface casy-drawer-panel"
        data-state={state}
        style={{
          width: "min(540px, 94vw)",
          height: "100%",
          background: "var(--c-bg-elevated)",
          borderLeft: "1px solid var(--c-border-strong)",
          boxShadow: "var(--c-shadow-pop)",
          display: "flex",
          flexDirection: "column",
        }}
      >
        {/* Header */}
        <div
          style={{
            padding: "14px 18px",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "flex-start",
            gap: 10,
          }}
        >
          <div style={{ minWidth: 0, flex: 1 }}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 6, marginBottom: 6 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 4, fontSize: 11, color: "var(--c-text-secondary)", minWidth: 0, flexWrap: "wrap" }}>
                <span>{displayNode.clientGroup}</span>
                <span>/</span>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ padding: "1px 4px", fontSize: 11, fontWeight: 700 }}
                  onClick={() =>
                    requestGuardAction(`跳转到案件 ${displayNode.matterCode}`, () => {
                      onOpenMatter(displayNode.matterCode);
                      onClose();
                    })
                  }
                >
                  <FolderKanban size={11} /> {displayNode.matterCode}
                </button>
                {parentPhaseNode && (
                  <>
                    <span>/</span>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ padding: "1px 5px", fontSize: 11, color: "var(--c-primary)" }}
                      onClick={() => requestSelectNode(parentPhaseNode.nodeCode)}
                      title="跳转到所属 L1 阶段包"
                    >
                      <GitBranch size={11} /> {parentPhaseNode.nodeCode}
                    </button>
                  </>
                )}
                <span>/</span>
                <span className="font-mono-code" style={{ fontWeight: 700, color: "var(--c-primary)" }}>
                  {displayNode.nodeCode}
                </span>
              </div>
              {onSelectNode && siblingNodes.length > 1 && siblingIndex >= 0 && (
                <div style={{ display: "flex", alignItems: "center", gap: 2, flexShrink: 0 }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: "2px 4px" }}
                    title="上一条同案事项 ([)"
                    onClick={() => {
                      const prev = siblingNodes[(siblingIndex - 1 + siblingNodes.length) % siblingNodes.length];
                      if (prev) requestSelectNode(prev.nodeCode);
                    }}
                  >
                    <ChevronLeft size={13} />
                  </button>
                  <span className="tabular-nums" style={{ fontSize: 10.5, color: "var(--c-text-muted)" }}>
                    {siblingIndex + 1}/{siblingNodes.length}
                  </span>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: "2px 4px" }}
                    title="下一条同案事项 (])"
                    onClick={() => {
                      const next = siblingNodes[(siblingIndex + 1) % siblingNodes.length];
                      if (next) requestSelectNode(next.nodeCode);
                    }}
                  >
                    <ChevronRight size={13} />
                  </button>
                </div>
              )}
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
              <LinearPriorityBars node={displayNode} size={14} />
              <LinearStatusGlyph status={status} size={15} />
              <NodeNatureBadge node={displayNode} />
              <DeadlineChip
                daysRemaining={displayNode.daysRemaining}
                status={status}
                needsReview={displayNode.needsReview}
                dateCertainty={dateCertainty}
                dueDate={dueDate}
                windowLabel={windowLabel}
              />
              {isDirty && (
                <span className="dl-chip dl-chip--r3" style={{ fontSize: 10.5, padding: "1px 7px" }}>
                  ● 未保存改动
                </span>
              )}
            </div>
            <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 4 }}>
              当前显示时间：{smart.primaryLabel} {smart.relativeText ? `(${smart.relativeText})` : ""}
            </div>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
            <button
              type="button"
              className={closed ? "btn-secondary" : "btn-primary"}
              style={{ fontSize: 12, padding: "5px 10px" }}
              onClick={handleToggleQuickDone}
            >
              {closed ? <RotateCcw size={12} /> : <CheckCircle2 size={13} />}
              {closed ? "重新开启" : "盖章办结"}
            </button>
            <button type="button" className="btn-ghost" onClick={requestClose} aria-label="关闭节点详情">
              <X size={16} />
            </button>
          </div>
        </div>

        {/* Sticky Top Quick Status & Date Bar (Instant Auto-Save) */}
        <div
          style={{
            padding: "10px 18px",
            borderBottom: "1px solid var(--c-border)",
            background: "var(--c-bg-page)",
            display: "flex",
            flexDirection: "column",
            gap: 8,
            flexShrink: 0,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 6, flexWrap: "wrap" }}>
            <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-text-secondary)" }}>
              状态直改（点选即保存）：
            </span>
            {quickSavingMsg && (
              <span className="dl-chip dl-chip--r4" style={{ fontSize: 10.5, padding: "1px 7px" }}>
                {quickSavingMsg}
              </span>
            )}
          </div>
          <div style={{ display: "flex", gap: 5, flexWrap: "wrap" }}>
            {(["未开始", "进行中", "待客户确认", "待召开", "待核验", "已完成"] as const).map((st) => {
              const active = status === st;
              return (
                <button
                  key={st}
                  type="button"
                  className={active ? "pill-btn is-active" : "pill-btn"}
                  style={{ fontSize: 11.5, padding: "3px 9px" }}
                  onClick={() =>
                    void handleInstantPatch(
                      {
                        status: st,
                        ...(st === "已完成"
                          ? { progressPct: 100, reviewStatus: "✅ 已核对" }
                          : st === "未开始"
                          ? { progressPct: 0 }
                          : { progressPct: Math.max(progressPct || 25, 25) }),
                      },
                      `✓ 状态已保存为「${st}」`
                    )
                  }
                >
                  {st}
                </button>
              );
            })}
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
            <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-text-secondary)" }}>
              快捷排期：
            </span>
            <input
              type="date"
              className="input-token font-mono-code"
              title="开始日期（更改即保存）"
              style={{ fontSize: 11.5, padding: "2px 6px", width: 120 }}
              value={startDate}
              onChange={(e) =>
                void handleInstantPatch({ startDate: e.target.value }, "✓ 开始日期已保存")
              }
            />
            <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>→</span>
            <input
              type="date"
              className="input-token font-mono-code"
              title="截止日期（更改即保存）"
              style={{ fontSize: 11.5, padding: "2px 6px", width: 120 }}
              value={dueDate}
              onChange={(e) =>
                void handleInstantPatch(
                  {
                    dueDate: e.target.value,
                    ...(e.target.value && dateCertainty === "待通知"
                      ? { dateCertainty: "客户约定" }
                      : {}),
                  },
                  "✓ 截止日期已保存"
                )
              }
            />
            <div style={{ display: "flex", gap: 3, flexWrap: "wrap" }}>
              {[
                { label: "今天", ymd: localTodayYmd() },
                { label: "明天", ymd: addCalendarDays(localTodayYmd(), 1) },
                { label: "+3天", ymd: addCalendarDays(localTodayYmd(), 3) },
                { label: "+7天", ymd: addCalendarDays(localTodayYmd(), 7) },
                { label: "下周一", ymd: computeNextMonday() },
              ].map((chip) => (
                <button
                  key={chip.label}
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 10.5, padding: "2px 6px", borderRadius: 6, border: "1px solid var(--c-border-light)" }}
                  onClick={() =>
                    void handleInstantPatch(
                      {
                        dueDate: chip.ymd,
                        ...(dateCertainty === "待通知" ? { dateCertainty: "客户约定" } : {}),
                      },
                      `✓ 截止已改至 ${chip.ymd}`
                    )
                  }
                >
                  {chip.label}
                </button>
              ))}
              {dueDate && (
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 10.5, padding: "2px 6px", color: "var(--c-danger)" }}
                  onClick={() =>
                    void handleInstantPatch({ dueDate: "" }, "✓ 已清空截止日")
                  }
                >
                  清空
                </button>
              )}
            </div>
          </div>
        </div>

        {/* Unsaved Changes Confirmation Banner */}
        {pendingDiscardAction && (
          <div
            style={{
              padding: "9px 18px",
              background: "var(--c-warning-light)",
              borderBottom: "1px solid var(--c-warning)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 8,
              flexWrap: "wrap",
              flexShrink: 0,
            }}
          >
            <span style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)" }}>
              有未保存修改，确定放弃并{pendingDiscardAction.label}？
            </span>
            <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 11.5, padding: "3px 8px" }}
                onClick={() => setPendingDiscardAction(null)}
              >
                继续编辑
              </button>
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "3px 8px", color: "var(--c-danger)" }}
                onClick={() => {
                  const act = pendingDiscardAction;
                  setPendingDiscardAction(null);
                  act.run();
                }}
              >
                放弃修改
              </button>
              <button
                type="button"
                className="btn-primary"
                style={{ fontSize: 11.5, padding: "3px 9px" }}
                disabled={saving || !title.trim()}
                onClick={() => {
                  const act = pendingDiscardAction;
                  void handleSave(() => {
                    act.run();
                  });
                }}
              >
                保存并继续
              </button>
            </div>
          </div>
        )}

        {/* Scrollable Form Body */}
        <div style={{ flex: 1, overflowY: "auto", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 14 }}>
          {errorMsg && (
            <div style={{ padding: "8px 12px", borderRadius: 8, background: "var(--c-danger-light)", color: "var(--c-danger)", fontSize: 12 }}>
              {errorMsg}
            </div>
          )}

          <div>
            <label style={{ display: "block", fontSize: 11.5, fontWeight: 600, color: "var(--c-text-secondary)", marginBottom: 5 }}>
              节点事项标题
            </label>
            <input
              className="input-token"
              style={{ width: "100%", fontWeight: 600 }}
              value={title}
              onChange={(e) => setTitle(e.target.value)}
            />
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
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
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>日期确定性</div>
              <CustomSelect
                compact
                width="100%"
                value={dateCertainty}
                onChange={setDateCertainty}
                options={CERTAINTY_OPTIONS.map((v) => ({ value: v, label: v }))}
              />
            </div>
            <div>
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>当前状态</div>
              <CustomSelect
                compact
                width="100%"
                value={status}
                onChange={setStatus}
                options={STATUS_OPTIONS.map((v) => ({ value: v, label: v }))}
              />
            </div>
            <div>
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>核对状态</div>
              <CustomSelect
                compact
                width="100%"
                value={reviewStatus}
                onChange={setReviewStatus}
                options={REVIEW_OPTIONS.map((v) => ({ value: v, label: v }))}
              />
            </div>
          </div>

          {/* Dates + Statutory Helper */}
          <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <span style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)", display: "flex", alignItems: "center", gap: 5 }}>
                <CalendarClock size={13} style={{ color: "var(--c-primary)" }} /> 时间与窗口安排
              </span>
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "3px 8px" }}
                onClick={() => setCalcOpen((v) => !v)}
              >
                <Calculator size={12} /> {calcOpen ? "收起法定期限重算" : "法定期限顺延重算"}
              </button>
            </div>

            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 0.7fr", gap: 8 }}>
              <div>
                <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>开始日期</div>
                <input type="date" className="input-token" style={{ width: "100%", fontSize: 12 }} value={startDate} onChange={(e) => setStartDate(e.target.value)} />
              </div>
              <div>
                <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>截止 / 排期日期</div>
                <input type="date" className="input-token" style={{ width: "100%", fontSize: 12 }} value={dueDate} onChange={(e) => setDueDate(e.target.value)} />
              </div>
              <div>
                <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>时刻 (可选)</div>
                <input className="input-token" style={{ width: "100%", fontSize: 12 }} placeholder="09:30" value={dueTime} onChange={(e) => setDueTime(e.target.value)} />
              </div>
            </div>

            {calcOpen && (
              <div style={{ borderTop: "1px dashed var(--c-border)", paddingTop: 9, display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                  <CustomSelect
                    compact
                    width="56%"
                    value={ruleId}
                    onChange={setRuleId}
                    options={rules.map((r) => ({ value: r.id, label: r.label }))}
                  />
                  <input type="date" className="input-token" style={{ fontSize: 12 }} value={baseDate} onChange={(e) => setBaseDate(e.target.value)} />
                  <button type="button" className="btn-secondary" style={{ fontSize: 11.5 }} onClick={handleCalcPreview}>
                    推算
                  </button>
                </div>
                {calcResult && (
                  <div style={{ fontSize: 12, display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, background: "var(--c-bg-card)", padding: "6px 9px", borderRadius: 7 }}>
                    <span>
                      绝限：<strong className="font-mono-code" style={{ color: "var(--c-danger)" }}>{calcResult.finalDueDate}</strong>
                      {calcResult.extendedReasons.length > 0 ? `（已顺延：${calcResult.extendedReasons.join("、")}）` : ""}
                    </span>
                    <button type="button" className="btn-primary" style={{ fontSize: 11, padding: "3px 8px" }} onClick={handleApplyCalc}>
                      套用日期
                    </button>
                  </div>
                )}
              </div>
            )}

            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>
                窗口 / 合议组 / 送达依据（如：11-17电子送达 · 合议组：林静/熊洁/窦明生 或 预计 2027 Q1）
              </div>
              <textarea
                className="input-token"
                rows={2}
                style={{ width: "100%", fontSize: 12.5, resize: "vertical" }}
                value={windowLabel}
                onChange={(e) => setWindowLabel(e.target.value)}
              />
            </div>
          </div>

          {/* 3-stage internal countdown */}
          <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <span style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)" }}>
                内部三段式质控倒排
              </span>
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 11.5 }}
                onClick={handleAutoBackward}
                disabled={!dueDate}
              >
                按截止日倒排 (-7d/-4d/-2d)
              </button>
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
              <div>
                <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>初稿完成日</div>
                <input type="date" className="input-token" style={{ width: "100%", fontSize: 12 }} value={draftStart} onChange={(e) => setDraftStart(e.target.value)} />
              </div>
              <div>
                <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>团队复核日</div>
                <input type="date" className="input-token" style={{ width: "100%", fontSize: 12 }} value={reviewDate} onChange={(e) => setReviewDate(e.target.value)} />
              </div>
              <div>
                <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>发客户确认日</div>
                <input type="date" className="input-token" style={{ width: "100%", fontSize: 12 }} value={sendClientDate} onChange={(e) => setSendClientDate(e.target.value)} />
              </div>
            </div>
          </div>

          {/* WBS + Execution */}
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
            <div>
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>WBS 层级</div>
              <CustomSelect
                compact
                width="100%"
                value={wbsLevel}
                onChange={(lvl) => {
                  setWbsLevel(lvl);
                  if (lvl === "L1-阶段(Phase)" || lvl === "独立节点") {
                    setParentIdStr("-1");
                  }
                }}
                options={WBS_LEVEL_OPTIONS}
              />
            </div>
            <div>
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>归属父阶段包 (WP)</div>
              <CustomSelect
                compact
                width="100%"
                value={parentIdStr}
                onChange={(pid) => {
                  setParentIdStr(pid);
                  if (pid !== "-1" && wbsLevel !== "L2-模块(Module)") {
                    setWbsLevel("L2-模块(Module)");
                  } else if (pid === "-1" && wbsLevel === "L2-模块(Module)") {
                    setWbsLevel("独立节点");
                  }
                }}
                options={[
                  { value: "-1", label: "（独立节点 / 无父级）" },
                  ...l1Parents.map((p) => ({ value: String(p.id), label: `${p.nodeCode} · ${p.title}` })),
                ]}
              />
            </div>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)", whiteSpace: "nowrap" }}>
              推进进度 <strong className="font-mono-code" style={{ color: "var(--c-primary)" }}>{progressPct}%</strong>
            </span>
            <input
              type="range"
              min={0}
              max={100}
              step={10}
              value={progressPct}
              onChange={(e) => setProgressPct(Number(e.target.value))}
              style={{ flex: 1, accentColor: "var(--c-primary)" }}
            />
            {[0, 50, 100].map((pct) => (
              <button
                key={pct}
                type="button"
                className={progressPct === pct ? "pill-btn is-active" : "pill-btn"}
                style={{ fontSize: 10.5, padding: "1px 7px" }}
                onClick={() => setProgressPct(pct)}
              >
                {pct}%
              </button>
            ))}
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1.3fr", gap: 10 }}>
            <div>
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>承办人 / 负责人</div>
              <input className="input-token" style={{ width: "100%", fontSize: 12.5 }} value={assignee} onChange={(e) => setAssignee(e.target.value)} />
            </div>
            <div>
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>文书依据 / 来源</div>
              <input className="input-token" style={{ width: "100%", fontSize: 12.5 }} value={sourceRef} onChange={(e) => setSourceRef(e.target.value)} />
            </div>
          </div>

          <div>
            <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>下一步具体动作</div>
            <input className="input-token" style={{ width: "100%", fontSize: 12.5 }} value={nextAction} onChange={(e) => setNextAction(e.target.value)} />
          </div>

          <div>
            <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>内部进展备注</div>
            <textarea className="input-token" rows={2} style={{ width: "100%", fontSize: 12.5, resize: "vertical" }} value={progressNote} onChange={(e) => setProgressNote(e.target.value)} />
          </div>

          <label style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 12.5, cursor: "pointer", padding: "6px 10px", borderRadius: 8, background: "var(--c-bg-subtle)" }}>
            <input type="checkbox" checked={clientVisible} onChange={(e) => setClientVisible(e.target.checked)} />
            <Shield size={13} style={{ color: clientVisible ? "var(--c-success)" : "var(--c-text-secondary)" }} />
            <span>导出「对外客户交付报告」时展示此节点（关闭则仅合伙人内部可见）</span>
          </label>

          {/* Jira/Linear Sub-issues Breakdown & Inline Creation */}
          {(isWbsL1(displayNode) || childNodes.length > 0) && (() => {
            const doneSubs = childNodes.filter((c) => isNodeClosed(c.status)).length;
            const subPct = childNodes.length > 0 ? Math.round((doneSubs / childNodes.length) * 100) : progressPct;
            return (
              <div className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 8 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={{ fontSize: 12, fontWeight: 700, display: "inline-flex", alignItems: "center", gap: 6 }}>
                    <ProjectProgressRing pct={subPct} size={15} />
                    子任务清单 (Sub-issues · {doneSubs}/{childNodes.length})
                  </span>
                  <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                    {subPct}%
                  </span>
                </div>
                {childNodes.length > 0 && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                    {childNodes.map((ch) => {
                      const chDone = isNodeClosed(ch.status);
                      return (
                        <div
                          key={ch.id}
                          style={{
                            display: "flex",
                            alignItems: "center",
                            gap: 7,
                            padding: "4px 6px",
                            borderRadius: 6,
                            background: "var(--c-bg-page)",
                            fontSize: 12,
                          }}
                        >
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: 0 }}
                            title={chDone ? "重新开启" : "标记完成"}
                            onClick={async () => {
                              try {
                                await api.updateNode(ch.nodeCode, {
                                  status: chDone ? "进行中" : "已完成",
                                  progressPct: chDone ? 50 : 100,
                                });
                                onSaved();
                              } catch (err) {
                                setErrorMsg(String(err));
                              }
                            }}
                          >
                            <LinearStatusGlyph status={ch.status} size={14} />
                          </button>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{
                              flex: 1,
                              justifyContent: "flex-start",
                              padding: "1px 4px",
                              fontSize: 12,
                              textDecoration: chDone ? "line-through" : "none",
                              opacity: chDone ? 0.65 : 1,
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                            onClick={() => requestSelectNode(ch.nodeCode)}
                          >
                            <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-primary)", marginRight: 5 }}>
                              {ch.nodeCode}
                            </span>
                            {ch.title}
                          </button>
                          {ch.dueDate && (
                            <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-muted)" }}>
                              {ch.dueDate.slice(5)}
                            </span>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}
                <div style={{ display: "flex", gap: 6 }}>
                  <input
                    className="input-token"
                    style={{ flex: 1, fontSize: 12, padding: "4px 8px" }}
                    placeholder="+ 在此阶段下拆解子任务，回车添加…"
                    value={newSubtaskTitle}
                    onChange={(e) => setNewSubtaskTitle(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && !isImeComposing(e)) {
                        e.preventDefault();
                        void handleAddSubtask();
                      }
                    }}
                  />
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5, padding: "4px 10px" }}
                    disabled={addingSubtask || !newSubtaskTitle.trim()}
                    onClick={() => void handleAddSubtask()}
                  >
                    <Plus size={12} /> 添加
                  </button>
                </div>
              </div>
            );
          })()}

          {/* Prerequisite Dependencies (DAG with cycle guard) */}
          {(() => {
            const upstreamDeps = nodeDeps.filter((d) => d.toNodeCode === displayNode.nodeCode);
            const downstreamDeps = nodeDeps.filter((d) => d.fromNodeCode === displayNode.nodeCode);
            const existingUpSet = new Set(upstreamDeps.map((d) => d.fromNodeCode));
            const sameMatterNodes = allNodes.filter(
              (n) =>
                n.matterCode === displayNode.matterCode &&
                n.nodeCode !== displayNode.nodeCode &&
                !existingUpSet.has(n.nodeCode)
            );
            const lookupNode = (code: string) => allNodes.find((n) => n.nodeCode === code);

            return (
              <div className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-text-secondary)", display: "inline-flex", alignItems: "center", gap: 5 }}>
                    <GitBranch size={12} /> 前置依赖与顺延链路 (DAG)
                  </span>
                  <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-muted)" }}>
                    前置 {upstreamDeps.length} · 后续 {downstreamDeps.length}
                  </span>
                </div>

                {depError && (
                  <div style={{ fontSize: 11, color: "var(--c-danger)", background: "var(--c-danger-light)", padding: "4px 8px", borderRadius: 6 }}>
                    {depError}
                  </div>
                )}

                {upstreamDeps.length > 0 && (
                  <div style={{ display: "flex", flexWrap: "wrap", gap: 5, alignItems: "center" }}>
                    <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>需先完成：</span>
                    {upstreamDeps.map((dep) => {
                      const target = lookupNode(dep.fromNodeCode);
                      return (
                        <span
                          key={`${dep.fromNodeCode}->${dep.toNodeCode}`}
                          className="dl-chip dl-chip--r2"
                          style={{ fontSize: 11, padding: "2px 6px", display: "inline-flex", alignItems: "center", gap: 4 }}
                        >
                          {target && <LinearStatusGlyph status={target.status} size={11} />}
                          <button
                            type="button"
                            style={{ border: 0, background: "transparent", cursor: "pointer", padding: 0, color: "inherit", fontWeight: 700 }}
                            onClick={() => requestSelectNode(dep.fromNodeCode)}
                            title={target?.title || dep.fromNodeCode}
                          >
                            {dep.fromNodeCode}{target ? ` ${target.title.slice(0, 10)}` : ""}
                          </button>
                          <button
                            type="button"
                            style={{ border: 0, background: "transparent", cursor: "pointer", padding: 0, color: "inherit", opacity: 0.7 }}
                            onClick={async () => {
                              try {
                                await api.nodeDepRemove(dep.fromNodeCode, dep.toNodeCode);
                                const fresh = await api.nodeDepList(displayNode.matterCode);
                                setNodeDeps(fresh);
                                onSaved();
                                flashSaved("已移除依赖");
                              } catch (err) {
                                setDepError(String(err));
                              }
                            }}
                            title="移除前置依赖"
                          >
                            <X size={10} />
                          </button>
                        </span>
                      );
                    })}
                  </div>
                )}

                {downstreamDeps.length > 0 && (
                  <div style={{ display: "flex", flexWrap: "wrap", gap: 5, alignItems: "center" }}>
                    <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>本节点解锁：</span>
                    {downstreamDeps.map((dep) => {
                      const target = lookupNode(dep.toNodeCode);
                      return (
                        <button
                          key={`${dep.fromNodeCode}->${dep.toNodeCode}`}
                          type="button"
                          className="dl-chip"
                          style={{ fontSize: 11, padding: "2px 6px", cursor: "pointer", border: 0 }}
                          onClick={() => requestSelectNode(dep.toNodeCode)}
                          title={target?.title || dep.toNodeCode}
                        >
                          → {dep.toNodeCode}{target ? ` ${target.title.slice(0, 10)}` : ""}
                        </button>
                      );
                    })}
                  </div>
                )}

                {sameMatterNodes.length > 0 && (
                  <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                    <CustomSelect
                      compact
                      width="100%"
                      value={depPickCode}
                      onChange={async (fromCode) => {
                        if (!fromCode) return;
                        setDepPickCode("");
                        setDepError(null);
                        try {
                          await api.nodeDepAdd(fromCode, displayNode.nodeCode);
                          const fresh = await api.nodeDepList(displayNode.matterCode);
                          setNodeDeps(fresh);
                          onSaved();
                          flashSaved("已添加前置依赖");
                        } catch (err) {
                          setDepError(String(err));
                        }
                      }}
                      placeholder="+ 添加前置依赖节点…"
                      options={[
                        { value: "", label: "+ 添加前置依赖节点…" },
                        ...sameMatterNodes.map((n) => ({
                          value: n.nodeCode,
                          label: `${n.nodeCode} · ${n.title}`,
                        })),
                      ]}
                    />
                  </div>
                )}
              </div>
            );
          })()}

          {/* Bidirectional Dossier Links & Related Files */}
          {(() => {
            const linkedIds = new Set(nodeDossierLinks.map((l) => l.dossierEntryId));
            const docPool = (scopedDocs ?? dossierEntries)
              .filter(
                (d) =>
                  (d.matterCode === displayNode.matterCode ||
                    d.secondaryMatters.includes(displayNode.matterCode) ||
                    d.sharedMatters.includes(displayNode.matterCode) ||
                    !d.matterCode) &&
                  !linkedIds.has(d.id)
              )
              .slice(0, 60);

            return (
              <div className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-text-secondary)", display: "inline-flex", alignItems: "center", gap: 5 }}>
                    <Link2 size={12} /> 双向绑定案卷文书 ({nodeDossierLinks.length})
                  </span>
                </div>

                {nodeDossierLinks.length > 0 && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                    {nodeDossierLinks.map((lnk) => (
                      <div
                        key={lnk.dossierEntryId}
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          gap: 6,
                          fontSize: 12,
                          padding: "4px 6px",
                          borderRadius: 6,
                          background: "var(--c-bg-page)",
                        }}
                      >
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ flex: 1, justifyContent: "flex-start", padding: "1px 4px", minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}
                          onClick={() => setSourceRef(lnk.originalName)}
                          title="点击填入「文书依据」"
                        >
                          <span className="dl-chip dl-chip--r2" style={{ fontSize: 10, padding: "0 5px", flexShrink: 0 }}>
                            {lnk.role || "依据文书"}
                          </span>
                          <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{lnk.originalName}</span>
                        </button>
                        <div style={{ display: "flex", alignItems: "center", gap: 3, flexShrink: 0 }}>
                          {onJumpToDossier && (
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ fontSize: 10.5, padding: "2px 5px", color: "var(--c-primary)" }}
                              onClick={() =>
                                requestGuardAction("跳转到案卷库", () => {
                                  onJumpToDossier(displayNode.matterCode, lnk.dossierEntryId);
                                  onClose();
                                })
                              }
                              title="在案卷库查看"
                            >
                              定位
                            </button>
                          )}
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: "2px 5px" }}
                            onClick={() => handleOpenLocalPath(lnk.fullPath)}
                            title="系统预览"
                          >
                            <ExternalLink size={11} />
                          </button>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: "2px 4px", color: "var(--c-danger)" }}
                            onClick={async () => {
                              try {
                                await api.nodeLinkDossierRemove(displayNode.nodeCode, lnk.dossierEntryId);
                                const fresh = await api.nodeLinkDossierList(displayNode.nodeCode);
                                setNodeDossierLinks(fresh);
                                flashSaved("已解绑文书");
                              } catch (err) {
                                setErrorMsg(String(err));
                              }
                            }}
                            title="解除文书关联"
                          >
                            <X size={11} />
                          </button>
                        </div>
                      </div>
                    ))}
                  </div>
                )}

                {docPool.length > 0 && (
                  <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                    <CustomSelect
                      compact
                      width={106}
                      value={bindDocRole}
                      onChange={setBindDocRole}
                      options={[
                        { value: "依据文书", label: "依据文书" },
                        { value: "提交成果", label: "提交成果" },
                        { value: "参考证据", label: "参考证据" },
                      ]}
                    />
                    <CustomSelect
                      compact
                      width="100%"
                      value={bindDocId}
                      onChange={async (entryIdStr) => {
                        if (!entryIdStr) return;
                        setBindDocId("");
                        try {
                          await api.nodeLinkDossierAdd(displayNode.nodeCode, Number(entryIdStr), bindDocRole, "");
                          const fresh = await api.nodeLinkDossierList(displayNode.nodeCode);
                          setNodeDossierLinks(fresh);
                          flashSaved("已绑定案卷文书");
                        } catch {
                          // ignore error
                        }
                      }}
                      placeholder="+ 从本案卷宗绑定文书…"
                      options={[
                        { value: "", label: "+ 从本案卷宗绑定文书…" },
                        ...docPool.map((d) => ({
                          value: String(d.id),
                          label: `${d.evidenceNo ? `[${d.evidenceNo}] ` : ""}${d.originalName}`,
                        })),
                      ]}
                    />
                  </div>
                )}

                {relatedDocs.length > 0 && (
                  <div style={{ marginTop: 2, borderTop: "1px dashed var(--c-border-light)", paddingTop: 6 }}>
                    <div style={{ fontSize: 10.5, color: "var(--c-text-muted)", marginBottom: 4 }}>
                      同案高频卷宗快捷引用（点选填入来源依据）：
                    </div>
                    <div style={{ display: "flex", flexDirection: "column", gap: 3 }}>
                      {relatedDocs.map((d) => (
                        <div key={d.id} style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 6, fontSize: 11.5 }}>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ flex: 1, justifyContent: "flex-start", padding: "2px 6px", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}
                            onClick={() => setSourceRef(d.originalName)}
                            title="点击将此文件名填入「文书依据」"
                          >
                            <FileText size={11} />
                            <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{d.originalName}</span>
                          </button>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ fontSize: 11, padding: "2px 5px" }}
                            onClick={() => handleOpenLocalPath(d.fullPath)}
                            title="macOS 预览文件"
                          >
                            <ExternalLink size={11} />
                          </button>
                        </div>
                      ))}
                    </div>
                  </div>
                )}
              </div>
            );
          })()}
        </div>

        {/* Footer Actions */}
        <div
          style={{
            padding: "12px 18px",
            borderTop: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 10,
          }}
        >
          {!confirmDelete ? (
            <button
              type="button"
              className="btn-ghost"
              style={{ color: "var(--c-danger)", fontSize: 12 }}
              onClick={() => setConfirmDelete(true)}
            >
              <Trash2 size={13} /> 删除节点
            </button>
          ) : (
            <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <button
                type="button"
                className="btn-primary"
                style={{ background: "var(--c-danger)", fontSize: 12, padding: "5px 10px" }}
                onClick={handleConfirmDelete}
              >
                确认删除（含飞书）
              </button>
              <button type="button" className="btn-ghost" style={{ fontSize: 12 }} onClick={() => setConfirmDelete(false)}>
                取消
              </button>
            </div>
          )}

          <div style={{ display: "flex", gap: 8 }}>
            <button type="button" className="btn-secondary" onClick={requestClose}>
              取消
            </button>
            <button type="button" className="btn-primary" onClick={() => void handleSave()} disabled={saving || !title.trim()}>
              <Save size={13} /> {saving ? "保存中..." : "保存修改 (⌘S)"}
            </button>
          </div>
        </div>
      </aside>
    </div>
  );
};
