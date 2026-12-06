import React, { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Calculator,
  CheckCircle2,
  Copy,
  ListChecks,
  Play,
  Plus,
  RotateCcw,
  Save,
  Trash2,
  X,
} from "lucide-react";
import { api, localTodayYmd } from "../lib/ipc";
import { useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { formatShortCaseName } from "../lib/nodeSemantics";
import type {
  DeadlineResult,
  Matter,
  StatutoryRuleMeta,
  WorkflowPreviewResult,
  WorkflowStepSpec,
  WorkflowTemplate,
} from "../lib/types";
import { CustomSelect } from "./ui/Primitives";

interface Props {
  open: boolean;
  initialTab?: "apply" | "editor" | "calculator";
  matters: Matter[];
  defaultMatterCode?: string;
  defaultTemplateCode?: string;
  defaultAnchorDate?: string;
  onClose: () => void;
  onMutated: () => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

const CATEGORIES = ["专利无效", "民事诉讼", "行政诉讼", "商务与签约", "通用程序"];
const DATE_MODES = [
  { value: "offset_workdays", label: "起算日+N工作日" },
  { value: "offset_days", label: "起算日+N自然日" },
  { value: "statutory_rule", label: "中国法定期限规则" },
  { value: "before_step_workdays", label: "参照另一步倒排工作日" },
  { value: "waiting_notice", label: "待通知/待排期窗口" },
];
const KIND_OPTS = ["WBS工作项", "法定期限", "开庭/口审", "待客户决策", "内部任务"];
const CERT_OPTS = ["内部目标", "预计窗口", "客户约定", "正式日期", "期限待核", "待通知"];
const STATUS_OPTS = ["未开始", "进行中", "待客户确认", "待核验", "待通知"];

function makeBlankStep(index: number): WorkflowStepSpec {
  return {
    key: `s${index}`,
    title: "",
    dateMode: "offset_workdays",
    offsetValue: 3,
    durationWorkdays: 2,
    refStepKey: "",
    deadlineRuleId: "patent_invalid_response_1m",
    nodeKind: "WBS工作项",
    dateCertainty: "内部目标",
    defaultStatus: "未开始",
    nextAction: "",
  };
}

function parseStepsJson(raw: string): WorkflowStepSpec[] {
  try {
    const arr = JSON.parse(raw) as Array<Record<string, unknown>>;
    return arr.map((s, idx) => ({
      key: String(s.key || `s${idx + 1}`),
      title: String(s.title || ""),
      dateMode: String(s.dateMode ?? s.date_mode ?? "offset_workdays"),
      offsetValue: (s.offsetValue ?? s.offset_value ?? 0) as number,
      durationWorkdays: (s.durationWorkdays ?? s.duration_workdays ?? 1) as number,
      refStepKey: String(s.refStepKey ?? s.ref_step_key ?? ""),
      deadlineRuleId: String(s.deadlineRuleId ?? s.deadline_rule_id ?? "patent_invalid_response_1m"),
      nodeKind: String(s.nodeKind ?? s.node_kind ?? "WBS工作项"),
      dateCertainty: String(s.dateCertainty ?? s.date_certainty ?? "内部目标"),
      defaultStatus: String(s.defaultStatus ?? s.default_status ?? "未开始"),
      nextAction: String(s.nextAction ?? s.next_action ?? ""),
    }));
  } catch {
    return [makeBlankStep(1)];
  }
}

export const WorkflowStudioModal: React.FC<Props> = ({
  open,
  initialTab = "apply",
  matters,
  defaultMatterCode,
  defaultTemplateCode,
  defaultAnchorDate,
  onClose,
  onMutated,
  onTriggerSeal,
}) => {
  const { shouldRender, state } = useAnimatedPresence(open, 170);
  useOverlayEscape(open, onClose);

  const [tab, setTab] = useState<"apply" | "editor" | "calculator">(initialTab);
  const [workflows, setWorkflows] = useState<WorkflowTemplate[]>([]);
  const [rules, setRules] = useState<StatutoryRuleMeta[]>([]);
  const [error, setError] = useState("");

  // Tab 1: Apply & Live Preview
  const [selectedCode, setSelectedCode] = useState("");
  const [targetMatter, setTargetMatter] = useState(defaultMatterCode || matters[0]?.matterCode || "");
  const [anchorDate, setAnchorDate] = useState(localTodayYmd());
  const [preview, setPreview] = useState<WorkflowPreviewResult | null>(null);
  const [selectedStepKeys, setSelectedStepKeys] = useState<Record<string, boolean>>({});
  const [applying, setApplying] = useState(false);

  // Tab 2: Template Studio Editor
  const [editingId, setEditingId] = useState<number | null>(null);
  const [tplName, setTplName] = useState("");
  const [tplCat, setTplCat] = useState("通用程序");
  const [tplAnchorLabel, setTplAnchorLabel] = useState("程序起算日");
  const [tplParentTitle, setTplParentTitle] = useState("");
  const [tplDesc, setTplDesc] = useState("");
  const [tplSteps, setTplSteps] = useState<WorkflowStepSpec[]>([makeBlankStep(1)]);
  const [savingTpl, setSavingTpl] = useState(false);

  // Tab 3: Standalone Statutory Deadline Calculator
  const [calcRuleId, setCalcRuleId] = useState("patent_invalid_response_1m");
  const [calcBaseDate, setCalcBaseDate] = useState(localTodayYmd());
  const [calcCustomAmt, setCalcCustomAmt] = useState(30);
  const [calcRes, setCalcRes] = useState<DeadlineResult | null>(null);
  const [calcMatter, setCalcMatter] = useState(defaultMatterCode || matters[0]?.matterCode || "");
  const [calcTitle, setCalcTitle] = useState("");
  const [savingCalc, setSavingCalc] = useState(false);

  const refreshData = async () => {
    try {
      const [wfs, rls] = await Promise.all([api.listWorkflows(), api.listDeadlineRules()]);
      setWorkflows(wfs);
      setRules(rls);
      if (wfs[0] && !selectedCode) setSelectedCode(wfs[0].code);
    } catch (e) {
      setError(String(e));
    }
  };

  useEffect(() => {
    if (!open) return;
    setTab(initialTab);
    setError("");
    if (defaultTemplateCode) {
      setSelectedCode(defaultTemplateCode);
    }
    if (defaultAnchorDate) {
      setAnchorDate(defaultAnchorDate);
      setCalcBaseDate(defaultAnchorDate);
    }
    if (defaultMatterCode) {
      setTargetMatter(defaultMatterCode);
      setCalcMatter(defaultMatterCode);
    } else if (!targetMatter && matters[0]) {
      setTargetMatter(matters[0].matterCode);
      setCalcMatter(matters[0].matterCode);
    }
    void refreshData();
  }, [open, initialTab, defaultMatterCode, defaultTemplateCode, defaultAnchorDate]);

  useEffect(() => {
    if (!open || tab !== "apply" || !selectedCode || !anchorDate) return;
    let active = true;
    api
      .previewWorkflow(selectedCode, anchorDate)
      .then((res) => {
        if (!active) return;
        setPreview(res);
        const sel: Record<string, boolean> = {};
        for (const s of res.steps) sel[s.key] = true;
        setSelectedStepKeys(sel);
        setError("");
      })
      .catch((e) => {
        if (active) setError(String(e));
      });
    return () => {
      active = false;
    };
  }, [open, tab, selectedCode, anchorDate]);

  useEffect(() => {
    if (!open || tab !== "calculator" || !calcRuleId || !calcBaseDate) return;
    let active = true;
    api
      .calculateDeadline(
        calcRuleId,
        calcBaseDate,
        calcRuleId === "custom_days" || calcRuleId === "cnipa_oa_custom_months" ? calcCustomAmt : undefined
      )
      .then((res) => {
        if (active) setCalcRes(res);
      })
      .catch((e) => {
        if (active) setError(String(e));
      });
    return () => {
      active = false;
    };
  }, [open, tab, calcRuleId, calcBaseDate, calcCustomAmt]);

  const loadTemplateIntoEditor = (tpl: WorkflowTemplate | null, duplicate = false) => {
    if (!tpl) {
      setEditingId(null);
      setTplName("");
      setTplCat("通用程序");
      setTplAnchorLabel("程序起算日");
      setTplParentTitle("");
      setTplDesc("");
      setTplSteps([makeBlankStep(1), { ...makeBlankStep(2), key: "s2", offsetValue: 5 }]);
      return;
    }
    setEditingId(duplicate ? null : tpl.id);
    setTplName(duplicate ? `${tpl.name}（副本）` : tpl.name);
    setTplCat(tpl.category || "通用程序");
    setTplAnchorLabel(tpl.anchorLabel || "程序起算日");
    setTplParentTitle(tpl.defaultParentTitle || tpl.name);
    setTplDesc(tpl.description || "");
    setTplSteps(parseStepsJson(tpl.stepsJson));
  };

  useEffect(() => {
    if (tab === "editor" && workflows.length > 0 && !tplName && editingId === null) {
      loadTemplateIntoEditor(workflows[0], false);
    }
  }, [tab, workflows.length]);

  const selectedKeysList = useMemo(
    () => (preview?.steps ?? []).filter((s) => selectedStepKeys[s.key] !== false).map((s) => s.key),
    [preview, selectedStepKeys]
  );

  if (!shouldRender) return null;

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      onClick={onClose}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 108,
        background: "var(--c-overlay)",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        padding: 20,
      }}
    >
      <div
        className="ui-card casy-dialog"
        data-state={state}
        onClick={(e) => e.stopPropagation()}
        style={{
          width: "min(980px, 95vw)",
          maxHeight: "90vh",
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
            flexWrap: "wrap",
            gap: 10,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <ListChecks size={17} style={{ color: "var(--c-primary)" }} />
            <strong style={{ fontSize: 14.5 }}>程序模板工作坊 · 期限推演台</strong>
          </div>

          <div className="seg-tabs" style={{ padding: 2 }}>
            {(
              [
                { id: "apply", label: "套用并预览推演" },
                { id: "editor", label: "自定义模板编排" },
                { id: "calculator", label: "法定期限精算器" },
              ] as const
            ).map((t) => (
              <button
                key={t.id}
                type="button"
                className={`seg-tab ${tab === t.id ? "is-active" : ""}`}
                style={{ fontSize: 12, padding: "4px 10px" }}
                onClick={() => setTab(t.id)}
              >
                {t.label}
              </button>
            ))}
          </div>

          <button type="button" className="btn-ghost" onClick={onClose} aria-label="关闭">
            <X size={15} />
          </button>
        </div>

        {error && (
          <div style={{ margin: "10px 18px 0", padding: "7px 12px", borderRadius: 8, background: "var(--c-danger-light)", color: "var(--c-danger)", fontSize: 12 }}>
            {error}
          </div>
        )}

        {/* Body */}
        <div style={{ flex: 1, overflowY: "auto", padding: 18 }}>
          {/* TAB 1: APPLY & LIVE PREVIEW */}
          {tab === "apply" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
              <div className="ui-panel-subtle" style={{ padding: 12, display: "grid", gridTemplateColumns: "1.2fr 1.2fr 180px auto", gap: 10, alignItems: "end" }}>
                <div>
                  <div style={{ fontSize: 11.5, fontWeight: 600, marginBottom: 4 }}>1. 选择程序模板</div>
                  <CustomSelect
                    width="100%"
                    value={selectedCode}
                    onChange={setSelectedCode}
                    options={workflows.map((w) => ({
                      value: w.code,
                      label: w.name,
                      sublabel: w.category,
                    }))}
                  />
                </div>
                <div>
                  <div style={{ fontSize: 11.5, fontWeight: 600, marginBottom: 4 }}>2. 写入目标案件</div>
                  <CustomSelect
                    width="100%"
                    value={targetMatter}
                    onChange={setTargetMatter}
                    options={matters.map((m) => ({
                      value: m.matterCode,
                      label: formatShortCaseName(m),
                      sublabel: m.matterCode,
                    }))}
                  />
                </div>
                <div>
                  <div style={{ fontSize: 11.5, fontWeight: 600, marginBottom: 4 }}>3. 锚点起算日</div>
                  <input
                    type="date"
                    className="input-token font-mono-code"
                    style={{ width: "100%", fontSize: 12 }}
                    value={anchorDate}
                    onChange={(e) => setAnchorDate(e.target.value)}
                  />
                </div>
                <button
                  type="button"
                  className="btn-primary"
                  disabled={applying || !targetMatter || !selectedCode || selectedKeysList.length === 0}
                  onClick={async () => {
                    setApplying(true);
                    setError("");
                    try {
                      const created = await api.applyWorkflowSelected(
                        selectedCode,
                        targetMatter,
                        anchorDate,
                        selectedKeysList
                      );
                      onMutated();
                      onTriggerSeal(
                        `程序工作包已生成（${created.length} 个节点）`,
                        `${targetMatter} · ${preview?.parentTitle || selectedCode}`,
                        "gold"
                      );
                      onClose();
                    } catch (e) {
                      setError(String(e));
                    } finally {
                      setApplying(false);
                    }
                  }}
                >
                  <Play size={13} />
                  {applying ? "写入中…" : `确认生成 (${selectedKeysList.length} 步)`}
                </button>
              </div>

              {preview && (
                <div className="ui-card" style={{ overflow: "hidden" }}>
                  <div style={{ padding: "10px 14px", borderBottom: "1px solid var(--c-border-light)", display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, background: "var(--c-bg-subtle)" }}>
                    <span style={{ fontSize: 12.5, fontWeight: 700 }}>
                      L1 阶段父工作包：{preview.parentTitle}
                    </span>
                    {preview.hasUnverifiedYear && (
                      <span className="dl-chip dl-chip--review">
                        <AlertTriangle size={11} /> 含 2027+ 年份节点，已自动标 [待核对]
                      </span>
                    )}
                  </div>
                  <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 12 }}>
                    <thead>
                      <tr style={{ borderBottom: "1px solid var(--c-border)", textAlign: "left", background: "var(--c-bg-page)" }}>
                        <th style={{ padding: "8px 10px", width: 28 }}>选</th>
                        <th style={{ padding: "8px 8px" }}>L2 子步骤标题</th>
                        <th style={{ padding: "8px 8px" }}>性质 / 确定性</th>
                        <th style={{ padding: "8px 8px" }}>开始 → 截止</th>
                        <th style={{ padding: "8px 10px" }}>顺延与推算依据</th>
                      </tr>
                    </thead>
                    <tbody>
                      {preview.steps.map((s) => (
                        <tr key={s.key} style={{ borderBottom: "1px solid var(--c-border-light)" }}>
                          <td style={{ padding: "8px 10px" }}>
                            <input
                              type="checkbox"
                              checked={selectedStepKeys[s.key] !== false}
                              onChange={(e) => setSelectedStepKeys((p) => ({ ...p, [s.key]: e.target.checked }))}
                            />
                          </td>
                          <td style={{ padding: "8px 8px", fontWeight: 600 }}>{s.title}</td>
                          <td style={{ padding: "8px 8px", whiteSpace: "nowrap" }}>
                            <span className="dl-chip">{s.nodeKind}</span>{" "}
                            <span className="dl-chip">{s.dateCertainty}</span>
                          </td>
                          <td className="font-mono-code" style={{ padding: "8px 8px", whiteSpace: "nowrap" }}>
                            {s.dueDate ? `${s.startDate || s.dueDate} → ${s.dueDate}` : "待官方通知"}
                          </td>
                          <td style={{ padding: "8px 10px", color: s.holidayVerified ? "var(--c-text-secondary)" : "var(--c-warning)" }}>
                            {s.derivationNote}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}

          {/* TAB 2: WORKFLOW STUDIO EDITOR */}
          {tab === "editor" && (
            <div style={{ display: "grid", gridTemplateColumns: "240px minmax(0, 1fr)", gap: 14, alignItems: "start" }}>
              {/* Template List */}
              <div className="ui-card" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 6 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={{ fontSize: 12, fontWeight: 700 }}>模板库 ({workflows.length})</span>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11, padding: "2px 6px" }}
                    onClick={() => loadTemplateIntoEditor(null, false)}
                  >
                    <Plus size={12} /> 新建
                  </button>
                </div>
                {workflows.map((w) => (
                  <div
                    key={w.id}
                    className="ui-hairline-row"
                    style={{
                      padding: "7px 8px",
                      borderRadius: 7,
                      background: editingId === w.id ? "var(--c-bg-selected)" : undefined,
                      cursor: "pointer",
                    }}
                    onClick={() => loadTemplateIntoEditor(w, false)}
                  >
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontSize: 12, fontWeight: 600, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {w.name}
                      </div>
                      <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>{w.category}</div>
                    </div>
                    <div style={{ display: "flex", gap: 2 }}>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: 3 }}
                        title="复制为新模板"
                        onClick={(ev) => {
                          ev.stopPropagation();
                          loadTemplateIntoEditor(w, true);
                        }}
                      >
                        <Copy size={11} />
                      </button>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: 3, color: "var(--c-danger)" }}
                        title="删除"
                        onClick={async (ev) => {
                          ev.stopPropagation();
                          try {
                            await api.deleteWorkflowTemplate(w.id);
                            await refreshData();
                            onTriggerSeal("模板已删除", w.name, "oxblood");
                          } catch (e) {
                            setError(String(e));
                            onTriggerSeal("删除模板失败", String(e), "oxblood");
                          }
                        }}
                      >
                        <Trash2 size={11} />
                      </button>
                    </div>
                  </div>
                ))}
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5, marginTop: 4 }}
                  onClick={async () => {
                    try {
                      await api.resetBuiltinWorkflows();
                      await refreshData();
                      onTriggerSeal("内置标准程序已恢复默认", undefined, "gold");
                    } catch (e) {
                      setError(String(e));
                      onTriggerSeal("恢复默认模板失败", String(e), "oxblood");
                    }
                  }}
                >
                  <RotateCcw size={12} /> 恢复内置默认模板
                </button>
              </div>

              {/* Editor Form */}
              <div className="ui-card" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 12 }}>
                <div style={{ display: "grid", gridTemplateColumns: "1.4fr 140px 1fr", gap: 8 }}>
                  <div>
                    <div style={{ fontSize: 11, fontWeight: 600, marginBottom: 3 }}>模板名称 *</div>
                    <input className="input-token" style={{ width: "100%", fontSize: 12 }} value={tplName} onChange={(e) => setTplName(e.target.value)} placeholder="如：专利侵权二审应诉包" />
                  </div>
                  <div>
                    <div style={{ fontSize: 11, fontWeight: 600, marginBottom: 3 }}>分类</div>
                    <CustomSelect compact width="100%" value={tplCat} onChange={setTplCat} options={CATEGORIES.map((c) => ({ value: c, label: c }))} />
                  </div>
                  <div>
                    <div style={{ fontSize: 11, fontWeight: 600, marginBottom: 3 }}>锚点标签</div>
                    <input className="input-token" style={{ width: "100%", fontSize: 12 }} value={tplAnchorLabel} onChange={(e) => setTplAnchorLabel(e.target.value)} />
                  </div>
                </div>

                <div style={{ display: "grid", gridTemplateColumns: "1fr 1.2fr", gap: 8 }}>
                  <div>
                    <div style={{ fontSize: 11, fontWeight: 600, marginBottom: 3 }}>默认 L1 工作包名称</div>
                    <input className="input-token" style={{ width: "100%", fontSize: 12 }} value={tplParentTitle} onChange={(e) => setTplParentTitle(e.target.value)} />
                  </div>
                  <div>
                    <div style={{ fontSize: 11, fontWeight: 600, marginBottom: 3 }}>模板说明</div>
                    <input className="input-token" style={{ width: "100%", fontSize: 12 }} value={tplDesc} onChange={(e) => setTplDesc(e.target.value)} />
                  </div>
                </div>

                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <strong style={{ fontSize: 12.5 }}>步骤流水与计算规则 ({tplSteps.length})</strong>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5 }}
                    onClick={() => setTplSteps((p) => [...p, makeBlankStep(p.length + 1)])}
                  >
                    <Plus size={12} /> 添加步骤
                  </button>
                </div>

                <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                  {tplSteps.map((st, idx) => (
                    <div key={idx} className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 7 }}>
                      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                        <input
                          className="input-token font-mono-code"
                          style={{ width: 92, fontSize: 11.5, padding: "4px 6px" }}
                          value={st.key}
                          onChange={(e) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, key: e.target.value } : x)))}
                          placeholder="步骤key"
                        />
                        <input
                          className="input-token"
                          style={{ flex: 1, fontSize: 12, padding: "4px 8px" }}
                          value={st.title}
                          onChange={(e) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, title: e.target.value } : x)))}
                          placeholder="步骤标题 *"
                        />
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 3 }}
                          onClick={() => {
                            if (idx === 0) return;
                            setTplSteps((p) => {
                              const cp = [...p];
                              const [item] = cp.splice(idx, 1);
                              cp.splice(idx - 1, 0, item);
                              return cp;
                            });
                          }}
                        >
                          <ArrowUp size={12} />
                        </button>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 3 }}
                          onClick={() => {
                            if (idx >= tplSteps.length - 1) return;
                            setTplSteps((p) => {
                              const cp = [...p];
                              const [item] = cp.splice(idx, 1);
                              cp.splice(idx + 1, 0, item);
                              return cp;
                            });
                          }}
                        >
                          <ArrowDown size={12} />
                        </button>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 3, color: "var(--c-danger)" }}
                          onClick={() => {
                            if (tplSteps.length <= 1) return;
                            setTplSteps((p) => p.filter((_, i) => i !== idx));
                          }}
                        >
                          <Trash2 size={12} />
                        </button>
                      </div>

                      <div style={{ display: "grid", gridTemplateColumns: "155px 1fr 120px 115px 115px", gap: 6, alignItems: "center" }}>
                        <CustomSelect
                          compact
                          width="100%"
                          value={st.dateMode}
                          onChange={(val) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, dateMode: val } : x)))}
                          options={DATE_MODES}
                        />
                        {st.dateMode === "statutory_rule" ? (
                          <CustomSelect
                            compact
                            width="100%"
                            value={st.deadlineRuleId || rules[0]?.id || ""}
                            onChange={(val) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, deadlineRuleId: val } : x)))}
                            options={rules.map((r) => ({ value: r.id, label: r.label }))}
                          />
                        ) : st.dateMode === "before_step_workdays" ? (
                          <div style={{ display: "flex", gap: 4 }}>
                            <input
                              className="input-token font-mono-code"
                              style={{ flex: 1, fontSize: 11.5, padding: "4px 6px" }}
                              value={st.refStepKey || ""}
                              onChange={(e) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, refStepKey: e.target.value } : x)))}
                              placeholder="目标key"
                            />
                            <input
                              type="number"
                              className="input-token font-mono-code"
                              style={{ width: 64, fontSize: 11.5, padding: "4px 6px" }}
                              value={st.offsetValue ?? 3}
                              onChange={(e) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, offsetValue: Number(e.target.value) } : x)))}
                            />
                          </div>
                        ) : st.dateMode === "waiting_notice" ? (
                          <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>等待通知无定日</span>
                        ) : (
                          <input
                            type="number"
                            className="input-token font-mono-code"
                            style={{ width: "100%", fontSize: 11.5, padding: "4px 6px" }}
                            value={st.offsetValue ?? 0}
                            onChange={(e) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, offsetValue: Number(e.target.value) } : x)))}
                            placeholder="偏移天数"
                          />
                        )}
                        <CustomSelect
                          compact
                          width="100%"
                          value={st.nodeKind || "WBS工作项"}
                          onChange={(val) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, nodeKind: val } : x)))}
                          options={KIND_OPTS.map((k) => ({ value: k, label: k }))}
                        />
                        <CustomSelect
                          compact
                          width="100%"
                          value={st.dateCertainty || "内部目标"}
                          onChange={(val) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, dateCertainty: val } : x)))}
                          options={CERT_OPTS.map((c) => ({ value: c, label: c }))}
                        />
                        <CustomSelect
                          compact
                          width="100%"
                          value={st.defaultStatus || "未开始"}
                          onChange={(val) => setTplSteps((p) => p.map((x, i) => (i === idx ? { ...x, defaultStatus: val } : x)))}
                          options={STATUS_OPTS.map((s) => ({ value: s, label: s }))}
                        />
                      </div>
                    </div>
                  ))}
                </div>

                <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={savingTpl}
                    onClick={async () => {
                      setSavingTpl(true);
                      setError("");
                      try {
                        const saved = await api.upsertWorkflowTemplate({
                          id: editingId,
                          name: tplName,
                          category: tplCat,
                          anchorLabel: tplAnchorLabel,
                          defaultParentTitle: tplParentTitle,
                          description: tplDesc,
                          steps: tplSteps,
                        });
                        setEditingId(saved.id);
                        setSelectedCode(saved.code);
                        await refreshData();
                        onTriggerSeal("程序模板已保存", saved.name, "gold");
                      } catch (e) {
                        setError(String(e));
                      } finally {
                        setSavingTpl(false);
                      }
                    }}
                  >
                    <Save size={13} /> {editingId ? "更新模板" : "保存新模板"}
                  </button>
                </div>
              </div>
            </div>
          )}

          {/* TAB 3: STATUTORY DEADLINE CALCULATOR */}
          {tab === "calculator" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
              <div className="ui-panel-subtle" style={{ padding: 14, display: "grid", gridTemplateColumns: "1.4fr 170px 110px", gap: 10, alignItems: "end" }}>
                <div>
                  <div style={{ fontSize: 11.5, fontWeight: 600, marginBottom: 4 }}>法定程序规则 ({rules.length})</div>
                  <CustomSelect
                    width="100%"
                    value={calcRuleId}
                    onChange={setCalcRuleId}
                    options={rules.map((r) => ({ value: r.id, label: r.label, sublabel: r.id }))}
                  />
                </div>
                <div>
                  <div style={{ fontSize: 11.5, fontWeight: 600, marginBottom: 4 }}>文书签收 / 发文基准日</div>
                  <input
                    type="date"
                    className="input-token font-mono-code"
                    style={{ width: "100%", fontSize: 12 }}
                    value={calcBaseDate}
                    onChange={(e) => setCalcBaseDate(e.target.value)}
                  />
                </div>
                <div>
                  <div style={{ fontSize: 11.5, fontWeight: 600, marginBottom: 4 }}>自定义天/月数</div>
                  <input
                    type="number"
                    className="input-token font-mono-code"
                    style={{ width: "100%", fontSize: 12 }}
                    value={calcCustomAmt}
                    disabled={calcRuleId !== "custom_days" && calcRuleId !== "cnipa_oa_custom_months"}
                    onChange={(e) => setCalcCustomAmt(Number(e.target.value))}
                  />
                </div>
              </div>

              {calcRes && (
                <div className="ui-card" style={{ padding: 16, display: "flex", flexDirection: "column", gap: 12 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
                    <div>
                      <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>精算届满截止日（含国务院节假日顺延与邮路宽限）</div>
                      <div className="font-mono-code" style={{ fontSize: 24, fontWeight: 700, color: "var(--c-danger)", marginTop: 2 }}>
                        {calcRes.finalDueDate}
                      </div>
                    </div>
                    <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                      {calcRes.holidayVerified ? (
                        <span className="dl-chip dl-chip--r4"><CheckCircle2 size={11} /> 节假日日历已核验</span>
                      ) : (
                        <span className="dl-chip dl-chip--review"><AlertTriangle size={11} /> [待核对] 超出已知日历年份</span>
                      )}
                      {(calcRes.postalGraceDays ?? 0) > 0 && (
                        <span className="dl-chip">含邮路宽限 +{calcRes.postalGraceDays}日（起算日 {calcRes.effectiveBaseDate}）</span>
                      )}
                    </div>
                  </div>

                  <div style={{ fontSize: 12, color: "var(--c-text-regular)", lineHeight: 1.5 }}>
                    <strong>法律依据：</strong>{calcRes.basis}
                  </div>
                  {calcRes.extendedReasons.length > 0 && (
                    <div style={{ fontSize: 12, color: "var(--c-primary)" }}>
                      <strong>顺延链条：</strong>原始届满 {calcRes.rawDueDate} 遇 {calcRes.extendedReasons.join(" → ")} 顺延至 {calcRes.finalDueDate}
                    </div>
                  )}
                  {calcRes.warning && (
                    <div style={{ padding: "8px 10px", borderRadius: 7, background: "var(--c-warning-light)", color: "var(--c-warning)", fontSize: 12 }}>
                      {calcRes.warning}
                    </div>
                  )}

                  <div className="ui-panel-subtle" style={{ padding: 10, display: "grid", gridTemplateColumns: "repeat(3, minmax(0, 1fr))", gap: 10, fontSize: 12 }}>
                    <div>
                      <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>建议起草启动 (-10工作日)</div>
                      <div className="font-mono-code" style={{ fontWeight: 700 }}>{calcRes.internalDraftStart}</div>
                    </div>
                    <div>
                      <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>合伙人复核 (-5工作日)</div>
                      <div className="font-mono-code" style={{ fontWeight: 700 }}>{calcRes.internalReviewDate}</div>
                    </div>
                    <div>
                      <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>客户定稿 (-3工作日)</div>
                      <div className="font-mono-code" style={{ fontWeight: 700 }}>{calcRes.sendClientDate}</div>
                    </div>
                  </div>

                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1.2fr auto", gap: 8, alignItems: "center", paddingTop: 6, borderTop: "1px solid var(--c-border-light)" }}>
                    <CustomSelect
                      width="100%"
                      value={calcMatter}
                      onChange={setCalcMatter}
                      options={matters.map((m) => ({ value: m.matterCode, label: formatShortCaseName(m), sublabel: m.matterCode }))}
                    />
                    <input
                      className="input-token"
                      style={{ fontSize: 12 }}
                      value={calcTitle}
                      onChange={(e) => setCalcTitle(e.target.value)}
                      placeholder={`事项标题（默认：${calcRes.ruleLabel}）`}
                    />
                    <button
                      type="button"
                      className="btn-primary"
                      disabled={savingCalc || !calcMatter}
                      onClick={async () => {
                        setSavingCalc(true);
                        try {
                          const rawTitle = calcTitle.trim() || calcRes.ruleLabel;
                          const title = !calcRes.holidayVerified && !rawTitle.includes("[待核对]") ? `[待核对] ${rawTitle}` : rawTitle;
                          const created = await api.createNode({
                            matterCode: calcMatter,
                            title,
                            nodeKind: calcRes.defaultNodeKind || "法定期限",
                            dateCertainty: calcRes.holidayVerified ? "预计窗口" : "期限待核",
                            dueDate: calcRes.finalDueDate,
                            internalDraftStart: calcRes.internalDraftStart,
                            internalReviewDate: calcRes.internalReviewDate,
                            sendClientDate: calcRes.sendClientDate,
                            status: calcRes.holidayVerified ? "未开始" : "待核验",
                            sourceRef: `期限计算器 · 基准 ${calcRes.baseDate}`,
                            reviewStatus: calcRes.holidayVerified ? "🔍 待人工核对" : "⚠️ 期限待核",
                          });
                          onMutated();
                          onTriggerSeal("期限节点已写入台账", `${created.nodeCode} · ${created.dueDate}`, "gold");
                        } catch (e) {
                          setError(String(e));
                          onTriggerSeal("写入案件排期失败", String(e), "oxblood");
                        } finally {
                          setSavingCalc(false);
                        }
                      }}
                    >
                      <Calculator size={13} /> {savingCalc ? "写入中…" : "写入案件排期"}
                    </button>
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
