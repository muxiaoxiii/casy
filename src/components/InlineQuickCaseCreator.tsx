import React, { useEffect, useMemo, useState } from "react";
import { Check, FolderPlus, RefreshCw, Sparkles, X } from "lucide-react";
import { api, localTodayYmd } from "../lib/ipc";
import { isImeComposing } from "../lib/keyboard";
import type {
  CaseIntakeDraft,
  CreateCaseIntakeResult,
  ProcedureTrackDef,
} from "../lib/types";
import { CustomSelect } from "./ui/Primitives";

export interface InlineQuickCaseCreatorProps {
  seedText?: string;
  seedFilePaths?: string[];
  defaultCreateStarterNodes?: boolean;
  compact?: boolean;
  titleLabel?: string;
  onCreated: (res: CreateCaseIntakeResult) => void;
  onCancel?: () => void;
}

const FALLBACK_TRACKS: Array<{ value: string; label: string; defaultSub: string; defaultInstance: string; defaultRole: string }> = [
  { value: "civil_litigation", label: "民事诉讼", defaultSub: "patent_infringement", defaultInstance: "一审", defaultRole: "原告" },
  { value: "patent_invalidation", label: "专利无效", defaultSub: "patent_invalidation", defaultInstance: "审查", defaultRole: "请求人" },
  { value: "admin_litigation", label: "行政诉讼", defaultSub: "cnipa_validity", defaultInstance: "一审", defaultRole: "原告" },
  { value: "admin_ruling", label: "行政裁决", defaultSub: "infringement_ruling", defaultInstance: "行政处理", defaultRole: "请求人" },
  { value: "arbitration", label: "商事仲裁", defaultSub: "commercial_arbitration", defaultInstance: "仲裁", defaultRole: "申请人" },
  { value: "non_litigation", label: "专项非诉", defaultSub: "advisory", defaultInstance: "专项", defaultRole: "顾问方" },
];

function filenameTitleFallback(filePath?: string): string {
  if (!filePath) return "";
  const base = filePath.split(/[/\\]/).pop() || "";
  const noExt = base.replace(/\.[^.]+$/, "");
  return noExt.replace(/^[0-9]{4}[-_.][0-9]{2}[-_.][0-9]{2}[_\-\s]*/, "").trim();
}

function makeEmptyQuickDraft(
  defaultCreateStarterNodes: boolean,
  seedText?: string,
  seedFilePaths?: string[]
): CaseIntakeDraft {
  const today = localTodayYmd();
  const titleFromFile = filenameTitleFallback(seedFilePaths?.[0]);
  const titleFromText = (seedText || "")
    .split(/\r?\n/)[0]
    .trim()
    .slice(0, 48);
  return {
    matterCode: "",
    title: titleFromFile || titleFromText,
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
    createStarterNodes: defaultCreateStarterNodes,
    initArchiveFolders: true,
    relatedMatterCodes: [],
    sourceFilePaths: seedFilePaths ?? [],
    matchedRelatedHints: [],
    warnings: [],
    aiUsed: false,
    extractedSnippet: "",
  };
}

