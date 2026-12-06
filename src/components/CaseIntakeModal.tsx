import React, { useEffect, useMemo, useRef, useState } from "react";
import {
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
            style={{
              padding: 12,
              display: "flex",
              flexDirection: "column",
              gap: 8,
              border: "1px dashed var(--c-border-strong)",
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <span style={{ fontSize: 12, fontWeight: 600, display: "flex", alignItems: "center", gap: 6 }}>
                <UploadCloud size={14} style={{ color: "var(--c-primary)" }} />
                粘贴官文/短信/来函原文，或选取 PDF / 扫描图片 / Word：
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
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>客户分组 *</div>
              <input
                list="casy-client-groups"
                className="input-token"
                value={draft.clientGroup}
                onChange={(e) => setDraft({ ...draft, clientGroup: e.target.value })}
                placeholder="如 甲科技集团 / 某事业部"
              />
              <datalist id="casy-client-groups">
                {knownClientGroups.map((cg) => (
                  <option key={cg} value={cg} />
                ))}
              </datalist>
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
