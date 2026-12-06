import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  CalendarClock,
  Check,
  FileUp,
  FolderPlus,
  GitBranch,
  Scale,
  Sparkles,
  UploadCloud,
  X,
  Zap,
} from "lucide-react";
import { CustomSelect } from "./ui/Primitives";
import { api, localTodayYmd } from "../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { addCalendarDays } from "../lib/nodeSemantics";
import type {
  CaseIntakeDraft,
  CreateCaseIntakeResult,
  Matter,
  ProcedureTrackDef,
} from "../lib/types";

interface Props {
  open: boolean;
  matters: Matter[];
  initialText?: string;
  initialPaths?: string[];
  onClose: () => void;
  onCreated: (res: CreateCaseIntakeResult) => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

interface StarterMilestonePreview {
  title: string;
  nodeKind: string;
  dueDateLabel: string;
  ruleBasis: string;
  holidayVerified?: boolean;
}

const CORE_TRACK_IDS = [
  "civil_litigation",
  "admin_ruling",
  "patent_invalidation",
  "admin_litigation",
];

function emptyDraft(): CaseIntakeDraft {
  const today = localTodayYmd();
  return {
    matterCode: "",
    title: "",
    clientGroup: "",
    procedureTrack: "civil_litigation",
    subTrack: "patent_infringement",
    instanceLevel: "一审",
    currentPhaseKey: "service_defense",
    ourRole: "原告",
    ourEntities: "",
    opponentEntities: "",
    thirdPartyEntities: "",
    forum: "",
    docketNo: "",
    patentNo: "",
    patentTitle: "",
    patentType: "发明",
    challengedClaims: "",
    accusedProduct: "",
    claimAmountWan: 0,
    reasonableExpensesWan: 0,
    isForeignRelated: false,
    hasForeignNoDomicile: false,
    poaStatus: "办理中",
    decisionOrRulingNo: "",
    presidingJudge: "",
    clerkName: "",
    clerkContact: "",
    filingDate: today,
    anchorDate: today,
    createStarterNodes: true,
    initArchiveFolders: true,
    relatedMatterCodes: [],
    sourceFilePaths: [],
    matchedRelatedHints: [],
    warnings: [],
    aiUsed: false,
    extractedSnippet: "",
  };
}

export const CaseIntakeModal: React.FC<Props> = ({
  open,
  matters,
  initialText,
  initialPaths,
  onClose,
  onCreated,
  onTriggerSeal,
}) => {
  const [tracks, setTracks] = useState<ProcedureTrackDef[]>([]);
  const [rawText, setRawText] = useState("");
  const [filePaths, setFilePaths] = useState<string[]>([]);
  const [draft, setDraft] = useState<CaseIntakeDraft>(() => emptyDraft());
  const [parsing, setParsing] = useState(false);
  const [creating, setCreating] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [showMoreFields, setShowMoreFields] = useState(false);
  const [dragOverZone, setDragOverZone] = useState(false);
  const [clientMenuOpen, setClientMenuOpen] = useState(false);
  const [starterPreview, setStarterPreview] = useState<StarterMilestonePreview[]>([]);
  const autoForumRef = useRef<string | null>(null);
  const autoOpponentRef = useRef<string | null>(null);
  const { shouldRender, state } = useAnimatedPresence(open, 170);

  useOverlayEscape(open, onClose);

  useEffect(() => {
    if (!open) return;
    api.listProcedureTracks().then(setTracks).catch(() => {});
  }, [open]);

  useEffect(() => {
    if (!open) return;
    setErrorMsg(null);
    const seedTxt = initialText?.trim() || "";
    const seedPaths = initialPaths ?? [];
    setRawText(seedTxt);
    setFilePaths(seedPaths);
    setDraft(emptyDraft());
    setShowMoreFields(false);
    setDragOverZone(false);
    setClientMenuOpen(false);
    autoForumRef.current = null;
    autoOpponentRef.current = null;

    if (seedTxt || seedPaths.length > 0) {
      setParsing(true);
      api
        .parseCaseIntake(seedTxt || undefined, seedPaths.length > 0 ? seedPaths : undefined, false)
        .then((parsed) => {
          setDraft(parsed);
        })
        .catch((e) => setErrorMsg(String(e)))
        .finally(() => setParsing(false));
    }
  }, [open, initialText, initialPaths]);

  const activeTrackDef = useMemo(
    () => tracks.find((t) => t.track === draft.procedureTrack) ?? tracks[0] ?? null,
    [tracks, draft.procedureTrack]
  );

  const knownClientGroups = useMemo(
    () => Array.from(new Set(matters.map((m) => m.clientGroup).filter(Boolean))),
    [matters]
  );

  const candidateRelatedMatters = useMemo(() => {
    const hints = new Map(draft.matchedRelatedHints.map((h) => [h.matterCode, h]));
    const normPatent = draft.patentNo.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
    const list = matters
      .filter((m) => m.matterCode !== draft.matterCode)
      .map((m) => {
        const h = hints.get(m.matterCode);
        const mNorm = m.patentNo.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
        const samePatent =
          normPatent.length >= 6 && (mNorm.includes(normPatent) || normPatent.includes(mNorm));
        return {
          matter: m,
          reason: h?.relationReason || (samePatent ? "同专利号自动发现" : ""),
          score: h ? 2 : samePatent ? 1 : 0,
        };
      })
      .sort((a, b) => b.score - a.score);
    return list;
  }, [matters, draft.matchedRelatedHints, draft.patentNo, draft.matterCode]);

  useEffect(() => {
    if (!open || !draft.createStarterNodes) {
      setStarterPreview([]);
      return;
    }
    let active = true;
    const anchor = draft.anchorDate?.trim() || draft.filingDate?.trim() || localTodayYmd();
    const plus3wdApprox = addCalendarDays(anchor, 4);

    const buildPreview = async () => {
      const items: StarterMilestonePreview[] = [];
      try {
        if (draft.procedureTrack === "civil_litigation") {
          if (["被告", "被申请人", "被上诉人"].includes(draft.ourRole)) {
            const ruleId = draft.hasForeignNoDomicile ? "civil_defense_foreign_30d" : "civil_defense_15d";
            const dl = await api.calculateDeadline(ruleId, anchor).catch(() => null);
            items.push({
              title: `答辩期及管辖权异议法定绝限（${draft.hasForeignNoDomicile ? "涉外30日" : "境内15日"}）`,
              nodeKind: "法定期限",
              dueDateLabel: dl ? dl.finalDueDate : "按起算日推算",
              ruleBasis: dl?.basis || (draft.hasForeignNoDomicile ? "涉外无住所30日" : "民诉法15日"),
              holidayVerified: dl?.holidayVerified,
            });
            items.push({
              title: "评估提起专利无效反制及管辖异议方案",
              nodeKind: "内部任务",
              dueDateLabel: `${plus3wdApprox}（+3工作日）`,
              ruleBasis: "内部推进节点",
            });
          } else {
            items.push({
              title: "确认法院立案受理、缴纳诉讼费及诉中保全评估",
              nodeKind: "内部任务",
              dueDateLabel: `${plus3wdApprox}（+3工作日）`,
              ruleBasis: "内部推进节点",
            });
            items.push({
              title: `等待${draft.forum.trim() || "法院"}开庭/证据交换排期通知`,
              nodeKind: "开庭/口审",
              dueDateLabel: "待官方通知",
              ruleBasis: "静默等待排期",
            });
          }
        } else if (draft.procedureTrack === "admin_ruling") {
          if (draft.ourRole === "请求人") {
            const [dl5, dl3m] = await Promise.all([
              api.calculateDeadline("admin_ruling_filing_5wd", anchor).catch(() => null),
              api.calculateDeadline("admin_ruling_trial_limit_3m", anchor).catch(() => null),
            ]);
            items.push({
              title: "跟进地方知产局立案审查通知（5个工作日）",
              nodeKind: "内部任务",
              dueDateLabel: dl5 ? dl5.finalDueDate : "5个工作日内",
              ruleBasis: dl5?.basis || "行政裁决 5 个工作日立案审查",
              holidayVerified: dl5?.holidayVerified,
            });
            items.push({
              title: "专利侵权行政裁决3个月法定审限监控",
              nodeKind: "法定期限",
              dueDateLabel: dl3m ? dl3m.finalDueDate : "3个月审限",
              ruleBasis: "自立案起3个月结案；不服决定起诉期仅15日",
              holidayVerified: dl3m?.holidayVerified,
            });
          } else {
            const dl15 = await api.calculateDeadline("admin_ruling_defense_15d", anchor).catch(() => null);
            items.push({
              title: "行政裁决被请求人提交答辩书并举证绝限（15日）",
              nodeKind: "法定期限",
              dueDateLabel: dl15 ? dl15.finalDueDate : "15日答辩期",
              ruleBasis: dl15?.basis || "地方行政裁决15日答辩",
              holidayVerified: dl15?.holidayVerified,
            });
            items.push({
              title: "评估向国知局提专利无效并申请知产局中止行政处理",
              nodeKind: "客户汇报",
              dueDateLabel: `${plus3wdApprox}（+3工作日）`,
              ruleBasis: "并行程序反制策略",
            });
          }
        } else if (draft.procedureTrack === "patent_invalidation") {
          const isReq = draft.ourRole === "请求人";
          const ruleId = isReq ? "patent_invalid_supplement_1m" : "patent_invalid_response_1m";
          const dl = await api.calculateDeadline(ruleId, anchor).catch(() => null);
          items.push({
            title: isReq
              ? "请求人补充无效理由/新证据法定绝限（1个月）"
              : "专利权人无效转送文件答辩与权要修改绝限（1个月不可延）",
            nodeKind: "法定期限",
            dueDateLabel: dl ? dl.finalDueDate : "1个月法定绝限",
            ruleBasis: dl?.basis || "审查指南1个月（不可延长）",
            holidayVerified: dl?.holidayVerified,
          });
          items.push({
            title: "等待国知局合议组口头审理通知书（收到后7日交回执）",
            nodeKind: "开庭/口审",
            dueDateLabel: "待官方通知",
            ruleBasis: "口审回执7日内提交（≤4名出庭人）",
          });
        } else if (draft.procedureTrack === "admin_litigation") {
          if (draft.hasForeignNoDomicile) {
            items.push({
              title: "核办涉外主体资格与授权委托书公证/海牙认证转递",
              nodeKind: "内部任务",
              dueDateLabel: `${plus3wdApprox}（+3工作日）`,
              ruleBasis: "涉外手续办理",
            });
          }
          if (draft.ourRole === "第三人" || draft.ourRole === "被告") {
            const ruleId = draft.hasForeignNoDomicile ? "civil_defense_foreign_30d" : "civil_defense_15d";
            const dl = await api.calculateDeadline(ruleId, anchor).catch(() => null);
            items.push({
              title: `行政诉讼第三人/被告答辩意见期限（${draft.hasForeignNoDomicile ? "30日" : "15日"}）`,
              nodeKind: "法定期限",
              dueDateLabel: dl ? dl.finalDueDate : "按起算日推算",
              ruleBasis: dl?.basis || (draft.hasForeignNoDomicile ? "涉外无住所30日" : "行诉法15日"),
              holidayVerified: dl?.holidayVerified,
            });
          }
          items.push({
            title: `调阅原${draft.subTrack === "ruling_review" ? "行政裁决" : "专利无效审查"}档案并准备法庭争议焦点预演`,
            nodeKind: "内部任务",
            dueDateLabel: "待官方通知",
            ruleBasis: "行诉审理准备",
          });
        } else if (draft.procedureTrack === "patent_prosecution") {
          items.push({
            title: "核查官方发文方式（电子无15日邮路）及对比文件分析",
            nodeKind: "内部任务",
            dueDateLabel: `${plus3wdApprox}（+3工作日）`,
            ruleBasis: "2024新规电子送达当日计期",
          });
        } else {
          items.push({
            title: "明确委托范围、样品封存方案与实验室排期",
            nodeKind: "内部任务",
            dueDateLabel: `${plus3wdApprox}（+3工作日）`,
            ruleBasis: "诉前检测启动",
          });
        }
      } catch {
        // ignore preview failure
      }
      if (active) setStarterPreview(items);
    };

    void buildPreview();
    return () => {
      active = false;
    };
  }, [
    open,
    draft.createStarterNodes,
    draft.procedureTrack,
    draft.subTrack,
    draft.ourRole,
    draft.hasForeignNoDomicile,
    draft.anchorDate,
    draft.filingDate,
    draft.forum,
  ]);

  if (!shouldRender) return null;

  const coreTracks = tracks.filter((t) => CORE_TRACK_IDS.includes(t.track));
  const extraTracks = tracks.filter((t) => !CORE_TRACK_IDS.includes(t.track));

  const switchTrack = (nextTrackId: string) => {
    const nextDef = tracks.find((t) => t.track === nextTrackId);
    const defaultRole = nextDef?.validRoles[0] || draft.ourRole;
    const defaultSub = nextDef?.subTracks[0]?.key || "";
    const defaultInst = nextDef?.instanceOptions[0] || "";
    const defaultStage = nextDef?.stages[1]?.key || nextDef?.stages[0]?.key || "filing";

    setDraft((prev) => {
      let nextOpponent = prev.opponentEntities;
      let nextForum = prev.forum;

      if (autoForumRef.current && nextForum.trim() === autoForumRef.current) {
        nextForum = "";
        autoForumRef.current = null;
      }
      if (autoOpponentRef.current && nextOpponent.trim() === autoOpponentRef.current) {
        nextOpponent = "";
        autoOpponentRef.current = null;
      }

      if (nextTrackId === "admin_litigation" && defaultSub === "cnipa_validity") {
        if (!nextOpponent.trim()) {
          nextOpponent = "国家知识产权局";
          autoOpponentRef.current = nextOpponent;
        }
        if (!nextForum.trim()) {
          nextForum = "北京知识产权法院";
          autoForumRef.current = nextForum;
        }
      } else if (nextTrackId === "patent_invalidation" && !nextForum.trim()) {
        nextForum = "国家知识产权局";
        autoForumRef.current = nextForum;
      }

      return {
        ...prev,
        procedureTrack: nextTrackId,
        subTrack: defaultSub,
        instanceLevel: defaultInst,
        currentPhaseKey: defaultStage,
        ourRole: nextDef?.validRoles.includes(prev.ourRole) ? prev.ourRole : defaultRole,
        opponentEntities: nextOpponent,
        forum: nextForum,
      };
    });
  };

  const handleRunParse = async (useAi: boolean) => {
    if (!rawText.trim() && filePaths.length === 0) {
      setErrorMsg("请先粘贴起诉状/裁决书/受理通知文本，或选取扫描件 PDF/截图");
      return;
    }
    setParsing(true);
    setErrorMsg(null);
    try {
      const parsed = await api.parseCaseIntake(
        rawText.trim() || undefined,
        filePaths.length > 0 ? filePaths : undefined,
        useAi
      );
      setDraft((prev) => ({
        ...parsed,
        createStarterNodes: prev.createStarterNodes,
        initArchiveFolders: prev.initArchiveFolders,
      }));
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setParsing(false);
    }
  };

  const handlePickFiles = async () => {
    try {
      const picked = await api.pickLocalPaths(false, true);
      if (picked.length === 0) return;
      const merged = Array.from(new Set([...filePaths, ...picked]));
      setFilePaths(merged);
      setParsing(true);
      setErrorMsg(null);
      const parsed = await api.parseCaseIntake(rawText.trim() || undefined, merged, false);
      setDraft((prev) => ({
        ...parsed,
        createStarterNodes: prev.createStarterNodes,
        initArchiveFolders: prev.initArchiveFolders,
      }));
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setParsing(false);
    }
  };

  const toggleRelatedCode = (code: string) => {
    setDraft((prev) => {
      const exists = prev.relatedMatterCodes.includes(code);
      return {
        ...prev,
        relatedMatterCodes: exists
          ? prev.relatedMatterCodes.filter((c) => c !== code)
          : [...prev.relatedMatterCodes, code],
      };
    });
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!draft.title.trim()) {
      setErrorMsg("请填写案件名称（可用上方智能解析一键提取，或直接填写核心争议标题）");
      return;
    }
    setCreating(true);
    setErrorMsg(null);
    try {
      const res = await api.createCaseIntake(draft);
      onTriggerSeal(
        `已立项建档：${res.matter.matterCode}`,
        `生成 ${res.createdNodes.length} 个起步排期 · 关联 ${res.linkedMatters.length} 件并行程序`,
        "gold"
      );
      onCreated(res);
      onClose();
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setCreating(false);
    }
  };

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 86,
        background: "var(--c-overlay)",
        display: "grid",
        placeItems: "center",
        padding: 18,
      }}
      onClick={onClose}
    >
      <div
        className="ui-card casy-dialog"
        data-state={state}
        style={{
          width: "min(880px, 95vw)",
          maxHeight: "90vh",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
          boxShadow: "var(--c-shadow-pop)",
        }}
        onClick={(e) => e.stopPropagation()}
      >
        {/* Modal Header */}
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
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <div
              style={{
                width: 32,
                height: 32,
                borderRadius: 9,
                background: "var(--c-primary-light)",
                color: "var(--c-primary)",
                display: "grid",
                placeItems: "center",
              }}
            >
              <FolderPlus size={17} />
            </div>
            <div>
              <div className="font-serif-sc" style={{ fontSize: 17, fontWeight: 700, color: "var(--c-text-heading)" }}>
                一屏智能立案 · 四轨程序建档
              </div>
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                丢入受理通知/起诉状/裁决书或扫描件截图，秒级识别四轨程序、法定期限起步节点与同专利并行关联
              </div>
            </div>
          </div>
          <button type="button" className="btn-ghost" onClick={onClose} title="关闭 (Esc)">
            <X size={16} />
          </button>
        </div>

        {/* Form Body */}
        <form
          onSubmit={handleSubmit}
          onKeyDown={(e) => {
            if (isImeComposing(e)) return;
            if (e.key === "Enter" && (e.target as HTMLElement)?.tagName === "INPUT") {
              e.preventDefault();
            }
          }}
          style={{ flex: 1, overflowY: "auto", padding: "14px 18px", display: "flex", flexDirection: "column", gap: 14 }}
        >
          {/* Step A: Drop/Paste Smart Extract */}
          <div
            className="ui-panel-subtle"
            onDragEnter={(e) => {
              e.preventDefault();
              e.stopPropagation();
              setDragOverZone(true);
            }}
            onDragOver={(e) => {
              e.preventDefault();
              e.stopPropagation();
              if (!dragOverZone) setDragOverZone(true);
            }}
            onDragLeave={(e) => {
              e.preventDefault();
              e.stopPropagation();
              if (e.currentTarget === e.target) setDragOverZone(false);
            }}
            onDrop={async (e) => {
              e.preventDefault();
              e.stopPropagation();
              setDragOverZone(false);
              const droppedFiles = Array.from(e.dataTransfer?.files ?? []);
              const droppedText = e.dataTransfer?.getData("text/plain")?.trim() || "";
              const pathCandidates = droppedFiles
                .map((f) => (f as File & { path?: string }).path)
                .filter((p): p is string => Boolean(p));

              if (pathCandidates.length > 0) {
                const merged = Array.from(new Set([...filePaths, ...pathCandidates]));
                setFilePaths(merged);
                setParsing(true);
                setErrorMsg(null);
                try {
                  const parsed = await api.parseCaseIntake(rawText.trim() || undefined, merged, false);
                  setDraft((prev) => ({
                    ...parsed,
                    createStarterNodes: prev.createStarterNodes,
                    initArchiveFolders: prev.initArchiveFolders,
                  }));
                } catch (err) {
                  setErrorMsg(String(err));
                } finally {
                  setParsing(false);
                }
                return;
              }

              const imageFile = droppedFiles.find((f) => f.type.startsWith("image/"));
              if (imageFile) {
                const reader = new FileReader();
                reader.onload = async () => {
                  try {
                    const p = await api.pocketSaveClipboardImage(String(reader.result || ""));
                    const merged = Array.from(new Set([...filePaths, p]));
                    setFilePaths(merged);
                    setParsing(true);
                    const parsed = await api.parseCaseIntake(rawText.trim() || undefined, merged, false);
                    setDraft((prev) => ({
                      ...parsed,
                      createStarterNodes: prev.createStarterNodes,
                      initArchiveFolders: prev.initArchiveFolders,
                    }));
                  } catch (err) {
                    setErrorMsg(String(err));
                  } finally {
                    setParsing(false);
                  }
                };
                reader.readAsDataURL(imageFile);
                return;
              }

              const textFile = droppedFiles.find(
                (f) => f.type.startsWith("text/") || /\.(txt|md|json|eml|csv)$/i.test(f.name)
              );
              if (textFile) {
                try {
                  const txt = await textFile.text();
                  const combinedTxt = [rawText.trim(), txt.trim()].filter(Boolean).join("\n");
                  setRawText(combinedTxt);
                  setParsing(true);
                  const parsed = await api.parseCaseIntake(combinedTxt, filePaths.length > 0 ? filePaths : undefined, false);
                  setDraft((prev) => ({
                    ...parsed,
                    createStarterNodes: prev.createStarterNodes,
                    initArchiveFolders: prev.initArchiveFolders,
                  }));
                } catch (err) {
                  setErrorMsg(String(err));
                } finally {
                  setParsing(false);
                }
                return;
              }

              if (droppedText) {
                const combinedTxt = [rawText.trim(), droppedText].filter(Boolean).join("\n");
                setRawText(combinedTxt);
                setParsing(true);
                try {
                  const parsed = await api.parseCaseIntake(combinedTxt, filePaths.length > 0 ? filePaths : undefined, false);
                  setDraft((prev) => ({
                    ...parsed,
                    createStarterNodes: prev.createStarterNodes,
                    initArchiveFolders: prev.initArchiveFolders,
                  }));
                } catch (err) {
                  setErrorMsg(String(err));
                } finally {
                  setParsing(false);
                }
              } else if (droppedFiles.length > 0) {
                setErrorMsg(`已识别拖入文件 ${droppedFiles.map((f) => f.name).join("、")}，请点击右侧「选文件」读取本地完整路径。`);
              }
            }}
            style={{
              padding: 12,
              display: "flex",
              flexDirection: "column",
              gap: 8,
              border: dragOverZone
                ? "2px dashed var(--c-primary)"
                : "1px dashed var(--c-border-strong)",
              background: dragOverZone ? "var(--c-primary-light)" : undefined,
              transition: "border-color 0.15s ease, background 0.15s ease",
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <span style={{ fontSize: 12, fontWeight: 600, display: "flex", alignItems: "center", gap: 6 }}>
                <UploadCloud size={14} style={{ color: "var(--c-primary)" }} />
                {dragOverZone
                  ? "松开鼠标即可导入并自动提取立案要素…"
                  : "拖入或粘贴官文/短信/来函原文，或选取 PDF / 扫描图片 / Word："}
              </span>
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={() => void handlePickFiles()}>
                  <FileUp size={13} /> 选文件 {filePaths.length > 0 ? `(${filePaths.length})` : ""}
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 12 }}
                  disabled={parsing}
                  onClick={() => void handleRunParse(false)}
                >
                  <Zap size={13} /> {parsing ? "解析中…" : "规则秒级解析"}
                </button>
                <button
                  type="button"
                  className="btn-primary"
                  style={{ fontSize: 12 }}
                  disabled={parsing}
                  onClick={() => void handleRunParse(true)}
                >
                  <Sparkles size={13} /> AI 深度补全
                </button>
              </div>
            </div>
            <textarea
              className="input-token"
              rows={2}
              value={rawText}
              onChange={(e) => setRawText(e.target.value)}
              onPaste={(e) => {
                const items = Array.from(e.clipboardData?.items ?? []);
                const img = items.find((it) => it.type.startsWith("image/"));
                const f = img?.getAsFile();
                if (!f) return;
                e.preventDefault();
                const reader = new FileReader();
                reader.onload = async () => {
                  try {
                    const p = await api.pocketSaveClipboardImage(String(reader.result || ""));
                    const merged = Array.from(new Set([...filePaths, p]));
                    setFilePaths(merged);
                    setParsing(true);
                    const parsed = await api.parseCaseIntake(rawText.trim() || undefined, merged, false);
                    setDraft((prev) => ({
                      ...parsed,
                      createStarterNodes: prev.createStarterNodes,
                      initArchiveFolders: prev.initArchiveFolders,
                    }));
                  } catch (err) {
                    setErrorMsg(String(err));
                  } finally {
                    setParsing(false);
                  }
                };
                reader.readAsDataURL(f);
              }}
              placeholder="例如：受理通知书 (2026)示例知民初001号 原告甲科技公司诉被告乙制造公司侵害发明专利权纠纷 ZL202210000001.X，2026-12-03送达（支持 ⌘V 粘贴截图）..."
              style={{ fontSize: 12.5, resize: "vertical" }}
            />
            {filePaths.length > 0 && (
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                {filePaths.map((fp) => (
                  <span key={fp} className="dl-chip" style={{ fontSize: 11 }}>
                    {fp.split("/").pop()}
                    <button
                      type="button"
                      style={{ border: 0, background: "transparent", cursor: "pointer", marginLeft: 4, color: "inherit" }}
                      onClick={() => {
                        setFilePaths((prev) => prev.filter((x) => x !== fp));
                        setDraft((prev) => ({
                          ...prev,
                          sourceFilePaths: prev.sourceFilePaths.filter((x) => x !== fp),
                        }));
                      }}
                    >
                      ×
                    </button>
                  </span>
                ))}
              </div>
            )}
            {draft.warnings.length > 0 && (
              <div style={{ fontSize: 11.5, color: "var(--c-warning)" }}>
                提示：{draft.warnings.join(" · ")}
              </div>
            )}
          </div>

          {/* Step B: 4+2 Procedure Track Cards */}
          <div>
            <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-secondary)", marginBottom: 6 }}>
              1. 选择法定程序轨道（决定起步节点、法定审限与角色校验）
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "repeat(4, minmax(0, 1fr))", gap: 8 }}>
              {coreTracks.map((t) => {
                const active = draft.procedureTrack === t.track;
                return (
                  <button
                    key={t.track}
                    type="button"
                    onClick={() => switchTrack(t.track)}
                    style={{
                      textAlign: "left",
                      padding: "9px 10px",
                      borderRadius: 9,
                      border: `1.5px solid ${active ? "var(--c-primary)" : "var(--c-border)"}`,
                      background: active ? "var(--c-primary-light)" : "var(--c-bg-card)",
                      cursor: "pointer",
                      display: "flex",
                      flexDirection: "column",
                      gap: 3,
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <strong style={{ fontSize: 13, color: active ? "var(--c-primary)" : "var(--c-text-heading)" }}>
                        {t.label}
                      </strong>
                      <span className={active ? "dl-chip dl-chip--r4" : "dl-chip"} style={{ fontSize: 10 }}>
                        {t.badgeLabel}
                      </span>
                    </div>
                    <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)", lineHeight: 1.35 }}>
                      {t.subtitle.slice(0, 26)}
                    </div>
                  </button>
                );
              })}
            </div>
            {extraTracks.length > 0 && (
              <div style={{ display: "flex", gap: 6, marginTop: 6, alignItems: "center" }}>
                <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>辅助程序：</span>
                {extraTracks.map((t) => {
                  const active = draft.procedureTrack === t.track;
                  return (
                    <button
                      key={t.track}
                      type="button"
                      onClick={() => switchTrack(t.track)}
                      className={active ? "btn-primary" : "btn-secondary"}
                      style={{ fontSize: 11, padding: "3px 9px" }}
                    >
                      {t.label}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {/* Step C: Role-Adaptive Essential Fields (6-8 fields) */}
          <div style={{ display: "grid", gridTemplateColumns: "repeat(3, minmax(0, 1fr))", gap: 10 }}>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>客户分组 *</span>
                {knownClientGroups.length > 0 && (
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 10.5, padding: "0 4px", color: "var(--c-primary)" }}
                    onClick={() => setClientMenuOpen((v) => !v)}
                  >
                    {clientMenuOpen ? "收起已有客户" : `选已有 (${knownClientGroups.length})`}
                  </button>
                )}
              </div>
              <input
                className="input-token"
                style={{ width: "100%" }}
                value={draft.clientGroup}
                onChange={(e) => setDraft({ ...draft, clientGroup: e.target.value })}
                placeholder="如 甲科技集团 / 某事业部"
              />
              {clientMenuOpen && knownClientGroups.length > 0 && (
                <div style={{ display: "flex", gap: 4, flexWrap: "wrap", marginTop: 5 }}>
                  {knownClientGroups.map((cg) => (
                    <button
                      key={cg}
                      type="button"
                      className={draft.clientGroup === cg ? "pill-btn is-active" : "pill-btn"}
                      style={{ fontSize: 10.5, padding: "1px 7px" }}
                      onClick={() => {
                        setDraft({ ...draft, clientGroup: cg });
                        setClientMenuOpen(false);
                      }}
                    >
                      {cg}
                    </button>
                  ))}
                </div>
              )}
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>案件代号（留空自动生成）</div>
              <input
                className="input-token font-mono-code"
                value={draft.matterCode}
                onChange={(e) => setDraft({ ...draft, matterCode: e.target.value })}
                placeholder="如 C-101 / R-101"
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>我方程序地位</div>
              <CustomSelect
                width="100%"
                value={draft.ourRole}
                onChange={(v) => setDraft({ ...draft, ourRole: v })}
                options={(activeTrackDef?.validRoles ?? ["原告", "被告", "第三人"]).map((r) => ({
                  value: r,
                  label: r,
                }))}
              />
            </div>

            <div style={{ gridColumn: "span 2" }}>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>案件名称 *</div>
              <input
                className="input-token"
                required
                value={draft.title}
                onChange={(e) => setDraft({ ...draft, title: e.target.value })}
                placeholder="如 6号专利侵害发明专利权纠纷 VS 某科技公司"
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>收文/立案起算日</div>
              <input
                type="date"
                className="input-token"
                value={draft.anchorDate}
                onChange={(e) => setDraft({ ...draft, anchorDate: e.target.value, filingDate: e.target.value })}
              />
            </div>

            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>案号 / 发文号</div>
              <input
                className="input-token font-mono-code"
                value={draft.docketNo}
                onChange={(e) => setDraft({ ...draft, docketNo: e.target.value })}
                placeholder="如 (2026)示例民初001号 / 4W100000"
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>审理法院 / 机关</div>
              <input
                className="input-token"
                value={draft.forum}
                onChange={(e) => {
                  autoForumRef.current = null;
                  setDraft({ ...draft, forum: e.target.value });
                }}
                placeholder="如 某市中院 / 国家知识产权局"
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>涉案专利号（自动关联并行案）</div>
              <input
                className="input-token font-mono-code"
                value={draft.patentNo}
                onChange={(e) => setDraft({ ...draft, patentNo: e.target.value })}
                placeholder="ZL20..."
              />
            </div>

            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>对方当事人 / 被告机关</div>
              <input
                className="input-token"
                value={draft.opponentEntities}
                onChange={(e) => {
                  autoOpponentRef.current = null;
                  setDraft({ ...draft, opponentEntities: e.target.value });
                }}
                placeholder="对方名称或国家知识产权局"
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>细分程序类型</div>
              <CustomSelect
                width="100%"
                value={draft.subTrack}
                onChange={(st) => {
                  setDraft((prev) => {
                    let nextOpponent = prev.opponentEntities;
                    let nextForum = prev.forum;
                    if (autoForumRef.current && nextForum.trim() === autoForumRef.current) {
                      nextForum = "";
                      autoForumRef.current = null;
                    }
                    if (autoOpponentRef.current && nextOpponent.trim() === autoOpponentRef.current) {
                      nextOpponent = "";
                      autoOpponentRef.current = null;
                    }
                    if (st === "cnipa_validity") {
                      if (!nextOpponent.trim()) {
                        nextOpponent = "国家知识产权局";
                        autoOpponentRef.current = nextOpponent;
                      }
                      if (!nextForum.trim()) {
                        nextForum = "北京知识产权法院";
                        autoForumRef.current = nextForum;
                      }
                    }
                    return {
                      ...prev,
                      subTrack: st,
                      opponentEntities: nextOpponent,
                      forum: nextForum,
                    };
                  });
                }}
                options={(activeTrackDef?.subTracks ?? []).map((st) => ({
                  value: st.key,
                  label: st.label,
                }))}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>审级 / 阶段</div>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
                <CustomSelect
                  width="100%"
                  value={draft.instanceLevel}
                  onChange={(v) => setDraft({ ...draft, instanceLevel: v })}
                  options={(activeTrackDef?.instanceOptions ?? ["一审"]).map((opt) => ({
                    value: opt,
                    label: opt,
                  }))}
                />
                <CustomSelect
                  width="100%"
                  value={draft.currentPhaseKey}
                  onChange={(v) => setDraft({ ...draft, currentPhaseKey: v })}
                  options={(activeTrackDef?.stages ?? []).map((st) => ({
                    value: st.key,
                    label: st.shortLabel,
                  }))}
                />
              </div>
            </div>
          </div>

          {/* Track-Specific Legal Rule Strip */}
          <div
            className="ui-panel-subtle"
            style={{
              padding: "8px 12px",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: 10,
              flexWrap: "wrap",
              fontSize: 12,
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <Scale size={14} style={{ color: "var(--c-primary)" }} />
              {draft.procedureTrack === "admin_ruling" && (
                <span>行政裁决法定节拍：收到请求后 <strong>5个工作日</strong> 立案审查，自立案起 <strong>3个月</strong> 法定审结，决定不服 <strong>15日</strong> 起诉。</span>
              )}
              {draft.procedureTrack === "patent_invalidation" && (
                <span>专利无效程序：支持 <strong>4W/5W/6W</strong>，转文 <strong>1个月答复（不得延长）</strong>，口审回执 <strong>7日内（≤4名出庭人）</strong>。</span>
              )}
              {draft.procedureTrack === "admin_litigation" && (
                <span>
                  {draft.subTrack === "admin_ruling_review"
                    ? "不服地方专利行政裁决起诉期为 15 日（《专利法》第70条）。"
                    : "不服国知局无效/复审决定起诉期为 3 个月（《专利法》第46条），专属北京知产法院管辖。"}
                </span>
              )}
              {(draft.procedureTrack === "civil_litigation" ||
                draft.procedureTrack === "pre_lit_testing" ||
                draft.procedureTrack === "patent_prosecution") && (
                <span>民诉/前期轨道：答辩/管辖异议按 15日（涉外无住所 30日）顺延节假日；支持保全裁定 5日复议监控。</span>
              )}
            </div>

            {(draft.procedureTrack === "civil_litigation" || draft.procedureTrack === "admin_litigation") && (
              <label style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer", fontWeight: 600 }}>
                <input
                  type="checkbox"
                  checked={draft.hasForeignNoDomicile}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      hasForeignNoDomicile: e.target.checked,
                      isForeignRelated: e.target.checked || draft.isForeignRelated,
                    })
                  }
                />
                涉外无住所当事人（30日答辩/上诉）
              </label>
            )}
          </div>

          {/* Live Starter Milestones & Statutory Rules Preview */}
          {draft.createStarterNodes && starterPreview.length > 0 && (
            <div
              className="ui-panel-subtle"
              style={{
                padding: "10px 12px",
                display: "flex",
                flexDirection: "column",
                gap: 7,
                border: "1px solid var(--c-border)",
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span style={{ fontSize: 12, fontWeight: 700, display: "inline-flex", alignItems: "center", gap: 6, color: "var(--c-primary)" }}>
                  <CalendarClock size={13} /> 将生成的起步排期预览（{starterPreview.length} 项 · 起算日 {draft.anchorDate || localTodayYmd()}）
                </span>
                <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                  {activeTrackDef?.label || draft.procedureTrack} · 我方「{draft.ourRole}」
                </span>
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(240px, 1fr))", gap: 7 }}>
                {starterPreview.map((item, idx) => (
                  <div
                    key={`${item.title}-${idx}`}
                    style={{
                      padding: "7px 9px",
                      borderRadius: 8,
                      background: "var(--c-bg-card)",
                      border: "1px solid var(--c-border-light)",
                      display: "flex",
                      flexDirection: "column",
                      gap: 3,
                    }}
                  >
                    <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 6 }}>
                      <span className={item.nodeKind === "法定期限" ? "dl-chip dl-chip--r1" : "dl-chip"} style={{ fontSize: 10 }}>
                        {item.nodeKind}
                      </span>
                      <span className="font-mono-code" style={{ fontSize: 11, fontWeight: 700, color: item.nodeKind === "法定期限" ? "var(--c-danger)" : "var(--c-primary)" }}>
                        {item.dueDateLabel}
                        {item.holidayVerified === false ? " [待核对]" : ""}
                      </span>
                    </div>
                    <div style={{ fontSize: 12, fontWeight: 600, color: "var(--c-text-heading)", lineHeight: 1.35 }}>
                      {item.title}
                    </div>
                    <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                      依据：{item.ruleBasis}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}

          {/* Optional Extra Details */}
          <div>
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 12, padding: "2px 6px" }}
              onClick={() => setShowMoreFields((v) => !v)}
            >
              {showMoreFields ? "收起专业轨道与主体扩展栏" : "+ 展开我方/第三人主体、专利类型、权利要求、裁判文号与标的额（可选）"}
            </button>
            {showMoreFields && (
              <div style={{ display: "grid", gridTemplateColumns: "repeat(3, minmax(0, 1fr))", gap: 8, marginTop: 8 }}>
                <input
                  className="input-token"
                  value={draft.ourEntities}
                  onChange={(e) => setDraft({ ...draft, ourEntities: e.target.value })}
                  placeholder="我方委托主体全称"
                />
                <input
                  className="input-token"
                  value={draft.thirdPartyEntities}
                  onChange={(e) => setDraft({ ...draft, thirdPartyEntities: e.target.value })}
                  placeholder="第三人 / 关联相对方（行诉常用）"
                />
                <CustomSelect
                  width="100%"
                  value={draft.patentType}
                  onChange={(v) => setDraft({ ...draft, patentType: v })}
                  options={[
                    { value: "发明", label: "发明专利" },
                    { value: "实用新型", label: "实用新型专利" },
                    { value: "外观设计", label: "外观设计专利" },
                    { value: "商业秘密/商标/版权", label: "其他知产客体" },
                  ]}
                />
                <input
                  className="input-token"
                  value={draft.patentTitle}
                  onChange={(e) => setDraft({ ...draft, patentTitle: e.target.value })}
                  placeholder="涉案专利名称"
                />
                <input
                  className="input-token"
                  value={draft.challengedClaims}
                  onChange={(e) => setDraft({ ...draft, challengedClaims: e.target.value })}
                  placeholder="主张/被请求无效权利要求（如 1-5, 8）"
                />
                <input
                  className="input-token"
                  value={draft.decisionOrRulingNo}
                  onChange={(e) => setDraft({ ...draft, decisionOrRulingNo: e.target.value })}
                  placeholder="决定/裁决文号（如 第580123号）"
                />
                <input
                  className="input-token"
                  value={draft.accusedProduct}
                  onChange={(e) => setDraft({ ...draft, accusedProduct: e.target.value })}
                  placeholder="被控侵权产品 / 型号"
                />
                <input
                  className="input-token"
                  value={draft.presidingJudge}
                  onChange={(e) => setDraft({ ...draft, presidingJudge: e.target.value })}
                  placeholder="承办法官 / 主审员"
                />
                <input
                  className="input-token"
                  value={draft.clerkName}
                  onChange={(e) => setDraft({ ...draft, clerkName: e.target.value })}
                  placeholder="书记员姓名"
                />
                <input
                  className="input-token"
                  value={draft.clerkContact}
                  onChange={(e) => setDraft({ ...draft, clerkContact: e.target.value })}
                  placeholder="法庭 / 审查部联系电话"
                />
                <input
                  type="number"
                  className="input-token"
                  value={draft.claimAmountWan || ""}
                  onChange={(e) => setDraft({ ...draft, claimAmountWan: Number(e.target.value) || 0 })}
                  placeholder="诉讼/赔偿标的（万元）"
                />
              </div>
            )}
          </div>

          {/* Auto-discovered Same-Patent Cross-Track Relations */}
          {candidateRelatedMatters.length > 0 && (
            <div className="ui-panel-subtle" style={{ padding: 10 }}>
              <div style={{ fontSize: 12, fontWeight: 600, display: "flex", alignItems: "center", gap: 6, marginBottom: 6 }}>
                <GitBranch size={13} style={{ color: "var(--c-primary)" }} />
                关联并行程序（同专利民诉 ↔ 无效 ↔ 行政裁决 ↔ 行诉互锁视图）
              </div>
              <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                {candidateRelatedMatters.slice(0, 8).map(({ matter, reason }) => {
                  const checked = draft.relatedMatterCodes.includes(matter.matterCode);
                  return (
                    <label
                      key={matter.matterCode}
                      style={{
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 5,
                        padding: "4px 9px",
                        borderRadius: 7,
                        border: `1px solid ${checked ? "var(--c-primary)" : "var(--c-border)"}`,
                        background: checked ? "var(--c-primary-light)" : "var(--c-bg-card)",
                        fontSize: 11.5,
                        cursor: "pointer",
                      }}
                    >
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={() => toggleRelatedCode(matter.matterCode)}
                      />
                      <strong>{matter.matterCode}</strong>
                      <span style={{ color: "var(--c-text-secondary)" }}>
                        {matter.caseType}
                        {reason ? ` · ${reason}` : ""}
                      </span>
                    </label>
                  );
                })}
              </div>
            </div>
          )}

          {errorMsg && (
            <div
              style={{
                padding: "8px 12px",
                borderRadius: 8,
                background: "var(--c-danger-light)",
                color: "var(--c-danger)",
                fontSize: 12,
              }}
            >
              {errorMsg}
            </div>
          )}

          {/* Footer Controls */}
          <div
            style={{
              paddingTop: 10,
              borderTop: "1px solid var(--c-border-light)",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: 10,
              flexWrap: "wrap",
            }}
          >
            <div style={{ display: "flex", gap: 14, flexWrap: "wrap", fontSize: 12 }}>
              <label style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
                <input
                  type="checkbox"
                  checked={draft.createStarterNodes}
                  onChange={(e) => setDraft({ ...draft, createStarterNodes: e.target.checked })}
                />
                自动生成本程序法定起步排期节点
              </label>
              <label style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
                <input
                  type="checkbox"
                  checked={draft.initArchiveFolders}
                  onChange={(e) => setDraft({ ...draft, initArchiveFolders: e.target.checked })}
                />
                初始化 01~06 标准案卷目录
              </label>
            </div>
            <div style={{ display: "flex", gap: 8 }}>
              <button type="button" className="btn-ghost" onClick={onClose}>
                取消
              </button>
              <button type="submit" className="btn-primary" disabled={creating}>
                <Check size={14} /> {creating ? "建档中…" : "立即立项建档"}
              </button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
};