export const InlineQuickCaseCreator: React.FC<InlineQuickCaseCreatorProps> = ({
  seedText,
  seedFilePaths,
  defaultCreateStarterNodes = false,
  compact = false,
  titleLabel = "自动新增归属案件（提取要素并建档）",
  onCreated,
  onCancel,
}) => {
  const [tracks, setTracks] = useState<ProcedureTrackDef[]>([]);
  const [draft, setDraft] = useState<CaseIntakeDraft>(() =>
    makeEmptyQuickDraft(defaultCreateStarterNodes, seedText, seedFilePaths)
  );
  const [parsing, setParsing] = useState(false);
  const [aiLoading, setAiLoading] = useState(false);
  const [creating, setCreating] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const seedSig = `${seedText ?? ""}|${(seedFilePaths ?? []).join(";")}|${defaultCreateStarterNodes}`;

  useEffect(() => {
    api.listProcedureTracks().then(setTracks).catch(() => {});
  }, []);

  useEffect(() => {
    setErrorMsg(null);
    setDraft(makeEmptyQuickDraft(defaultCreateStarterNodes, seedText, seedFilePaths));
    const cleanText = seedText?.trim() || "";
    const cleanPaths = (seedFilePaths ?? []).filter((p) => p.trim().length > 0);
    if (!cleanText && cleanPaths.length === 0) return;

    let active = true;
    setParsing(true);
    api
      .parseCaseIntake(cleanText || undefined, cleanPaths.length > 0 ? cleanPaths : undefined, false)
      .then((parsed) => {
        if (!active) return;
        setDraft({
          ...parsed,
          title: parsed.title?.trim() || filenameTitleFallback(cleanPaths[0]) || cleanText.slice(0, 48),
          createStarterNodes: defaultCreateStarterNodes,
          initArchiveFolders: true,
        });
      })
      .catch(() => {})
      .finally(() => {
        if (active) setParsing(false);
      });
    return () => {
      active = false;
    };
  }, [seedSig]);

  const trackOptions = useMemo(() => {
    if (tracks.length > 0) {
      return tracks.map((t) => ({ value: t.track, label: t.label }));
    }
    return FALLBACK_TRACKS.map((t) => ({ value: t.value, label: t.label }));
  }, [tracks]);

  const handleTrackChange = (trackVal: string) => {
    const matched = tracks.find((t) => t.track === trackVal);
    if (matched) {
      const sub = matched.subTracks[0];
      setDraft((prev) => ({
        ...prev,
        procedureTrack: matched.track,
        subTrack: sub?.key || prev.subTrack,
        instanceLevel: matched.instanceOptions[0] || prev.instanceLevel,
        currentPhaseKey: matched.stages[0]?.key || prev.currentPhaseKey,
        ourRole: matched.validRoles[0] || prev.ourRole,
      }));
      return;
    }
    const fb = FALLBACK_TRACKS.find((t) => t.value === trackVal);
    setDraft((prev) => ({
      ...prev,
      procedureTrack: trackVal,
      subTrack: fb?.defaultSub || prev.subTrack,
      instanceLevel: fb?.defaultInstance || prev.instanceLevel,
      ourRole: fb?.defaultRole || prev.ourRole,
    }));
  };

  const handleAiExtract = async () => {
    const cleanText = seedText?.trim() || draft.title.trim();
    const cleanPaths = (seedFilePaths ?? []).filter((p) => p.trim().length > 0);
    if (!cleanText && cleanPaths.length === 0) {
      setErrorMsg("请先输入案件标题或关联文书后再执行 AI 识别。");
      return;
    }
    setAiLoading(true);
    setErrorMsg(null);
    try {
      const parsed = await api.parseCaseIntake(
        cleanText || undefined,
        cleanPaths.length > 0 ? cleanPaths : undefined,
        true
      );
      setDraft((prev) => ({
        ...parsed,
        title: parsed.title?.trim() || prev.title,
        matterCode: prev.matterCode.trim() || parsed.matterCode,
        createStarterNodes: prev.createStarterNodes,
        initArchiveFolders: prev.initArchiveFolders,
      }));
    } catch (e) {
      setErrorMsg(`AI 要素提取失败：${String(e)}`);
    } finally {
      setAiLoading(false);
    }
  };

  const handleCreate = async () => {
    if (!draft.title.trim()) {
      setErrorMsg("请填写新案件名称（系统将自动分配事项编号与归档目录）。");
      return;
    }
    setCreating(true);
    setErrorMsg(null);
    try {
      const res = await api.createCaseIntake({
        ...draft,
        title: draft.title.trim(),
        matterCode: draft.matterCode.trim(),
        clientGroup: draft.clientGroup.trim() || "默认客户",
      });
      onCreated(res);
    } catch (e) {
      setErrorMsg(`新建案件失败：${String(e)}`);
    } finally {
      setCreating(false);
    }
  };

  return (
    <div
      className="ui-panel-subtle"
      style={{
        padding: compact ? 10 : 12,
        borderRadius: 9,
        border: "1px solid color-mix(in srgb, var(--c-primary) 42%, var(--c-border))",
        background: "color-mix(in srgb, var(--c-primary) 5%, var(--c-bg-card))",
        display: "flex",
        flexDirection: "column",
        gap: 8,
      }}
    >
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <span style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12.5, fontWeight: 700, color: "var(--c-primary)" }}>
          <FolderPlus size={14} />
          {titleLabel}
          {parsing && (
            <span style={{ fontSize: 11, fontWeight: 500, color: "var(--c-text-secondary)", display: "inline-flex", alignItems: "center", gap: 4 }}>
              <RefreshCw size={11} className="spin-slow" /> 正在识别文书要素…
            </span>
          )}
        </span>
        <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11, padding: "2px 8px" }}
            disabled={aiLoading || parsing || creating}
            onClick={() => void handleAiExtract()}
            title="调用大模型读取文件/文本并自动填充案名、案号、客户与程序类型"
          >
            <Sparkles size={11} /> {aiLoading ? "识别中…" : "AI 提取要素"}
          </button>
          {onCancel && (
            <button
              type="button"
              className="btn-ghost"
              style={{ padding: 3 }}
              onClick={onCancel}
              aria-label="收起自动建案"
            >
              <X size={13} />
            </button>
          )}
        </div>
      </div>

      {errorMsg && (
        <div
          style={{
            padding: "6px 9px",
            borderRadius: 6,
            background: "var(--c-danger-light)",
            color: "var(--c-danger)",
            fontSize: 11.5,
          }}
        >
          {errorMsg}
        </div>
      )}

      <div style={{ display: "grid", gridTemplateColumns: "1.6fr 1fr 1fr", gap: 6 }}>
        <div>
          <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>
            案件名称 *
          </div>
          <input
            className="input-token"
            style={{ width: "100%", fontSize: 12, padding: "4px 8px", fontWeight: 600 }}
            placeholder="如：某专利侵权纠纷一审"
            value={draft.title}
            onChange={(e) => setDraft((prev) => ({ ...prev, title: e.target.value }))}
            onKeyDown={(e) => {
              if (isImeComposing(e)) return;
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                void handleCreate();
              }
            }}
          />
        </div>
        <div>
          <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>
            事项编号（留空自动生成）
          </div>
          <input
            className="input-token font-mono-code"
            style={{ width: "100%", fontSize: 12, padding: "4px 8px" }}
            placeholder="自动编号"
            value={draft.matterCode}
            onChange={(e) => setDraft((prev) => ({ ...prev, matterCode: e.target.value }))}
          />
        </div>
        <div>
          <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>
            客户分组
          </div>
          <input
            className="input-token"
            style={{ width: "100%", fontSize: 12, padding: "4px 8px" }}
            placeholder="默认客户"
            value={draft.clientGroup}
            onChange={(e) => setDraft((prev) => ({ ...prev, clientGroup: e.target.value }))}
          />
        </div>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "130px 1fr 1fr 1fr", gap: 6, alignItems: "end" }}>
        <div>
          <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>
            程序类型
          </div>
          <CustomSelect
            compact
            width="100%"
            value={draft.procedureTrack}
            onChange={handleTrackChange}
            options={trackOptions}
          />
        </div>
        <div>
          <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>
            案号 / 程序号
          </div>
          <input
            className="input-token"
            style={{ width: "100%", fontSize: 11.5, padding: "4px 7px" }}
            placeholder="如：(2026)苏05民初..."
            value={draft.docketNo}
            onChange={(e) => setDraft((prev) => ({ ...prev, docketNo: e.target.value }))}
          />
        </div>
        <div>
          <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>
            专利号 / 标的
          </div>
          <input
            className="input-token"
            style={{ width: "100%", fontSize: 11.5, padding: "4px 7px" }}
            placeholder="如：ZL202..."
            value={draft.patentNo}
            onChange={(e) => setDraft((prev) => ({ ...prev, patentNo: e.target.value }))}
          />
        </div>
        <div>
          <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>
            审理机关
          </div>
          <input
            className="input-token"
            style={{ width: "100%", fontSize: 11.5, padding: "4px 7px" }}
            placeholder="法院 / 国知局"
            value={draft.forum}
            onChange={(e) => setDraft((prev) => ({ ...prev, forum: e.target.value }))}
          />
        </div>
      </div>

      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap", paddingTop: 2 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap", fontSize: 11.5 }}>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 4, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={draft.createStarterNodes}
              onChange={(e) => setDraft((prev) => ({ ...prev, createStarterNodes: e.target.checked }))}
            />
            <span>同步生成首期节点</span>
          </label>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 4, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={draft.initArchiveFolders}
              onChange={(e) => setDraft((prev) => ({ ...prev, initArchiveFolders: e.target.checked }))}
            />
            <span>初始化 01-06 归档目录</span>
          </label>
        </div>
        <div style={{ display: "flex", gap: 6 }}>
          {onCancel && (
            <button type="button" className="btn-secondary" style={{ fontSize: 11.5, padding: "4px 10px" }} onClick={onCancel}>
              取消
            </button>
          )}
          <button
            type="button"
            className="btn-primary"
            style={{ fontSize: 11.5, padding: "4px 12px" }}
            disabled={creating || !draft.title.trim()}
            onClick={() => void handleCreate()}
          >
            <Check size={12} /> {creating ? "建案中…" : "确认新建并归入此案"}
          </button>
        </div>
      </div>
    </div>
  );
};
