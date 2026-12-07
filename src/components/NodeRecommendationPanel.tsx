import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  CalendarClock,
  Check,
  ChevronDown,
  ChevronRight,
  FileText,
  FolderPlus,
  Layers,
  RefreshCw,
  Scale,
  ShieldAlert,
  Sparkles,
  X,
} from "lucide-react";
import { api } from "../lib/ipc";
import type {
  AdoptRecommendationResult,
  Matter,
  RecommendationBundle,
  RecommendationRequest,
  RecommendedNodeItem,
} from "../lib/types";
import { InlineQuickCaseCreator } from "./InlineQuickCaseCreator";
import { CustomSelect } from "./ui/Primitives";

interface EditableRow extends RecommendedNodeItem {
  checked: boolean;
  editedTitle: string;
  editedDueDate: string;
  editedDueTime: string;
}

interface NodeRecommendationPanelProps {
  request: RecommendationRequest;
  matters: Matter[];
  compact?: boolean;
  title?: string;
  onAdopted?: (res: AdoptRecommendationResult) => void;
  onMatterCreated?: (matter: Matter) => void;
  onClose?: () => void;
}

export const NodeRecommendationPanel: React.FC<NodeRecommendationPanelProps> = ({
  request,
  matters,
  compact = false,
  title,
  onAdopted,
  onMatterCreated,
  onClose,
}) => {
  const [bundle, setBundle] = useState<RecommendationBundle | null>(null);
  const [loading, setLoading] = useState(false);
  const [aiLoading, setAiLoading] = useState(false);
  const [adopting, setAdopting] = useState(false);
  const [error, setError] = useState("");

  // Interactive overrides (reset when primary target changes)
  const [matterCodeOverride, setMatterCodeOverride] = useState<string>("");
  const [playbookOverride, setPlaybookOverride] = useState<string>("");
  const [anchorOverride, setAnchorOverride] = useState<string>("");
  const [serviceModeOverride, setServiceModeOverride] = useState<string>("");
  const [partyScopeOverride, setPartyScopeOverride] = useState<string>("");

  const [rows, setRows] = useState<EditableRow[]>([]);
  const [selectedSiblings, setSelectedSiblings] = useState<string[]>([]);
  const [logEvent, setLogEvent] = useState(true);
  const [stagePatch, setStagePatch] = useState("");
  const [showSnippet, setShowSnippet] = useState(false);
  const [adoptedBanner, setAdoptedBanner] = useState("");
  const [localCreatedMatters, setLocalCreatedMatters] = useState<Matter[]>([]);
  const [showQuickCreate, setShowQuickCreate] = useState(false);

  const allMatters = useMemo(() => {
    const map = new Map<string, Matter>();
    for (const m of localCreatedMatters) map.set(m.matterCode, m);
    for (const m of matters) {
      if (!map.has(m.matterCode)) map.set(m.matterCode, m);
    }
    return Array.from(map.values());
  }, [localCreatedMatters, matters]);

  const targetSig = `${request.mode}|${request.dossierEntryId ?? ""}|${request.filePath ?? ""}|${request.matterCode ?? ""}|${request.rawTitle ?? ""}`;

  useEffect(() => {
    setMatterCodeOverride(request.matterCode ?? "");
    setPlaybookOverride(request.playbookId ?? "");
    setAnchorOverride(request.anchorDate ?? "");
    setServiceModeOverride(request.serviceMode ?? "");
    setPartyScopeOverride(request.partyScope ?? "");
    setAdoptedBanner("");
    setStagePatch("");
    setShowQuickCreate(false);
  }, [targetSig]);

  const effectiveRequest: RecommendationRequest = useMemo(
    () => ({
      ...request,
      matterCode: matterCodeOverride || request.matterCode || undefined,
      playbookId: playbookOverride || undefined,
      anchorDate: anchorOverride || undefined,
      serviceMode: serviceModeOverride || undefined,
      partyScope: partyScopeOverride || undefined,
    }),
    [request, matterCodeOverride, playbookOverride, anchorOverride, serviceModeOverride, partyScopeOverride]
  );

  const applyBundle = useCallback((b: RecommendationBundle) => {
    setBundle(b);
    setRows(
      b.items.map((item) => ({
        ...item,
        checked: item.selectedByDefault,
        editedTitle: item.title,
        editedDueDate: item.suggestedDueDate,
        editedDueTime: item.suggestedTimeHint || "",
      }))
    );
    setSelectedSiblings(
      b.siblingMatters.filter((s) => s.selectedByDefault).map((s) => s.matterCode)
    );
    if (!matterCodeOverride && b.matchedMatterCode) {
      setMatterCodeOverride(b.matchedMatterCode);
      setShowQuickCreate(false);
    } else if (!matterCodeOverride && !request.matterCode && !b.matchedMatterCode) {
      setShowQuickCreate(true);
    }
  }, [matterCodeOverride, request.matterCode]);

  const runRecommend = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const b = await api.recommendForTarget(effectiveRequest);
      applyBundle(b);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [effectiveRequest, applyBundle]);

  useEffect(() => {
    runRecommend();
  }, [runRecommend]);

  const handleAiEnrich = async () => {
    setAiLoading(true);
    setError("");
    try {
      const b = await api.recommendAiEnrich(effectiveRequest);
      if (b.selectedPlaybook?.id) {
        setPlaybookOverride(b.selectedPlaybook.id);
      }
      if (b.anchorDate) {
        setAnchorOverride(b.anchorDate);
      }
      if (b.serviceMode && b.serviceMode !== "unconfirmed") {
        setServiceModeOverride(b.serviceMode);
      }
      if (b.partyScope) {
        setPartyScopeOverride(b.partyScope);
      }
      applyBundle(b);
    } catch (e) {
      setError(`AI 提取失败：${String(e)}`);
    } finally {
      setAiLoading(false);
    }
  };

  const handleAdopt = async () => {
    if (!bundle) return;
    const activeMatter = matterCodeOverride || bundle.matchedMatterCode || "";
    if (!activeMatter) {
      setError("请先在上方选择一个归属案件，再采纳排期节点。");
      return;
    }
    const chosen = rows.filter((r) => r.checked);
    if (chosen.length === 0) {
      setError("请至少勾选一条待生成的节点。");
      return;
    }
    setAdopting(true);
    setError("");
    try {
      const res = await api.adoptRecommendations({
        matterCode: activeMatter,
        siblingMatterCodes: selectedSiblings,
        dossierEntryId: request.dossierEntryId ?? null,
        documentTitle: request.rawTitle || bundle.detectedDocKind,
        selectedPlaybookName: bundle.selectedPlaybook.name,
        items: chosen.map((c) => ({
          title: c.editedTitle.trim() || c.title,
          nodeKind: c.nodeKind,
          priority: c.priority,
          dueDate: c.editedDueDate.trim(),
          dueTime: c.editedDueTime.trim() || undefined,
          dateCertainty: c.dateCertainty,
          reviewStatus: c.reviewStatus,
          status: c.defaultStatus,
          owner: c.ownerHint || undefined,
          sourceBasis: c.sourceBasis,
          notes: c.notes || undefined,
          internalDraftStart: c.internalDraftStart || undefined,
          internalReviewDate: c.internalReviewDate || undefined,
          sendClientDate: c.sendClientDate || undefined,
        })),
        logProcessEvent: logEvent,
        updateMatterStage: stagePatch.trim() || null,
      });
      setAdoptedBanner(
        `已写入 ${res.createdNodes.length} 个排期节点（${res.createdNodes.map((n) => n.nodeCode).join("、")}）`
      );
      await runRecommend();
      onAdopted?.(res);
    } catch (e) {
      setError(`写入失败：${String(e)}`);
    } finally {
      setAdopting(false);
    }
  };

  const checkedCount = rows.filter((r) => r.checked).length;
  const activeAnchor = anchorOverride || bundle?.anchorDate || "";
  const activeService = serviceModeOverride || bundle?.serviceMode || "unconfirmed";
  const activePartyScope = partyScopeOverride || bundle?.partyScope || "domestic";
  const activeMatter = matterCodeOverride || bundle?.matchedMatterCode || "";

  return (
    <div
      className={compact ? "ui-panel-subtle" : "ui-card"}
      style={{
        padding: compact ? 12 : 16,
        display: "flex",
        flexDirection: "column",
        gap: 11,
        border: "1px solid var(--c-border)",
      }}
    >
      {/* Header */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 7, minWidth: 0 }}>
          <Scale size={15} style={{ color: "var(--c-primary)", flexShrink: 0 }} />
          <strong style={{ fontSize: compact ? 13 : 14.5 }}>
            {title || "智能流程推演引擎（附件 × 法定规则 × 案件现状）"}
          </strong>
          {bundle?.aiUsed && (
            <span className="dl-chip dl-chip--r4" style={{ fontSize: 10.5 }}>
              AI 要素已核验
            </span>
          )}
        </div>
        <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "4px 9px" }}
            disabled={aiLoading || loading}
            onClick={handleAiEnrich}
            title="调用 Rust 文档解析与 AI 要素核验，提取文书正文、触发日、送达方式与答复月数，最终仍由 Rust 顺延引擎计算"
          >
            <Sparkles size={12} /> {aiLoading ? "AI 读文中..." : "AI 深度读文提取"}
          </button>
          <button
            type="button"
            className="btn-ghost"
            style={{ padding: 4 }}
            disabled={loading}
            onClick={runRecommend}
            title="重新推演"
          >
            <RefreshCw size={13} className={loading ? "spin-slow" : ""} />
          </button>
          {onClose && (
            <button type="button" className="btn-ghost" style={{ padding: 4 }} onClick={onClose} title="收起">
              <X size={14} />
            </button>
          )}
        </div>
      </div>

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

      {adoptedBanner && (
        <div
          style={{
            padding: "8px 10px",
            borderRadius: 7,
            background: "var(--c-success-light)",
            color: "var(--c-success)",
            fontSize: 12,
            fontWeight: 600,
            display: "flex",
            alignItems: "center",
            gap: 6,
          }}
        >
          <Check size={14} /> {adoptedBanner}
        </div>
      )}

      {bundle?.aiSummary && (
        <div
          style={{
            padding: "8px 10px",
            borderRadius: 7,
            background: "var(--c-primary-light)",
            color: "var(--c-text)",
            fontSize: 12,
          }}
        >
          <strong>AI 要素摘要：</strong>
          {bundle.aiSummary}
        </div>
      )}

      {/* Primary Target + Playbook Selector */}
      <div style={{ display: "grid", gridTemplateColumns: compact ? "1fr" : "240px 1fr", gap: 8 }}>
        <div>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, marginBottom: 3 }}>
            <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
              归属主案件 {bundle?.matchedMatterCode ? "（已自动匹配）" : "（请指定或新建）"}
            </span>
            <button
              type="button"
              className="btn-ghost"
              style={{
                fontSize: 11,
                padding: "1px 6px",
                color: "var(--c-primary)",
                fontWeight: 600,
              }}
              onClick={() => setShowQuickCreate((v) => !v)}
            >
              <FolderPlus size={11} /> {showQuickCreate ? "收起建案" : "＋ 新建案件"}
            </button>
          </div>
          <CustomSelect
            compact
            width="100%"
            value={activeMatter}
            onChange={(val) => {
              if (val === "__CREATE_NEW_MATTER__") {
                setShowQuickCreate(true);
                return;
              }
              setMatterCodeOverride(val);
            }}
            options={[
              { value: "", label: "未匹配到案件 — 请手动选择" },
              { value: "__CREATE_NEW_MATTER__", label: "＋ 自动新建归属案件（未建档或匹配有误）" },
              ...allMatters.map((m) => ({
                value: m.matterCode,
                label: `${m.matterCode} · ${m.title.slice(0, 18)}`,
              })),
            ]}
          />
        </div>
        <div>
          <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>
            适用流程剧本（可随时切换）
          </div>
          <CustomSelect
            compact
            width="100%"
            value={bundle?.selectedPlaybook.id || playbookOverride}
            onChange={(val) => setPlaybookOverride(val)}
            options={
              bundle?.alternativePlaybooks.map((p) => ({
                value: p.id,
                label: `${p.name}（匹配度 ${p.score}）`,
              })) || []
            }
          />
        </div>
      </div>

      {showQuickCreate && (
        <InlineQuickCaseCreator
          compact
          seedText={request.rawTitle || bundle?.aiSummary || undefined}
          seedFilePaths={request.filePath ? [request.filePath] : undefined}
          defaultCreateStarterNodes={false}
          onCancel={() => setShowQuickCreate(false)}
          onCreated={(res) => {
            setLocalCreatedMatters((prev) => [res.matter, ...prev]);
            setMatterCodeOverride(res.matter.matterCode);
            setShowQuickCreate(false);
            setError("");
            if (request.dossierEntryId) {
              void api
                .dossierUpdate(request.dossierEntryId, { matterCode: res.matter.matterCode })
                .catch(() => {});
            }
            onMatterCreated?.(res.matter);
          }}
        />
      )}

      {/* Statutory Calculation Controls: Anchor Date / Service Mode / Party Scope */}
      {bundle && (
        <div
          style={{
            display: "flex",
            flexWrap: "wrap",
            gap: 10,
            padding: "8px 10px",
            borderRadius: 8,
            background: "var(--c-bg-card)",
            border: "1px solid var(--c-border-light)",
            alignItems: "center",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
            <CalendarClock size={13} style={{ color: "var(--c-primary)" }} />
            <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
              触发/发文日 ({bundle.detectedDateSource}):
            </span>
            <input
              type="date"
              className="input-token"
              style={{ padding: "3px 6px", fontSize: 12 }}
              value={activeAnchor}
              onChange={(e) => setAnchorOverride(e.target.value)}
            />
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 4, flexWrap: "wrap" }}>
            <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>送达口径:</span>
            {[
              { id: "unconfirmed", label: "待核送达" },
              { id: "electronic", label: "电子(无15日邮路)" },
              { id: "postal_15d", label: "邮寄(+15日)" },
            ].map((opt) => {
              const isAct = activeService === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  className={isAct ? "pill-btn is-active" : "pill-btn"}
                  style={{
                    fontSize: 11,
                    padding: "2px 8px",
                    borderColor:
                      isAct && opt.id === "unconfirmed" && bundle.requiresServiceGate
                        ? "var(--c-warning)"
                        : undefined,
                  }}
                  onClick={() => setServiceModeOverride(opt.id)}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
            <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>当事人:</span>
            {[
              { id: "domestic", label: "境内(15/10日)" },
              { id: "foreign_no_domicile", label: "涉外无住所(30日)" },
            ].map((opt) => (
              <button
                key={opt.id}
                type="button"
                className={activePartyScope === opt.id ? "pill-btn is-active" : "pill-btn"}
                style={{ fontSize: 11, padding: "2px 8px" }}
                onClick={() => setPartyScopeOverride(opt.id)}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Parallel Siblings */}
      {bundle && bundle.siblingMatters.length > 0 && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            flexWrap: "wrap",
            fontSize: 11.5,
            padding: "6px 10px",
            borderRadius: 7,
            background: "var(--c-bg-page)",
          }}
        >
          <span style={{ display: "inline-flex", alignItems: "center", gap: 4, fontWeight: 600 }}>
            <Layers size={12} style={{ color: "var(--c-primary)" }} /> 同步推演至关联姊妹案：
          </span>
          {bundle.siblingMatters.map((sib) => {
            const on = selectedSiblings.includes(sib.matterCode);
            return (
              <label
                key={sib.matterCode}
                style={{ display: "inline-flex", alignItems: "center", gap: 4, cursor: "pointer" }}
                title={`${sib.title} — ${sib.reason}`}
              >
                <input
                  type="checkbox"
                  checked={on}
                  onChange={(e) => {
                    if (e.target.checked) {
                      setSelectedSiblings((prev) =>
                        prev.includes(sib.matterCode) ? prev : [...prev, sib.matterCode]
                      );
                    } else {
                      setSelectedSiblings((prev) => prev.filter((x) => x !== sib.matterCode));
                    }
                  }}
                />
                <span className="font-mono-code" style={{ fontWeight: 600 }}>{sib.matterCode}</span>
                <span style={{ color: "var(--c-text-secondary)" }}>({sib.reason})</span>
              </label>
            );
          })}
        </div>
      )}

      {/* Coordination Warnings & Service Gate */}
      {bundle && bundle.coordinationWarnings.length > 0 && (
        <div style={{ display: "flex", flexDirection: "column", gap: 5 }}>
          {bundle.coordinationWarnings.map((w, idx) => {
            const isGate = w.includes("送达日闸门");
            return (
              <div
                key={idx}
                style={{
                  padding: "7px 10px",
                  borderRadius: 7,
                  fontSize: 11.5,
                  lineHeight: 1.5,
                  display: "flex",
                  alignItems: "flex-start",
                  gap: 6,
                  background: isGate ? "var(--c-warning-light)" : "var(--c-bg-page)",
                  border: `1px solid ${isGate ? "var(--c-warning)" : "var(--c-border-light)"}`,
                  color: isGate ? "var(--c-warning)" : "var(--c-text-regular)",
                }}
              >
                {isGate ? (
                  <ShieldAlert size={14} style={{ flexShrink: 0, marginTop: 2 }} />
                ) : (
                  <AlertTriangle size={13} style={{ flexShrink: 0, marginTop: 2, color: "var(--c-primary)" }} />
                )}
                <span>{w}</span>
              </div>
            );
          })}
        </div>
      )}

      {/* Extracted Head Text Preview */}
      {bundle && bundle.extractedTextSnippet && (
        <div>
          <button
            type="button"
            className="btn-ghost"
            style={{ fontSize: 11.5, padding: "2px 4px", color: "var(--c-text-secondary)" }}
            onClick={() => setShowSnippet((v) => !v)}
          >
            {showSnippet ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
            <FileText size={12} /> 查看自动抽取的文书首部文本 ({bundle.extractedTextSnippet.length} 字)
          </button>
          {showSnippet && (
            <pre
              className="font-mono-code"
              style={{
                margin: "6px 0 0",
                padding: 8,
                maxHeight: 130,
                overflowY: "auto",
                fontSize: 11,
                whiteSpace: "pre-wrap",
                background: "var(--c-bg-page)",
                borderRadius: 7,
                border: "1px solid var(--c-border-light)",
              }}
            >
              {bundle.extractedTextSnippet}
            </pre>
          )}
        </div>
      )}

      {/* Recommended Nodes Checklist */}
      {loading && rows.length === 0 ? (
        <div style={{ padding: 16, fontSize: 12, color: "var(--c-text-secondary)" }}>
          正在读取文书并结合案件状态推演排期...
        </div>
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
          {rows.map((row, idx) => (
            <div
              key={`${row.stepKey}-${idx}`}
              style={{
                padding: "9px 10px",
                borderRadius: 8,
                background: row.checked ? "var(--c-bg-card)" : "var(--c-bg-page)",
                border: row.checked
                  ? "1px solid var(--c-border)"
                  : "1px dashed var(--c-border-light)",
                opacity: row.alreadyExists && !row.checked ? 0.72 : 1,
                display: "flex",
                flexDirection: "column",
                gap: 6,
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <input
                  type="checkbox"
                  checked={row.checked}
                  onChange={(e) => {
                    const next = e.target.checked;
                    setRows((prev) =>
                      prev.map((r, i) => (i === idx ? { ...r, checked: next } : r))
                    );
                  }}
                />
                <span className={row.nodeKind === "法定期限" ? "dl-chip dl-chip--r1" : "dl-chip"}>
                  {row.nodeKind}
                </span>
                <span
                  className={
                    row.reviewStatus.includes("⚠️")
                      ? "dl-chip dl-chip--review"
                      : "dl-chip dl-chip--r4"
                  }
                  style={{ fontSize: 10.5 }}
                >
                  {row.dateCertainty} · {row.reviewStatus}
                </span>
                {row.postalGraceApplied > 0 && (
                  <span className="dl-chip" style={{ fontSize: 10.5 }}>
                    +{row.postalGraceApplied}日邮路
                  </span>
                )}
                {row.foreignExtensionApplied && (
                  <span className="dl-chip dl-chip--r3" style={{ fontSize: 10.5 }}>
                    涉外30日
                  </span>
                )}
                {row.alreadyExists && (
                  <span
                    className="dl-chip"
                    style={{
                      fontSize: 10.5,
                      background: "var(--c-success-light)",
                      color: "var(--c-success)",
                    }}
                    title={row.existingNodeTitle || undefined}
                  >
                    已存在 {row.existingNodeCode}
                    {row.existingDueDate ? ` (${row.existingDueDate})` : ""}
                  </span>
                )}
                <div style={{ marginLeft: "auto", display: "flex", gap: 5, alignItems: "center" }}>
                  <input
                    type="date"
                    className="input-token font-mono-code"
                    style={{ padding: "2px 6px", fontSize: 11.5 }}
                    value={row.editedDueDate}
                    onChange={(e) => {
                      const val = e.target.value;
                      setRows((prev) =>
                        prev.map((r, i) => (i === idx ? { ...r, editedDueDate: val } : r))
                      );
                    }}
                  />
                  <input
                    type="text"
                    className="input-token font-mono-code"
                    style={{ width: 68, padding: "2px 6px", fontSize: 11.5 }}
                    value={row.editedDueTime}
                    placeholder="时刻 09:00"
                    title="可选开庭/会议时刻（如 09:30）"
                    onChange={(e) => {
                      const val = e.target.value;
                      setRows((prev) =>
                        prev.map((r, i) => (i === idx ? { ...r, editedDueTime: val } : r))
                      );
                    }}
                  />
                </div>
              </div>

              <input
                className="input-token"
                style={{ width: "100%", padding: "4px 8px", fontSize: 12.5, fontWeight: 600 }}
                value={row.editedTitle}
                onChange={(e) => {
                  const val = e.target.value;
                  setRows((prev) =>
                    prev.map((r, i) => (i === idx ? { ...r, editedTitle: val } : r))
                  );
                }}
              />

              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: 6 }}>
                <span>依据：{row.sourceBasis}</span>
                {row.internalDraftStart && (
                  <span className="font-mono-code" style={{ color: "var(--c-primary)" }}>
                    倒排：起草 {row.internalDraftStart.slice(5)} → 内审 {row.internalReviewDate.slice(5)} → 发客户 {row.sendClientDate.slice(5)}
                  </span>
                )}
              </div>
              {row.warning && (
                <div style={{ fontSize: 11, color: "var(--c-warning)" }}>⚠ {row.warning}</div>
              )}
            </div>
          ))}
        </div>
      )}

      {/* Adoption Footer */}
      {bundle && (
        <div
          style={{
            display: "flex",
            flexDirection: "column",
            gap: 8,
            paddingTop: 6,
            borderTop: "1px solid var(--c-border-light)",
          }}
        >
          <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
            <label style={{ display: "inline-flex", alignItems: "center", gap: 5, fontSize: 11.5, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={logEvent}
                onChange={(e) => setLogEvent(e.target.checked)}
              />
              同步记入过程日志
            </label>
            <input
              className="input-token"
              style={{ flex: 1, minWidth: 160, padding: "4px 8px", fontSize: 12 }}
              value={stagePatch}
              onChange={(e) => setStagePatch(e.target.value)}
              placeholder="可选：同步更新案件阶段一句话总结..."
            />
            <button
              type="button"
              className="btn-primary"
              disabled={adopting || checkedCount === 0}
              onClick={handleAdopt}
            >
              <Check size={14} />{" "}
              {adopting
                ? "写入中..."
                : `一键采纳选中节点 (${checkedCount}${selectedSiblings.length > 0 ? ` × ${1 + selectedSiblings.length} 案` : ""})`}
            </button>
          </div>
          {bundle.selectedPlaybook.legalBasis && (
            <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
              规则依据：{bundle.selectedPlaybook.legalBasis}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
