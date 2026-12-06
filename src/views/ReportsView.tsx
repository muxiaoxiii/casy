import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  BookOpenText,
  CheckSquare,
  ChevronDown,
  ChevronRight,
  ClipboardList,
  Copy,
  Dices,
  FileDown,
  FileSpreadsheet,
  FolderOpen,
  Image as ImageIcon,
  Moon,
  RefreshCw,
  Search,
  Shield,
  SlidersHorizontal,
  Sparkles,
  Sunrise,
} from "lucide-react";
import { BriefingSheet, buildStandaloneBriefingHtml } from "../components/BriefingSheet";
import { CustomSelect, SegmentedTabs } from "../components/ui/Primitives";
import {
  BRIEFING_STYLES,
  type BriefingCategory,
  type PersonalReportKind,
} from "../lib/briefingStyles";
import { api, isBackendAvailable, localTodayYmd } from "../lib/ipc";
import { formatShortCaseName, isNodeClosed, isWaitingOfficial } from "../lib/nodeSemantics";
import { useViewMemory } from "../lib/viewMemory";
import type {
  ExportResult,
  Matter,
  MatterReportOverride,
  NodeItem,
  NodeReportOverride,
  PersonalBriefPayload,
  ProfessionalReportPreview,
  ProfessionalReportRequest,
  ReportCustomBlock,
  ThemeId,
} from "../lib/types";
import { KeepsakeBlockEditor, type KeepsakeCustomBlock } from "./reports/KeepsakeBlockEditor";
import { DEFAULT_PRO_BLOCK_ORDER, ProReportBlockEditor } from "./reports/ProReportBlockEditor";
import { serializeKeepsakeMarkdown } from "./reports/reportHelpers";
import type { ReportsOpenPreset } from "./TodayView";

interface Props {
  matters: Matter[];
  nodes?: NodeItem[];
  today: string;
  preset?: ReportsOpenPreset | null;
  theme?: ThemeId;
  onChangeTheme?: (t: ThemeId) => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
  embedded?: boolean;
}

const PERSONAL_MODES: Array<{
  id: PersonalReportKind;
  label: string;
  desc: string;
  icon: React.ComponentType<{ size?: number }>;
}> = [
  { id: "morning", label: "晨报 · 今日规划", desc: "硬截点 + 近7日 + 晨间聚焦", icon: Sunrise },
  { id: "evening", label: "晚报 · 今日总结", desc: "今日已完成 + 明日待办预告", icon: Moon },
  { id: "todo", label: "待办专报清单", desc: "个人随手待办 + 紧迫案件动作", icon: ClipboardList },
  { id: "weekly", label: "周报 · 本周复盘", desc: "一周成果 + 未来14日预报", icon: BookOpenText },
];

const THEME_CATEGORIES: Array<{ id: "all" | "recommended" | BriefingCategory; label: string }> = [
  { id: "all", label: `全部 (${BRIEFING_STYLES.length} 款)` },
  { id: "recommended", label: "本报告推荐" },
  { id: "collectible", label: "收藏与信笺" },
  { id: "ceremonial", label: "火漆与礼仪" },
  { id: "editorial", label: "报刊与杂志" },
  { id: "document", label: "公文与清单" },
  { id: "technical", label: "蓝图与极客" },
  { id: "atmospheric", label: "极光与柔纸" },
];

export const ReportsView: React.FC<Props> = ({
  matters,
  nodes = [],
  today,
  preset,
  onTriggerSeal,
  embedded = false,
}) => {
  const safeToday = today || localTodayYmd();
  const [section, setSection] = useState<"pro" | "keepsake">(preset?.tab ?? "pro");
  const defaultKindByHour: PersonalReportKind = new Date().getHours() < 14 ? "morning" : "evening";
  const [personalKind, setPersonalKind] = useState<PersonalReportKind>(
    preset?.personalKind ?? defaultKindByHour
  );

  // ── TAB 1: Filtered Professional Deliverable + Checkbox Confirmation ──
  const clientGroups = useMemo(
    () => Array.from(new Set(matters.map((m) => m.clientGroup).filter(Boolean))),
    [matters]
  );

  const [proScope, setProScope] = useState<"all" | "client" | "matter">("all");
  const [proClient, setProClient] = useState<string>(clientGroups[0] || "");
  const [proMatter, setProMatter] = useState<string>(matters[0]?.matterCode || "");
  const [proTemplate, setProTemplate] = useState<"executive-ledger" | "pem-onepager">("executive-ledger");
  const [proAudience, setProAudience] = useState<"client-safe" | "partner-full">("client-safe");
  const [proStatusFilter, setProStatusFilter] = useState<"open" | "urgent14" | "all">("open");
  const [proKindFilter, setProKindFilter] = useState<string>("全部");
  const [proDateFrom, setProDateFrom] = useState<string>("");
  const [proDateTo, setProDateTo] = useState<string>("");
  const [proSearch, setProSearch] = useState<string>("");
  const [customTitle, setCustomTitle] = useState("");
  const [executiveNote, setExecutiveNote] = useState("");

  // Checkbox selection state: selectedNodeSet holds checked nodeCodes
  const [selectedNodeSet, setSelectedNodeSet] = useState<Set<string>>(() => {
    if (preset?.preselectedNodeCodes && preset.preselectedNodeCodes.length > 0) {
      return new Set(preset.preselectedNodeCodes);
    }
    return new Set(nodes.filter((n) => !isNodeClosed(n.status)).map((n) => n.nodeCode));
  });
  const [expandedMatters, setExpandedMatters] = useState<Record<string, boolean>>({});
  const [selectionInitialized, setSelectionInitialized] = useState(
    Boolean(preset?.preselectedNodeCodes?.length || nodes.length > 0)
  );

  const [proPreview, setProPreview] = useState<ProfessionalReportPreview | null>(null);
  const [proLoading, setProLoading] = useState(false);
  const [proExporting, setProExporting] = useState(false);
  const [lastProExport, setLastProExport] = useState<ExportResult | null>(null);
  const [xlsxExportMsg, setXlsxExportMsg] = useState<string | null>(null);
  const [proLeftTab, setProLeftTab] = useState<"scope" | "composer">("scope");
  const [proHiddenBlocks, setProHiddenBlocks] = useViewMemory<string[]>("reports.proHiddenBlocks", []);
  const [proBlockOrder, setProBlockOrder] = useViewMemory<string[]>(
    "reports.proBlockOrder",
    DEFAULT_PRO_BLOCK_ORDER
  );
  const [proBlockTitles, setProBlockTitles] = useState<Record<string, string>>({});
  const [proCustomBlocks, setProCustomBlocks] = useState<ReportCustomBlock[]>([]);
  const [proMatterOverrides, setProMatterOverrides] = useState<Record<string, MatterReportOverride>>({});
  const [proNodeOverrides, setProNodeOverrides] = useState<Record<string, NodeReportOverride>>({});

  const resetProComposer = () => {
    setProHiddenBlocks([]);
    setProBlockOrder(DEFAULT_PRO_BLOCK_ORDER);
    setProBlockTitles({});
    setProCustomBlocks([]);
    setProMatterOverrides({});
    setProNodeOverrides({});
  };

  // Sync preset changes (from TodayView buttons or ScheduleView Ledger check-and-export)
  useEffect(() => {
    if (!preset) return;
    if (preset.tab) setSection(preset.tab);
    if (preset.personalKind) setPersonalKind(preset.personalKind);
    if (preset.preselectedNodeCodes && preset.preselectedNodeCodes.length > 0) {
      setSelectedNodeSet(new Set(preset.preselectedNodeCodes));
      setSelectionInitialized(true);
    }
    if (preset.preselectedMatterCodes && preset.preselectedMatterCodes.length === 1) {
      setProScope("matter");
      setProMatter(preset.preselectedMatterCodes[0]);
    } else if (preset.preselectedMatterCodes && preset.preselectedMatterCodes.length > 1) {
      setProScope("all");
    }
  }, [preset]);

  // Ensure initial default checked set when nodes finish loading lazily
  useEffect(() => {
    if (!selectionInitialized && nodes.length > 0) {
      setSelectedNodeSet(new Set(nodes.filter((n) => !isNodeClosed(n.status)).map((n) => n.nodeCode)));
      setSelectionInitialized(true);
    }
  }, [nodes, selectionInitialized]);

  // Filter candidate matters & nodes in the Confirmation Checklist
  const filteredCandidateEntries = useMemo(() => {
    const q = proSearch.trim().toLowerCase();
    const scopedMatters = matters.filter((m) => {
      if (preset?.preselectedMatterCodes && preset.preselectedMatterCodes.length > 1 && proScope === "all") {
        // user can inspect all or filtered; don't hide matters unless filter applies
      }
      if (proScope === "client" && proClient && m.clientGroup !== proClient) return false;
      if (proScope === "matter" && proMatter && m.matterCode !== proMatter) return false;
      return true;
    });

    const grouped: Array<{ matter: Matter; nodes: NodeItem[] }> = [];
    for (const m of scopedMatters) {
      const mNodes = nodes.filter((n) => {
        if (n.matterCode !== m.matterCode) return false;
        if (proAudience === "client-safe" && n.nodeKind === "内部任务" && !n.clientVisible) return false;
        if (proStatusFilter === "open" && isNodeClosed(n.status)) return false;
        if (proStatusFilter === "urgent14") {
          if (isNodeClosed(n.status) || isWaitingOfficial(n) || (n.daysRemaining ?? 99) > 14) return false;
        }
        if (proKindFilter !== "全部" && n.nodeKind !== proKindFilter) return false;
        if (proDateFrom && (!n.dueDate || n.dueDate < proDateFrom)) return false;
        if (proDateTo && (!n.dueDate || n.dueDate > proDateTo)) return false;
        if (q) {
          const hay = `${m.matterCode} ${m.clientGroup} ${m.title} ${n.nodeCode} ${n.title} ${n.nextAction}`.toLowerCase();
          if (!hay.includes(q)) return false;
        }
        return true;
      });
      if (mNodes.length > 0 || (!q && proKindFilter === "全部" && !proDateFrom && !proDateTo && proStatusFilter !== "urgent14")) {
        grouped.push({ matter: m, nodes: mNodes });
      }
    }
    return grouped;
  }, [
    matters,
    nodes,
    proScope,
    proClient,
    proMatter,
    proAudience,
    proStatusFilter,
    proKindFilter,
    proDateFrom,
    proDateTo,
    proSearch,
    preset?.preselectedMatterCodes,
  ]);

  const checkedNodesInScope = useMemo(() => {
    const out: NodeItem[] = [];
    for (const grp of filteredCandidateEntries) {
      for (const n of grp.nodes) {
        if (selectedNodeSet.has(n.nodeCode)) out.push(n);
      }
    }
    return out;
  }, [filteredCandidateEntries, selectedNodeSet]);

  const checkedMatterCodes = useMemo(
    () => Array.from(new Set(checkedNodesInScope.map((n) => n.matterCode))),
    [checkedNodesInScope]
  );

  const checkedMattersInScope = useMemo(() => {
    const set = new Set(checkedMatterCodes);
    return filteredCandidateEntries
      .map((grp) => grp.matter)
      .filter((m) => set.has(m.matterCode));
  }, [filteredCandidateEntries, checkedMatterCodes]);

  const checkedNodeCodes = useMemo(
    () => checkedNodesInScope.map((n) => n.nodeCode),
    [checkedNodesInScope]
  );

  const selectAllFiltered = () => {
    setSelectedNodeSet((prev) => {
      const next = new Set(prev);
      for (const grp of filteredCandidateEntries) {
        for (const n of grp.nodes) next.add(n.nodeCode);
      }
      return next;
    });
  };

  const selectUrgent14Only = () => {
    const next = new Set<string>();
    for (const grp of filteredCandidateEntries) {
      for (const n of grp.nodes) {
        if (!isNodeClosed(n.status) && !isWaitingOfficial(n) && (n.daysRemaining ?? 99) <= 14) {
          next.add(n.nodeCode);
        }
      }
    }
    setSelectedNodeSet(next);
  };

  const clearAllChecked = () => setSelectedNodeSet(new Set());

  const toggleMatterNodes = (grpNodes: NodeItem[], checked: boolean) => {
    setSelectedNodeSet((prev) => {
      const next = new Set(prev);
      for (const n of grpNodes) {
        if (checked) next.add(n.nodeCode);
        else next.delete(n.nodeCode);
      }
      return next;
    });
  };

  const toggleSingleNode = (code: string) => {
    setSelectedNodeSet((prev) => {
      const next = new Set(prev);
      if (next.has(code)) next.delete(code);
      else next.add(code);
      return next;
    });
  };

  const currentReq = useMemo<ProfessionalReportRequest>(
    () => ({
      scope: proScope,
      clientGroup: proScope === "client" ? proClient : undefined,
      matterCode: proScope === "matter" ? proMatter : undefined,
      template: proTemplate,
      audience: proAudience,
      referenceDate: safeToday,
      customTitle: customTitle.trim() || undefined,
      executiveNote: executiveNote.trim() || undefined,
      matterCodes: checkedMatterCodes,
      nodeCodes: checkedNodeCodes,
      includeClosed: proStatusFilter === "all" || checkedNodesInScope.some((n) => isNodeClosed(n.status)),
      dateFrom: proDateFrom || undefined,
      dateTo: proDateTo || undefined,
      hiddenBlocks: proHiddenBlocks.length > 0 ? proHiddenBlocks : undefined,
      blockOrder: proBlockOrder,
      blockTitles: Object.keys(proBlockTitles).length > 0 ? proBlockTitles : undefined,
      customBlocks: proCustomBlocks.length > 0 ? proCustomBlocks : undefined,
      matterOverrides: Object.keys(proMatterOverrides).length > 0 ? proMatterOverrides : undefined,
      nodeOverrides: Object.keys(proNodeOverrides).length > 0 ? proNodeOverrides : undefined,
    }),
    [
      proScope,
      proClient,
      proMatter,
      proTemplate,
      proAudience,
      safeToday,
      customTitle,
      executiveNote,
      checkedMatterCodes,
      checkedNodeCodes,
      proStatusFilter,
      checkedNodesInScope,
      proDateFrom,
      proDateTo,
      proHiddenBlocks,
      proBlockOrder,
      proBlockTitles,
      proCustomBlocks,
      proMatterOverrides,
      proNodeOverrides,
    ]
  );

  const proPreviewSeqRef = useRef(0);

  const loadProPreview = useCallback(() => {
    if (checkedNodeCodes.length === 0) {
      proPreviewSeqRef.current += 1;
      setProPreview(null);
      setProLoading(false);
      return;
    }
    const seq = ++proPreviewSeqRef.current;
    setProLoading(true);
    api
      .previewProfessionalReport(currentReq)
      .then((res) => {
        if (seq === proPreviewSeqRef.current) setProPreview(res);
      })
      .catch(() => {
        if (seq === proPreviewSeqRef.current) setProPreview(null);
      })
      .finally(() => {
        if (seq === proPreviewSeqRef.current) setProLoading(false);
      });
  }, [currentReq, checkedNodeCodes.length]);

  useEffect(() => {
    if (section !== "pro") return;
    if (checkedNodeCodes.length === 0) {
      proPreviewSeqRef.current += 1;
      setProPreview(null);
      setProLoading(false);
      return;
    }
    const timer = window.setTimeout(() => {
      loadProPreview();
    }, 220);
    return () => window.clearTimeout(timer);
  }, [section, loadProPreview, checkedNodeCodes.length]);

  const handleExportPro = async (format: "pdf" | "html" | "png") => {
    if (checkedNodeCodes.length === 0) {
      onTriggerSeal("请先在清单勾选导出事项", "至少勾选 1 个节点后再执行导出", "oxblood");
      return;
    }
    setProExporting(true);
    try {
      const res = await api.exportProfessionalReport(currentReq, format);
      setLastProExport(res);
      onTriggerSeal(
        format === "pdf"
          ? "专业汇报真 PDF 已生成"
          : format === "png"
          ? "专业汇报长图 PNG 已生成"
          : "独立交互 HTML 已生成",
        `已确认包含 ${checkedMatterCodes.length} 宗案件 · ${checkedNodeCodes.length} 项节点`,
        "gold"
      );
    } catch (e) {
      onTriggerSeal("报告导出失败", String(e), "oxblood");
    } finally {
      setProExporting(false);
    }
  };

  const handleExportFilteredXlsx = async () => {
    if (checkedNodeCodes.length === 0) {
      onTriggerSeal("请先在清单勾选导出事项", "至少勾选 1 个节点后再导出 Excel", "oxblood");
      return;
    }
    setXlsxExportMsg("正在按勾选清单生成 WBS Excel...");
    try {
      const res = await api.exportPepinSheet(
        "wbs",
        undefined,
        "xlsx",
        checkedMatterCodes,
        checkedNodeCodes
      );
      setXlsxExportMsg(String(res.stdout || "导出完成"));
      onTriggerSeal(
        "所选 WBS Excel 已生成",
        `严格导出已勾选的 ${checkedMatterCodes.length} 宗案件 · ${checkedNodeCodes.length} 项节点`,
        "gold"
      );
    } catch (e) {
      setXlsxExportMsg(String(e));
    }
  };

  // ── TAB 2: 4 Personal Brief Modes × 36 Collectible Themes ──
  const [anchorDate, setAnchorDate] = useState<string>(safeToday);
  const [styleId, setStyleId] = useState<string>("magic-prophet");
  const [themeCategoryFilter, setThemeCategoryFilter] = useState<"all" | "recommended" | BriefingCategory>("all");
  const [briefPayload, setBriefPayload] = useState<PersonalBriefPayload | null>(null);
  const [editedBriefPayload, setEditedBriefPayload] = useState<PersonalBriefPayload | null>(null);
  const [keepsakeLeftTab, setKeepsakeLeftTab] = useState<"theme" | "compose">("theme");
  const [keepsakeHiddenBlocks, setKeepsakeHiddenBlocks] = useState<string[]>([]);
  const [keepsakeCustomBlocks, setKeepsakeCustomBlocks] = useState<KeepsakeCustomBlock[]>([]);
  const [keepsakeDirty, setKeepsakeDirty] = useState(false);
  const [pendingKeepsakeSwitch, setPendingKeepsakeSwitch] = useState<{
    kind?: PersonalReportKind;
    date?: string;
  } | null>(null);
  const [loadingBrief, setLoadingBrief] = useState(false);
  const [noteDraft, setNoteDraft] = useState("");
  const [polishedNarrative, setPolishedNarrative] = useState("");
  const [polishing, setPolishing] = useState(false);
  const [exportingSnapshot, setExportingSnapshot] = useState(false);
  const [lastKeepsakeExport, setLastKeepsakeExport] = useState<ExportResult | null>(null);
  const sheetRef = useRef<HTMLElement | null>(null);

  const loadPersonalBrief = useCallback(() => {
    setLoadingBrief(true);
    api
      .generatePersonalBrief(personalKind, anchorDate)
      .then((res) => {
        setBriefPayload(res);
        setEditedBriefPayload(res);
        setKeepsakeDirty(false);
        setNoteDraft(res.journalNote || "");
      })
      .catch(() => {
        setBriefPayload(null);
        setEditedBriefPayload(null);
      })
      .finally(() => setLoadingBrief(false));
  }, [personalKind, anchorDate]);

  useEffect(() => {
    if (section === "keepsake") loadPersonalBrief();
  }, [section, loadPersonalBrief]);

  const activeBriefPayload = editedBriefPayload ?? briefPayload;

  const filteredThemes = useMemo(() => {
    if (themeCategoryFilter === "all") return BRIEFING_STYLES;
    if (themeCategoryFilter === "recommended") {
      return BRIEFING_STYLES.filter((t) => t.recommendedFor.includes(personalKind));
    }
    return BRIEFING_STYLES.filter((t) => t.category === themeCategoryFilter);
  }, [themeCategoryFilter, personalKind]);

  const handlePickRandomTheme = () => {
    const pool = filteredThemes.length > 0 ? filteredThemes : BRIEFING_STYLES;
    const candidates = pool.filter((s) => s.id !== styleId);
    const chosen = candidates[Math.floor(Math.random() * candidates.length)] ?? pool[0];
    if (chosen) setStyleId(chosen.id);
  };

  const handleSavePersonalNote = async () => {
    try {
      await api.saveJournalNote(personalKind, anchorDate, "从容", noteDraft);
      setBriefPayload((prev) => (prev ? { ...prev, journalNote: noteDraft } : prev));
      setEditedBriefPayload((prev) => (prev ? { ...prev, journalNote: noteDraft } : prev));
      onTriggerSeal("手记已保存并同步报告", `${anchorDate} · ${personalKind}`, "gold");
    } catch (e) {
      onTriggerSeal("保存手记失败", String(e), "oxblood");
    }
  };

  const handlePolishPersonal = async () => {
    if (!activeBriefPayload || polishing) return;
    setPolishing(true);
    try {
      const text = await api.polishReport(
        activeBriefPayload.markdown,
        personalKind === "weekly" ? "weekly" : "daily"
      );
      setPolishedNarrative(text);
      onTriggerSeal("AI 润色手记已写入卡片", "未修改任何原始案号与期限数字", "gold");
    } catch (e) {
      onTriggerSeal("AI 润色需要模型配置", String(e), "oxblood");
    } finally {
      setPolishing(false);
    }
  };

  const handleExportSnapshotPdf = async () => {
    if (!sheetRef.current || !activeBriefPayload) return;
    setExportingSnapshot(true);
    try {
      const html = buildStandaloneBriefingHtml(
        sheetRef.current.outerHTML,
        activeBriefPayload.headline,
        styleId
      );
      const layout = styleId === "receipt" ? "receipt" : "A4";
      const stem = `casy-${personalKind}-${anchorDate}-${styleId}`;
      const res = await api.exportHtmlSnapshotToPdf(stem, html, layout);
      setLastKeepsakeExport(res);
      onTriggerSeal("典藏手账真 PDF 已生成", `${styleId} 主题 · 已保存至输出目录`, "gold");
    } catch (e) {
      onTriggerSeal("导出 PDF 失败", String(e), "oxblood");
    } finally {
      setExportingSnapshot(false);
    }
  };

  const handleExportSnapshotPng = async () => {
    if (!sheetRef.current || !activeBriefPayload) return;
    setExportingSnapshot(true);
    try {
      const html = buildStandaloneBriefingHtml(
        sheetRef.current.outerHTML,
        activeBriefPayload.headline,
        styleId
      );
      const viewportWidth = styleId === "receipt" ? 560 : 920;
      const stem = `casy-${personalKind}-${anchorDate}-${styleId}`;
      const res = await api.exportHtmlSnapshotToPng(stem, html, viewportWidth);
      setLastKeepsakeExport(res);
      onTriggerSeal("典藏手账高清 PNG 已生成", `${styleId} 主题 · 已保存至输出目录`, "gold");
    } catch (e) {
      onTriggerSeal("导出 PNG 失败", String(e), "oxblood");
    } finally {
      setExportingSnapshot(false);
    }
  };

  const requestSwitchPersonalKind = (nextKind: PersonalReportKind) => {
    if (nextKind === personalKind) return;
    if (keepsakeDirty) {
      setPendingKeepsakeSwitch({ kind: nextKind });
      return;
    }
    setPendingKeepsakeSwitch(null);
    setPersonalKind(nextKind);
  };

  const requestSwitchAnchorDate = (nextDate: string) => {
    if (!nextDate || nextDate === anchorDate) return;
    if (keepsakeDirty) {
      setPendingKeepsakeSwitch({ date: nextDate });
      return;
    }
    setPendingKeepsakeSwitch(null);
    setAnchorDate(nextDate);
  };

  const confirmPendingKeepsakeSwitch = () => {
    if (!pendingKeepsakeSwitch) return;
    const target = pendingKeepsakeSwitch;
    setPendingKeepsakeSwitch(null);
    setKeepsakeDirty(false);
    if (target.kind) setPersonalKind(target.kind);
    if (target.date) setAnchorDate(target.date);
  };

  const handleDownloadStandaloneHtml = async () => {
    if (!sheetRef.current || !activeBriefPayload) return;
    const rawHtml = buildStandaloneBriefingHtml(
      sheetRef.current.outerHTML,
      activeBriefPayload.headline,
      styleId
    );
    const stem = `casy-${personalKind}-${anchorDate}-${styleId}`;
    setExportingSnapshot(true);
    try {
      if (isBackendAvailable()) {
        const res = await api.exportHtmlSnapshotToHtml(stem, rawHtml);
        setLastKeepsakeExport(res);
        onTriggerSeal("典藏手账独立 HTML 已生成", `${stem}.html · 离线资源已内嵌`, "gold");
        return;
      }
      let finalHtml = rawHtml;
      try {
        finalHtml = await api.hydrateKeepsakeHtml(rawHtml);
      } catch {
        // Browser-only fallback without backend
      }
      const blob = new Blob([finalHtml], { type: "text/html;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${stem}.html`;
      a.click();
      window.setTimeout(() => URL.revokeObjectURL(url), 1000);
      onTriggerSeal("已下载独立 HTML 手账", `${stem}.html`, "gold");
    } catch (e) {
      onTriggerSeal("导出独立 HTML 失败", String(e), "oxblood");
    } finally {
      setExportingSnapshot(false);
    }
  };

  const handleCopyMarkdown = async () => {
    if (!activeBriefPayload) return;
    try {
      const text = serializeKeepsakeMarkdown(activeBriefPayload, {
        hiddenBlocks: keepsakeHiddenBlocks,
        customBlocks: keepsakeCustomBlocks,
        polishedNarrative,
      });
      await navigator.clipboard.writeText(text);
      onTriggerSeal(
        "已复制实时编辑 Markdown 原文",
        `${activeBriefPayload.kind} · ${activeBriefPayload.date}`,
        "gold"
      );
    } catch (e) {
      onTriggerSeal("复制 Markdown 失败", String(e), "oxblood");
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
      {!embedded && (
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
          <div>
            <h1 className="font-serif-sc" style={{ margin: 0, fontSize: 24, fontWeight: 600 }}>
              报告导出 · 个人手账与典藏画廊
            </h1>
            <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
              客户报告严格按勾选范围导出（先确认后生成） · 晨报 / 晚报 / 待办专报 / 周报 × 36 款典藏皮肤
            </div>
          </div>
          <SegmentedTabs
            value={section}
            onChange={setSection}
            items={[
              { id: "pro", label: "🏛️ 客户与案件勾选导出" },
              { id: "keepsake", label: `✨ 个人手账 (${BRIEFING_STYLES.length} 主题)` },
            ]}
          />
        </div>
      )}

      {/* ══════════════════ TAB 1: FILTERED CLIENT EXPORT + CONFIRMATION ══════════════════ */}
      {section === "pro" && (
        <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
          {/* Filter Controls Bar */}
          <div className="ui-card" style={{ padding: "12px 14px", display: "flex", flexDirection: "column", gap: 10 }}>
            <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
              <CustomSelect
                compact
                value={proScope}
                onChange={(v) => setProScope(v as typeof proScope)}
                options={[
                  { value: "all", label: "全局按勾选定制" },
                  { value: "client", label: "按客户组筛选" },
                  { value: "matter", label: "按单案深度导出" },
                ]}
              />
              {proScope === "client" && (
                <CustomSelect
                  compact
                  value={proClient}
                  onChange={setProClient}
                  options={clientGroups.map((cg) => ({ value: cg, label: cg }))}
                />
              )}
              {proScope === "matter" && (
                <CustomSelect
                  compact
                  width={230}
                  value={proMatter}
                  onChange={setProMatter}
                  options={matters.map((m) => ({
                    value: m.matterCode,
                    label: formatShortCaseName(m),
                    sublabel: m.matterCode,
                  }))}
                />
              )}
              <CustomSelect
                compact
                value={proAudience}
                onChange={(v) => setProAudience(v as typeof proAudience)}
                options={[
                  { value: "client-safe", label: "🛡️ 对外客户版（隐藏内部件）" },
                  { value: "partner-full", label: "🔍 内部合伙人全量版" },
                ]}
              />
              <CustomSelect
                compact
                value={proStatusFilter}
                onChange={(v) => setProStatusFilter(v as typeof proStatusFilter)}
                options={[
                  { value: "open", label: "仅在途未办结" },
                  { value: "urgent14", label: "仅近 14 日紧迫项" },
                  { value: "all", label: "全部状态（含已完）" },
                ]}
              />
              <CustomSelect
                compact
                value={proKindFilter}
                onChange={setProKindFilter}
                options={[
                  { value: "全部", label: "全部性质" },
                  ...["法定期限", "开庭/口审", "待客户决策", "待澄清事项", "内部任务", "WBS工作项"].map((k) => ({
                    value: k,
                    label: k,
                  })),
                ]}
              />
              <div style={{ position: "relative", minWidth: 165 }}>
                <Search size={12} style={{ position: "absolute", left: 8, top: "50%", transform: "translateY(-50%)", color: "var(--c-text-secondary)" }} />
                <input
                  className="input-token"
                  style={{ paddingLeft: 24, fontSize: 12, width: "100%" }}
                  placeholder="筛选案件 / 事项关键字…"
                  value={proSearch}
                  onChange={(e) => setProSearch(e.target.value)}
                />
              </div>
            </div>

            <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
              <input
                type="date"
                className="input-token font-mono-code"
                style={{ fontSize: 11.5 }}
                value={proDateFrom}
                onChange={(e) => setProDateFrom(e.target.value)}
                title="截止日自"
              />
              <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>至</span>
              <input
                type="date"
                className="input-token font-mono-code"
                style={{ fontSize: 11.5 }}
                value={proDateTo}
                onChange={(e) => setProDateTo(e.target.value)}
                title="截止日至"
              />
              <CustomSelect
                compact
                value={proTemplate}
                onChange={(v) => setProTemplate(v as typeof proTemplate)}
                options={[
                  { value: "executive-ledger", label: "高管台账宽幅版" },
                  { value: "pem-onepager", label: "单案高密度一页纸" },
                ]}
              />
              <input
                className="input-token"
                style={{ flex: "1 1 180px", fontSize: 12 }}
                placeholder="自定义报告标题（留空自动生成）"
                value={customTitle}
                onChange={(e) => setCustomTitle(e.target.value)}
              />
              <input
                className="input-token"
                style={{ flex: "1 1 200px", fontSize: 12 }}
                placeholder="汇报寄语 / 本期核心结论…"
                value={executiveNote}
                onChange={(e) => setExecutiveNote(e.target.value)}
              />
            </div>
          </div>

          {/* 2-Pane: Explicit Confirmation Checklist Left + Live Preview & Export Right */}
          <div
            className="casy-responsive-2col"
            style={{ display: "grid", gridTemplateColumns: "minmax(340px, 430px) minmax(0, 1fr)", gap: 14, alignItems: "start" }}
          >
            {/* Explicit Selection Confirmation & Block Composer Panel */}
            <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                <div style={{ display: "flex", gap: 4 }}>
                  <button
                    type="button"
                    className={proLeftTab === "scope" ? "pill-btn is-active" : "pill-btn"}
                    style={{ fontSize: 11.5, padding: "4px 9px", display: "inline-flex", alignItems: "center", gap: 5 }}
                    onClick={() => setProLeftTab("scope")}
                  >
                    <CheckSquare size={13} /> 导出范围确认 ({checkedNodeCodes.length})
                  </button>
                  <button
                    type="button"
                    className={proLeftTab === "composer" ? "pill-btn is-active" : "pill-btn"}
                    style={{ fontSize: 11.5, padding: "4px 9px", display: "inline-flex", alignItems: "center", gap: 5 }}
                    onClick={() => setProLeftTab("composer")}
                  >
                    <SlidersHorizontal size={13} /> 区块编排与改字
                  </button>
                </div>
              </div>

              {proLeftTab === "scope" ? (
                <>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                    <strong style={{ fontSize: 13, display: "inline-flex", alignItems: "center", gap: 5 }}>
                      本次导出范围确认清单
                    </strong>
                    <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                      <button type="button" className="btn-ghost" style={{ fontSize: 11, padding: "2px 6px" }} onClick={selectAllFiltered}>
                        全选筛选
                      </button>
                      <button type="button" className="btn-ghost" style={{ fontSize: 11, padding: "2px 6px" }} onClick={selectUrgent14Only}>
                        仅14日紧迫
                      </button>
                      <button type="button" className="btn-ghost" style={{ fontSize: 11, padding: "2px 6px", color: "var(--c-danger)" }} onClick={clearAllChecked}>
                        清空
                      </button>
                    </div>
                  </div>

                  <div
                    style={{
                      padding: "8px 10px",
                      borderRadius: 8,
                      background:
                        checkedNodeCodes.length > 0
                          ? "color-mix(in srgb, var(--c-primary) 10%, transparent)"
                          : "var(--c-danger-light)",
                      border:
                        checkedNodeCodes.length > 0
                          ? "1px solid color-mix(in srgb, var(--c-primary) 35%, transparent)"
                          : "1px solid var(--c-danger)",
                      fontSize: 12,
                      fontWeight: 700,
                      color: checkedNodeCodes.length > 0 ? "var(--c-primary)" : "var(--c-danger)",
                    }}
                  >
                    {checkedNodeCodes.length > 0
                      ? `✓ 已确认纳入导出：${checkedMatterCodes.length} 宗案件 · ${checkedNodeCodes.length} 项排期节点`
                      : "当前未勾选任何节点，请在下方勾中需要导出的事项"}
                  </div>

                  <div className="scroll-stack" style={{ display: "flex", flexDirection: "column", gap: 6, maxHeight: "56vh", overflowY: "auto" }}>
                    {filteredCandidateEntries.map(({ matter: m, nodes: mNodes }) => {
                      const checkedCnt = mNodes.filter((n) => selectedNodeSet.has(n.nodeCode)).length;
                      const allChecked = mNodes.length > 0 && checkedCnt === mNodes.length;
                      const expanded = expandedMatters[m.matterCode] ?? mNodes.length <= 6;
                      return (
                        <div
                          key={m.matterCode}
                          style={{
                            flexShrink: 0,
                            border: "1px solid var(--c-border-light)",
                            borderRadius: 8,
                            background: "var(--c-bg-page)",
                            overflow: "hidden",
                          }}
                        >
                          <div
                            style={{
                              padding: "7px 9px",
                              display: "flex",
                              alignItems: "center",
                              justifyContent: "space-between",
                              gap: 6,
                              background: checkedCnt > 0 ? "color-mix(in srgb, var(--c-primary) 5%, transparent)" : undefined,
                            }}
                          >
                            <label style={{ display: "flex", alignItems: "center", gap: 7, cursor: "pointer", flex: 1, minWidth: 0 }}>
                              <input
                                type="checkbox"
                                checked={allChecked}
                                ref={(el) => {
                                  if (el) el.indeterminate = checkedCnt > 0 && !allChecked;
                                }}
                                onChange={(e) => toggleMatterNodes(mNodes, e.target.checked)}
                              />
                              <div style={{ minWidth: 0 }}>
                                <div style={{ fontSize: 12, fontWeight: 700, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                                  {formatShortCaseName(m)}
                                </div>
                                <div className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                                  {m.matterCode} · 已选 {checkedCnt}/{mNodes.length}
                                </div>
                              </div>
                            </label>
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ padding: 2 }}
                              onClick={() => setExpandedMatters((p) => ({ ...p, [m.matterCode]: !expanded }))}
                            >
                              {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                            </button>
                          </div>
                          {expanded && mNodes.length > 0 && (
                            <div style={{ borderTop: "1px solid var(--c-border-light)", padding: "4px 9px 7px 26px", display: "flex", flexDirection: "column", gap: 4 }}>
                              {mNodes.map((n) => (
                                <label
                                  key={n.nodeCode}
                                  style={{ flexShrink: 0, display: "flex", alignItems: "flex-start", justifyContent: "space-between", gap: 6, fontSize: 11.5, cursor: "pointer" }}
                                >
                                  <span style={{ display: "flex", alignItems: "flex-start", gap: 5 }}>
                                    <input
                                      type="checkbox"
                                      style={{ marginTop: 2 }}
                                      checked={selectedNodeSet.has(n.nodeCode)}
                                      onChange={() => toggleSingleNode(n.nodeCode)}
                                    />
                                    <span>
                                      <strong>{n.title}</strong>
                                      <span style={{ color: "var(--c-text-secondary)", marginLeft: 5 }}>[{n.status}]</span>
                                    </span>
                                  </span>
                                  <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)", flexShrink: 0 }}>
                                    {n.dueDate || "待定"}
                                  </span>
                                </label>
                              ))}
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </>
              ) : (
                <ProReportBlockEditor
                  scope={proScope}
                  hiddenBlocks={proHiddenBlocks}
                  onChangeHiddenBlocks={setProHiddenBlocks}
                  blockOrder={proBlockOrder}
                  onChangeBlockOrder={setProBlockOrder}
                  blockTitles={proBlockTitles}
                  onChangeBlockTitles={setProBlockTitles}
                  customBlocks={proCustomBlocks}
                  onChangeCustomBlocks={setProCustomBlocks}
                  checkedMatters={checkedMattersInScope}
                  checkedNodes={checkedNodesInScope}
                  matterOverrides={proMatterOverrides}
                  onChangeMatterOverrides={setProMatterOverrides}
                  nodeOverrides={proNodeOverrides}
                  onChangeNodeOverrides={setProNodeOverrides}
                  onResetAll={resetProComposer}
                />
              )}
            </div>

            {/* Live Confirmed Preview & Export Actions */}
            <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <div style={{ fontSize: 12, color: "var(--c-text-secondary)", display: "flex", alignItems: "center", gap: 6 }}>
                  <Shield size={13} style={{ color: "var(--c-primary)" }} />
                  {proPreview
                    ? `预览已锁定：${proPreview.matterCount} 宗案件 · ${proPreview.nodeCount} 项节点`
                    : proLoading
                    ? "正在生成确认预览..."
                    : "勾选左侧节点后实时渲染所选范围"}
                </div>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={proExporting || checkedNodeCodes.length === 0}
                    onClick={() => void handleExportPro("pdf")}
                  >
                    <FileDown size={13} /> 导出真 PDF
                  </button>
                  <button
                    type="button"
                    className="btn-secondary"
                    disabled={proExporting || checkedNodeCodes.length === 0}
                    onClick={() => void handleExportPro("png")}
                  >
                    <ImageIcon size={13} /> 导出长图 PNG
                  </button>
                  <button
                    type="button"
                    className="btn-secondary"
                    disabled={proExporting || checkedNodeCodes.length === 0}
                    onClick={() => void handleExportPro("html")}
                  >
                    导出 HTML
                  </button>
                  <button
                    type="button"
                    className="btn-secondary"
                    disabled={checkedNodeCodes.length === 0}
                    onClick={() => void handleExportFilteredXlsx()}
                  >
                    <FileSpreadsheet size={13} /> 导出所选 WBS Excel
                  </button>
                </div>
              </div>

              {(lastProExport || xlsxExportMsg) && (
                <div style={{ padding: "7px 10px", borderRadius: 7, background: "var(--c-bg-page)", border: "1px solid var(--c-border-light)", display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 11.5, gap: 8 }}>
                  <span>
                    {lastProExport ? `已导出：${lastProExport.path}` : xlsxExportMsg}
                  </span>
                  {lastProExport && (
                    <div style={{ display: "flex", gap: 6 }}>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "2px 6px" }}
                        onClick={() =>
                          void api
                            .openLocalPath(lastProExport.path, false)
                            .catch((e) => onTriggerSeal("打开导出文件失败", String(e), "oxblood"))
                        }
                      >
                        打开文件
                      </button>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "2px 6px" }}
                        onClick={() =>
                          void api
                            .openLocalPath(lastProExport.path, true)
                            .catch((e) => onTriggerSeal("定位导出目录失败", String(e), "oxblood"))
                        }
                      >
                        <FolderOpen size={11} /> Finder
                      </button>
                    </div>
                  )}
                </div>
              )}

              {proPreview ? (
                <iframe
                  title="已确认导出报告实时预览"
                  srcDoc={proPreview.html}
                  style={{
                    width: "100%",
                    height: "62vh",
                    border: "1px solid var(--c-border)",
                    borderRadius: 8,
                    background: "#fff",
                  }}
                />
              ) : (
                <div style={{ height: "54vh", display: "grid", placeItems: "center", color: "var(--c-text-secondary)", fontSize: 13 }}>
                  {proLoading ? "正在渲染预览..." : "请先在左侧勾选至少 1 个事项节点"}
                </div>
              )}
            </div>
          </div>
        </div>
      )}

      {/* ══════════════════ TAB 2: 4 PERSONAL REPORTS × 36 COLLECTIBLE THEMES ══════════════════ */}
      {section === "keepsake" && (
        <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
          {/* 4 Report Modes Switcher */}
          <div style={{ display: "grid", gridTemplateColumns: "repeat(4, minmax(170px, 1fr))", gap: 10 }}>
            {PERSONAL_MODES.map((m) => {
              const Icon = m.icon;
              const active = personalKind === m.id;
              return (
                <button
                  key={m.id}
                  type="button"
                  className="ui-card"
                  onClick={() => requestSwitchPersonalKind(m.id)}
                  style={{
                    padding: "10px 13px",
                    textAlign: "left",
                    cursor: "pointer",
                    borderColor: active ? "var(--c-primary)" : undefined,
                    background: active ? "color-mix(in srgb, var(--c-primary) 9%, var(--c-bg-card))" : undefined,
                    boxShadow: active ? "0 0 0 1px var(--c-primary)" : undefined,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 13, fontWeight: 700, color: active ? "var(--c-primary)" : "var(--c-text-heading)" }}>
                    <Icon size={15} /> {m.label}
                  </div>
                  <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 3 }}>
                    {m.desc}
                  </div>
                </button>
              );
            })}
          </div>

          {pendingKeepsakeSwitch && (
            <div
              className="ui-card"
              style={{
                padding: "9px 12px",
                border: "1.5px solid var(--c-warning)",
                background: "var(--c-warning-light)",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 8,
                flexWrap: "wrap",
              }}
            >
              <span style={{ fontSize: 12, fontWeight: 600, color: "var(--c-warning)" }}>
                当前手账有未保存的版块编排或改字，切换类型/日期将丢失这些改动。确认切换吗？
              </span>
              <div style={{ display: "flex", gap: 6 }}>
                <button
                  type="button"
                  className="btn-primary"
                  style={{ fontSize: 11.5, padding: "4px 10px" }}
                  onClick={confirmPendingKeepsakeSwitch}
                >
                  确认丢弃并切换
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5, padding: "4px 10px" }}
                  onClick={() => setPendingKeepsakeSwitch(null)}
                >
                  留在当前编辑
                </button>
              </div>
            </div>
          )}

          <div
            className="casy-responsive-2col"
            style={{ display: "grid", gridTemplateColumns: "minmax(340px, 410px) minmax(0, 1fr)", gap: 14, alignItems: "start" }}
          >
            {/* Left Controls: Theme Switcher vs Keepsake Block Editor */}
            <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
              <div className="ui-card" style={{ padding: 8, display: "flex", gap: 6 }}>
                <button
                  type="button"
                  className={keepsakeLeftTab === "theme" ? "pill-btn is-active" : "pill-btn"}
                  style={{ flex: 1, fontSize: 12, padding: "5px 8px" }}
                  onClick={() => setKeepsakeLeftTab("theme")}
                >
                  手记与 36 款皮肤
                </button>
                <button
                  type="button"
                  className={keepsakeLeftTab === "compose" ? "pill-btn is-active" : "pill-btn"}
                  style={{ flex: 1, fontSize: 12, padding: "5px 8px", display: "inline-flex", alignItems: "center", justifyContent: "center", gap: 4 }}
                  onClick={() => setKeepsakeLeftTab("compose")}
                >
                  <SlidersHorizontal size={12} /> 版块编排与改字
                </button>
              </div>

              {keepsakeLeftTab === "compose" && activeBriefPayload ? (
                <div className="ui-card" style={{ padding: 12 }}>
                  <KeepsakeBlockEditor
                    payload={activeBriefPayload}
                    onChangePayload={(next) => {
                      setEditedBriefPayload(next);
                      setKeepsakeDirty(true);
                    }}
                    hiddenBlocks={keepsakeHiddenBlocks}
                    onChangeHiddenBlocks={(next) => {
                      setKeepsakeHiddenBlocks(next);
                      setKeepsakeDirty(true);
                    }}
                    customBlocks={keepsakeCustomBlocks}
                    onChangeCustomBlocks={(next) => {
                      setKeepsakeCustomBlocks(next);
                      setKeepsakeDirty(true);
                    }}
                    onReset={() => {
                      if (briefPayload) setEditedBriefPayload(briefPayload);
                      setKeepsakeHiddenBlocks([]);
                      setKeepsakeCustomBlocks([]);
                      setKeepsakeDirty(false);
                    }}
                    isDirty={keepsakeDirty}
                  />
                </div>
              ) : (
                <>
                  <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
                    <div style={{ display: "flex", gap: 8, alignItems: "center", justifyContent: "space-between" }}>
                      <span style={{ fontSize: 12, fontWeight: 700 }}>报告基准日与手记</span>
                      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                        <input
                          type="date"
                          className="input-token font-mono-code"
                          style={{ fontSize: 11.5 }}
                          value={anchorDate}
                          onChange={(e) => requestSwitchAnchorDate(e.target.value)}
                        />
                        <button type="button" className="btn-ghost" style={{ padding: 4 }} onClick={loadPersonalBrief} title="刷新报告数据">
                          <RefreshCw size={13} className={loadingBrief ? "icon-spin" : undefined} />
                        </button>
                      </div>
                    </div>
                    <textarea
                      className="input-token"
                      rows={3}
                      style={{ fontSize: 12, resize: "vertical" }}
                      placeholder="写一段晨间聚焦 / 晚间复盘 / 待办备注，实时渲染进典藏手账..."
                      value={noteDraft}
                      onChange={(e) => setNoteDraft(e.target.value)}
                    />
                    <div style={{ display: "flex", gap: 6, justifyContent: "space-between", flexWrap: "wrap" }}>
                      <button type="button" className="btn-secondary" style={{ fontSize: 11.5 }} onClick={() => void handleSavePersonalNote()}>
                        保存手记到卡片
                      </button>
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11.5 }}
                        disabled={polishing || !activeBriefPayload}
                        onClick={() => void handlePolishPersonal()}
                      >
                        <Sparkles size={12} /> {polishing ? "润色中..." : "AI 润色手记"}
                      </button>
                    </div>
                  </div>

                  {/* 36 Collectible Themes Gallery */}
                  <div className="ui-card" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 9 }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <strong style={{ fontSize: 13 }}>
                        典藏皮肤库 ({BRIEFING_STYLES.length} 款 · 当前：{BRIEFING_STYLES.find((s) => s.id === styleId)?.label})
                      </strong>
                      <button type="button" className="btn-ghost" style={{ fontSize: 11.5, color: "var(--c-primary)" }} onClick={handlePickRandomTheme}>
                        <Dices size={13} /> 随机换肤
                      </button>
                    </div>

                    <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                      {THEME_CATEGORIES.map((cat) => (
                        <button
                          key={cat.id}
                          type="button"
                          className={themeCategoryFilter === cat.id ? "pill-btn is-active" : "pill-btn"}
                          style={{ fontSize: 10.5, padding: "2px 7px" }}
                          onClick={() => setThemeCategoryFilter(cat.id)}
                        >
                          {cat.label}
                        </button>
                      ))}
                    </div>

                    <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6, maxHeight: "48vh", overflowY: "auto", paddingRight: 2 }}>
                      {filteredThemes.map((st) => {
                        const active = styleId === st.id;
                        return (
                          <button
                            key={st.id}
                            type="button"
                            onClick={() => setStyleId(st.id)}
                            title={st.desc}
                            style={{
                              padding: "7px 9px",
                              borderRadius: 8,
                              textAlign: "left",
                              cursor: "pointer",
                              border: active ? `1.5px solid ${st.themeColor}` : "1px solid var(--c-border-light)",
                              background: active
                                ? `color-mix(in srgb, ${st.themeColor} 12%, var(--c-bg-card))`
                                : "var(--c-bg-page)",
                              display: "flex",
                              flexDirection: "column",
                              gap: 3,
                            }}
                          >
                            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 4 }}>
                              <span style={{ display: "inline-flex", alignItems: "center", gap: 5, fontSize: 12, fontWeight: 700 }}>
                                <span
                                  style={{
                                    width: 9,
                                    height: 9,
                                    borderRadius: "50%",
                                    background: st.themeColor,
                                    flexShrink: 0,
                                  }}
                                />
                                {st.label}
                              </span>
                              {st.seal !== "none" && (
                                <span style={{ fontSize: 9.5, opacity: 0.8 }}>
                                  {st.seal === "gold" ? "🟡" : "🔴"}
                                </span>
                              )}
                            </div>
                            <div style={{ fontSize: 10, color: "var(--c-text-secondary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {st.tagline}
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  </div>
                </>
              )}
            </div>

            {/* Right Live Collectible Preview + Export Bar */}
            <div className="ui-card" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
                  {activeBriefPayload
                    ? `${activeBriefPayload.headline} · 主题：${BRIEFING_STYLES.find((s) => s.id === styleId)?.label}`
                    : "加载中…"}
                </div>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={() => void handleCopyMarkdown()} disabled={!activeBriefPayload}>
                    <Copy size={12} /> 复制 MD
                  </button>
                  <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={() => void handleDownloadStandaloneHtml()} disabled={exportingSnapshot || !activeBriefPayload}>
                    下载 HTML
                  </button>
                  <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={() => void handleExportSnapshotPng()} disabled={exportingSnapshot || !activeBriefPayload}>
                    <ImageIcon size={13} /> 导出高清 PNG
                  </button>
                  <button type="button" className="btn-primary" style={{ fontSize: 12 }} onClick={() => void handleExportSnapshotPdf()} disabled={exportingSnapshot || !activeBriefPayload}>
                    <FileDown size={13} /> {exportingSnapshot ? "渲染中…" : "导出典藏真 PDF"}
                  </button>
                </div>
              </div>

              {lastKeepsakeExport && (
                <div style={{ padding: "7px 10px", borderRadius: 7, background: "var(--c-bg-page)", border: "1px solid var(--c-border-light)", display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 11.5 }}>
                  <span>已保存：{lastKeepsakeExport.path}</span>
                  <div style={{ display: "flex", gap: 6 }}>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11 }}
                      onClick={() =>
                        void api
                          .openLocalPath(lastKeepsakeExport.path, false)
                          .catch((e) => onTriggerSeal("打开导出文件失败", String(e), "oxblood"))
                      }
                    >
                      打开
                    </button>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11 }}
                      onClick={() =>
                        void api
                          .openLocalPath(lastKeepsakeExport.path, true)
                          .catch((e) => onTriggerSeal("定位导出目录失败", String(e), "oxblood"))
                      }
                    >
                      Finder
                    </button>
                  </div>
                </div>
              )}

              <div style={{ maxHeight: "74vh", overflowY: "auto", padding: 14, borderRadius: 10, background: "var(--c-bg-subtle)" }}>
                {activeBriefPayload ? (
                  <BriefingSheet
                    sheetRef={sheetRef}
                    payload={activeBriefPayload}
                    styleId={styleId}
                    matters={matters}
                    polishedNarrative={polishedNarrative}
                    hiddenBlocks={keepsakeHiddenBlocks}
                    customBlocks={keepsakeCustomBlocks}
                  />
                ) : (
                  <div style={{ padding: 48, textAlign: "center", color: "var(--c-text-secondary)" }}>
                    {loadingBrief ? "正在汇总台账与待办数据…" : "暂无简报数据"}
                  </div>
                )}
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
