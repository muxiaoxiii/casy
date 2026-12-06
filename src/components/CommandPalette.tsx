import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Briefcase,
  CalendarDays,
  FileDown,
  FileText,
  FlaskConical,
  FolderKanban,
  FolderPlus,
  GanttChartSquare,
  Inbox,
  Kanban,
  ListPlus,
  Palette,
  Search,
  Settings,
  Sparkles,
  Sun,
  Table2,
  UploadCloud,
} from "lucide-react";
import { LinearPriorityBars, LinearStatusGlyph } from "./ui/Primitives";
import { isImeComposing, useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { isNodeClosed } from "../lib/nodeSemantics";
import { CASY_THEMES, type DossierEntry, type Matter, type NodeItem, type ThemeId, type ViewId } from "../lib/types";
import { filterAndScorePaletteItems } from "../views/dossier/dossierHelpers";

interface Props {
  open: boolean;
  onClose: () => void;
  matters: Matter[];
  nodes: NodeItem[];
  dossierEntries: DossierEntry[];
  onNavigateView: (v: ViewId) => void;
  onOpenMatter: (mc: string) => void;
  onInspectNode: (nodeCode: string) => void;
  onOpenPocket: () => void;
  onOpenCaseIntake: () => void;
  onOpenTaskCreate?: (mode?: "single" | "extract") => void;
  onOpenEventCreate?: () => void;
  onOpenSettings: () => void;
  onOpenAiSettings?: () => void;
  onOpenReportsTab: () => void;
  onOpenScheduleTab?: (tab: "board" | "gantt" | "calendar" | "ledger" | "reports") => void;
  onSelectDossierEntry: (entryId: number) => void;
  onChangeTheme: (t: ThemeId) => void;
  onAskAi: (prompt: string) => void;
  onFeishuPush?: () => void;
  onToggleSandbox?: () => void;
}

interface PaletteRow {
  key: string;
  section: string;
  icon: React.ReactNode;
  title: React.ReactNode;
  subtitle?: string;
  shortcut?: string;
  highlight?: boolean;
  onExecute: () => void;
}

export const CommandPalette: React.FC<Props> = ({
  open,
  onClose,
  matters,
  nodes,
  dossierEntries,
  onNavigateView,
  onOpenMatter,
  onInspectNode,
  onOpenPocket,
  onOpenCaseIntake,
  onOpenTaskCreate,
  onOpenEventCreate,
  onOpenSettings,
  onOpenAiSettings,
  onOpenReportsTab,
  onOpenScheduleTab,
  onSelectDossierEntry,
  onChangeTheme,
  onAskAi,
  onFeishuPush,
  onToggleSandbox,
}) => {
  const [query, setQuery] = useState("");
  const [selectedIndex, setSelectedIndex] = useState(0);
  const { shouldRender, state } = useAnimatedPresence(open, 160);
  const rowRefs = useRef<Array<HTMLButtonElement | null>>([]);

  useOverlayEscape(open, onClose);

  useEffect(() => {
    if (open) {
      setQuery("");
      setSelectedIndex(0);
    }
  }, [open]);

  const actionEntries = useMemo(() => {
    const items: Array<PaletteRow & { searchText: string }> = [
      {
        key: "act-today",
        section: "高频动作",
        icon: <Sun size={14} style={{ color: "var(--c-primary)" }} />,
        title: <strong>今日聚焦 · 待办、Top-3 焦点与晨晚规划</strong>,
        shortcut: "⌘1",
        searchText: "今日聚焦 today 待办 晨晚规划 top3 焦点",
        onExecute: () => {
          onNavigateView("today");
          onClose();
        },
      },
      ...(onOpenTaskCreate
        ? [
            {
              key: "act-task-create",
              section: "高频动作",
              icon: <ListPlus size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>新建案件任务 / 粘贴邮件一键批量拆多条排期</strong>,
              shortcut: "⌘N",
              searchText: "新建任务 排期 节点 task create",
              onExecute: () => {
                onClose();
                onOpenTaskCreate("single");
              },
            },
            {
              key: "act-task-extract",
              section: "高频动作",
              icon: <Sparkles size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>邮件 / 纪要智能拆任务（自动识别截止日与平行案件）</strong>,
              searchText: "邮件 纪要 智能拆任务 extract",
              onExecute: () => {
                onClose();
                onOpenTaskCreate("extract");
              },
            },
          ]
        : []),
      ...(onOpenEventCreate
        ? [
            {
              key: "act-event-create",
              section: "高频动作",
              icon: <FileText size={14} style={{ color: "var(--c-accent)" }} />,
              title: <strong>记录案件过程事件（送达文书 / 沟通 / 庭审 · AI 补充细节预览）</strong>,
              searchText: "记录案件事件 过程动态 送达 文书 ai 补充预览 event",
              onExecute: () => {
                onClose();
                onOpenEventCreate();
              },
            },
          ]
        : []),
      {
        key: "act-pocket",
        section: "高频动作",
        icon: <Inbox size={14} style={{ color: "var(--c-primary)" }} />,
        title: <strong>大口袋（投文件 · 随手待办 · 排期 · 沟通动态 · 12368取件）</strong>,
        shortcut: "⌘I",
        searchText: "万能大口袋 投文件 随手待办 12368 取件 pocket",
        onExecute: () => {
          onClose();
          onOpenPocket();
        },
      },
      {
        key: "act-intake",
        section: "高频动作",
        icon: <FolderPlus size={14} style={{ color: "var(--c-primary)" }} />,
        title: <strong>一屏智能立案 · 四轨程序建档（民事 / 行政裁决 / 无效 / 行诉）</strong>,
        shortcut: "⌘⇧N",
        searchText: "一屏智能立案 四轨程序建档 民事 行政裁决 无效 行诉 intake",
        onExecute: () => {
          onClose();
          onOpenCaseIntake();
        },
      },
      ...(onFeishuPush
        ? [
            {
              key: "act-feishu-push",
              section: "高频动作",
              icon: <UploadCloud size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>飞书推送 · 推送本机案件与节点改动至飞书多维表</strong>,
              shortcut: "⌘⇧S",
              searchText: "飞书推送 同步 多维表 feishu push sync",
              onExecute: () => {
                onClose();
                onFeishuPush();
              },
            },
          ]
        : []),
      ...(onToggleSandbox
        ? [
            {
              key: "act-sandbox-toggle",
              section: "高频动作",
              icon: <FlaskConical size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>沙盒模式切换 · 切换隔离演示沙盒 / 正式工作区</strong>,
              searchText: "沙盒模式切换 演练 隔离 sandbox toggle",
              onExecute: () => {
                onClose();
                onToggleSandbox();
              },
            },
          ]
        : []),
      {
        key: "act-reports",
        section: "高频动作",
        icon: <FileDown size={14} style={{ color: "var(--c-primary)" }} />,
        title: <strong>报告 · 手账中心（勾选确认导出 PDF/Excel · 晨晚待办周报 × 36皮肤）</strong>,
        shortcut: "⌘5",
        searchText: "报告 手账中心 导出 pdf excel 周报 晨报 reports",
        onExecute: () => {
          onOpenReportsTab();
          onClose();
        },
      },
      ...(onOpenScheduleTab
        ? [
            {
              key: "act-board",
              section: "Linear / Jira 视图切换",
              icon: <Kanban size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>打开「看板流 Board」拖拽流转任务与泳道视图</strong>,
              searchText: "看板流 board 拖拽 泳道 schedule",
              onExecute: () => {
                onOpenScheduleTab("board");
                onClose();
              },
            },
            {
              key: "act-gantt",
              section: "Linear / Jira 视图切换",
              icon: <GanttChartSquare size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>打开「甘特时间轴 Timeline」WBS 路线图与周期</strong>,
              searchText: "甘特时间轴 timeline gantt wbs 路线图",
              onExecute: () => {
                onOpenScheduleTab("gantt");
                onClose();
              },
            },
            {
              key: "act-calendar",
              section: "Linear / Jira 视图切换",
              icon: <CalendarDays size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>打开「法定日历视图 Calendar」开庭/绝限月历</strong>,
              searchText: "法定日历视图 calendar 开庭 绝限 月历",
              onExecute: () => {
                onOpenScheduleTab("calendar");
                onClose();
              },
            },
            {
              key: "act-ledger",
              section: "Linear / Jira 视图切换",
              icon: <Table2 size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>打开「排期台账明细表 Ledger」批量筛选与编辑</strong>,
              searchText: "排期台账明细表 ledger 表格 批量编辑",
              onExecute: () => {
                onOpenScheduleTab("ledger");
                onClose();
              },
            },
          ]
        : []),
      {
        key: "act-cases",
        section: "Linear / Jira 视图切换",
        icon: <Briefcase size={14} style={{ color: "var(--c-primary)" }} />,
        title: <strong>打开「案件 · 项目」项目健康看板与分阶段进度</strong>,
        shortcut: "⌘3",
        searchText: "案件 项目 健康看板 cases",
        onExecute: () => {
          onNavigateView("cases");
          onClose();
        },
      },
      {
        key: "act-dossier",
        section: "Linear / Jira 视图切换",
        icon: <FileText size={14} style={{ color: "var(--c-primary)" }} />,
        title: <strong>打开「案卷 · 证据档案」分屏阅卷与目录编排</strong>,
        shortcut: "⌘4",
        searchText: "案卷 证据档案 分屏阅卷 dossier",
        onExecute: () => {
          onNavigateView("dossier");
          onClose();
        },
      },
      {
        key: "act-settings",
        section: "高频动作",
        icon: <Settings size={14} style={{ color: "var(--c-primary)" }} />,
        title: <strong>偏好设置 · 皮肤 / AI 模型 / 归档公式 / 剧本库 / 沙盒演练</strong>,
        shortcut: "⌘,",
        searchText: "偏好设置 皮肤 归档公式 剧本库 settings",
        onExecute: () => {
          onClose();
          onOpenSettings();
        },
      },
      ...(onOpenAiSettings
        ? [
            {
              key: "act-ai-settings",
              section: "高频动作",
              icon: <Sparkles size={14} style={{ color: "var(--c-primary)" }} />,
              title: <strong>AI 模型与接口配置 · 切换 Provider / 模型 / API Key</strong>,
              searchText: "ai 模型 接口配置 provider api key",
              onExecute: () => {
                onClose();
                onOpenAiSettings();
              },
            },
          ]
        : []),
    ];
    return items;
  }, [
    onClose,
    onFeishuPush,
    onNavigateView,
    onOpenAiSettings,
    onOpenCaseIntake,
    onOpenPocket,
    onOpenReportsTab,
    onOpenScheduleTab,
    onOpenSettings,
    onOpenTaskCreate,
    onToggleSandbox,
  ]);

  const results = useMemo(() => {
    const trimmed = query.trim();
    const matchedActions = trimmed
      ? filterAndScorePaletteItems(actionEntries, (a) => a.searchText, trimmed, 6)
      : actionEntries;
    const matchedMatters = filterAndScorePaletteItems(
      matters,
      (m) =>
        `${m.matterCode} ${m.title} ${m.clientGroup} ${m.patentNo} ${m.docketNo} ${m.forum} ${m.parties}`,
      trimmed,
      6
    );
    const matchedNodes = filterAndScorePaletteItems(
      nodes,
      (n) =>
        `${n.nodeCode} ${n.title} ${n.matterCode} ${n.matterTitle} ${n.windowLabel} ${n.status} ${n.nodeKind} ${n.assignee}`,
      trimmed,
      8,
      (n) => (isNodeClosed(n.status) ? 0 : 20)
    );
    const matchedFiles = filterAndScorePaletteItems(
      dossierEntries,
      (d) =>
        `${d.originalName} ${d.matterCode} ${d.evidenceNo} ${d.docReferenceNo} ${d.stageFolder} ${d.pinLabel} ${d.partyRole}`,
      trimmed,
      6
    );
    const matchedThemes = trimmed
      ? filterAndScorePaletteItems(
          CASY_THEMES,
          (t) => `${t.label} ${t.subtitle} ${t.id}`,
          trimmed,
          6
        )
      : [];
    return { matchedActions, matchedMatters, matchedNodes, matchedFiles, matchedThemes };
  }, [query, actionEntries, matters, nodes, dossierEntries]);

  const rows: PaletteRow[] = useMemo(() => {
    const list: PaletteRow[] = [];
    const trimmed = query.trim();

    if (trimmed) {
      list.push({
        key: "act-ai",
        section: "AI 副驾",
        icon: <Sparkles size={15} style={{ color: "var(--c-primary)" }} />,
        title: (
          <span style={{ color: "var(--c-primary)", fontWeight: 600 }}>
            让 Rust AI 副驾检索并回答：「{trimmed}」
          </span>
        ),
        shortcut: "AI",
        highlight: true,
        onExecute: () => {
          onAskAi(trimmed);
          onClose();
        },
      });
    }

    for (const act of results.matchedActions) {
      list.push(act);
    }

    for (const t of results.matchedThemes) {
      list.push({
        key: `theme-${t.id}`,
        section: "切换材质皮肤",
        icon: <Palette size={14} style={{ color: "var(--c-primary)" }} />,
        title: (
          <>
            <strong>{t.label}</strong>
            <span style={{ fontSize: 12, color: "var(--c-text-secondary)", marginLeft: 8 }}>{t.subtitle}</span>
          </>
        ),
        onExecute: () => {
          onChangeTheme(t.id);
          onClose();
        },
      });
    }

    for (const m of results.matchedMatters) {
      list.push({
        key: `matter-${m.id}`,
        section: "在办案件",
        icon: <FolderKanban size={14} style={{ color: "var(--c-primary)", flexShrink: 0 }} />,
        title: (
          <span style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}>
            <span className="font-mono-code" style={{ fontWeight: 700, color: "var(--c-primary)" }}>
              {m.matterCode}
            </span>
            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              {m.title}
            </span>
          </span>
        ),
        subtitle: m.docketNo || m.clientGroup,
        onExecute: () => {
          onOpenMatter(m.matterCode);
          onClose();
        },
      });
    }

    for (const d of results.matchedFiles) {
      list.push({
        key: `file-${d.id}`,
        section: `案卷与证据库 (${results.matchedFiles.length})`,
        icon: <FileText size={14} style={{ color: "var(--c-primary)", flexShrink: 0 }} />,
        title: (
          <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
            {d.originalName}
          </span>
        ),
        subtitle: `${d.matterCode || "未归案"}${d.evidenceNo ? ` · ${d.evidenceNo}` : ""}`,
        onExecute: () => {
          onSelectDossierEntry(d.id);
          onNavigateView("dossier");
          onClose();
        },
      });
    }

    for (const n of results.matchedNodes) {
      const closed = isNodeClosed(n.status);
      list.push({
        key: `node-${n.id}`,
        section: "排期节点（未办结优先 · 回车直接编辑）",
        icon: (
          <span style={{ display: "inline-flex", alignItems: "center", gap: 5, opacity: closed ? 0.65 : 1 }}>
            <LinearPriorityBars node={n} size={12} />
            <LinearStatusGlyph status={n.status} size={13} />
            <span className="font-mono-code" style={{ fontSize: 12, color: "var(--c-primary)" }}>
              {n.nodeCode}
            </span>
          </span>
        ),
        title: (
          <span
            style={{
              overflow: "hidden",
              textOverflow: "ellipsis",
              whiteSpace: "nowrap",
              opacity: closed ? 0.72 : 1,
            }}
          >
            {n.title}
          </span>
        ),
        subtitle: closed
          ? `[${n.status}] ${n.dueDate || "已结束"}`
          : n.status === "待通知"
          ? "待排期窗口"
          : n.dueDate || "待定",
        onExecute: () => {
          onInspectNode(n.nodeCode);
          onClose();
        },
      });
    }

    return list;
  }, [
    query,
    results,
    onAskAi,
    onChangeTheme,
    onClose,
    onInspectNode,
    onNavigateView,
    onOpenMatter,
    onSelectDossierEntry,
  ]);

  useEffect(() => {
    setSelectedIndex(0);
  }, [query]);

  useEffect(() => {
    if (!open || rows.length === 0) return;
    const clamped = Math.max(0, Math.min(selectedIndex, rows.length - 1));
    rowRefs.current[clamped]?.scrollIntoView({ block: "nearest" });
  }, [selectedIndex, rows.length, open]);

  if (!shouldRender) return null;

  const sections: Array<{ label: string; items: Array<{ row: PaletteRow; flatIdx: number }> }> = [];
  rows.forEach((row, flatIdx) => {
    const prev = sections[sections.length - 1];
    if (!prev || prev.label !== row.section) {
      sections.push({ label: row.section, items: [{ row, flatIdx }] });
    } else {
      prev.items.push({ row, flatIdx });
    }
  });

  const handleInputKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (isImeComposing(e)) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (rows.length > 0) setSelectedIndex((prev) => (prev + 1) % rows.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (rows.length > 0) setSelectedIndex((prev) => (prev - 1 + rows.length) % rows.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const target = rows[Math.max(0, Math.min(selectedIndex, rows.length - 1))];
      target?.onExecute();
    }
  };

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 92,
        background: "var(--c-overlay)",
        display: "flex",
        justifyContent: "center",
        alignItems: "flex-start",
        paddingTop: "11vh",
      }}
      onClick={onClose}
    >
      <div
        className="casy-dialog"
        data-state={state}
        onClick={(e) => e.stopPropagation()}
        style={{
          width: "min(660px, 92vw)",
          background: "var(--c-bg-elevated)",
          border: "1px solid var(--c-border-strong)",
          borderRadius: 14,
          boxShadow: "var(--c-shadow-pop)",
          overflow: "hidden",
        }}
      >
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 10,
            padding: "12px 16px",
            borderBottom: "1px solid var(--c-border-light)",
          }}
        >
          <Search size={16} style={{ color: "var(--c-primary)" }} />
          <input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={handleInputKeyDown}
            placeholder="快速跳转：搜案号、案由、节点、证据、公证书、皮肤名或问 AI（↑↓ 选择，Enter 执行）"
            style={{
              flex: 1,
              border: 0,
              outline: 0,
              background: "transparent",
              color: "var(--c-text)",
              fontSize: 14,
            }}
          />
          <span className="kbd-cap">↑↓ ⏎</span>
          <span className="kbd-cap">ESC</span>
        </div>

        <div style={{ maxHeight: "58vh", overflowY: "auto", padding: 10, display: "flex", flexDirection: "column", gap: 10 }}>
          {sections.map((sec) => (
            <div key={sec.label}>
              <div style={{ fontSize: 11, fontWeight: 600, color: "var(--c-text-secondary)", padding: "2px 8px 4px" }}>
                {sec.label}
              </div>
              {sec.items.map(({ row, flatIdx }) => {
                const isSelected = flatIdx === selectedIndex;
                return (
                  <button
                    key={row.key}
                    ref={(el) => {
                      rowRefs.current[flatIdx] = el;
                    }}
                    type="button"
                    className={`ui-hairline-row ${isSelected ? "is-selected" : ""}`}
                    style={{
                      width: "100%",
                      border: isSelected ? "1px solid var(--c-border-strong)" : "1px solid transparent",
                      background: isSelected
                        ? "var(--c-bg-selected)"
                        : row.highlight
                        ? "var(--c-primary-light)"
                        : "transparent",
                      cursor: "pointer",
                      borderRadius: 7,
                      textAlign: "left",
                    }}
                    onMouseEnter={() => setSelectedIndex(flatIdx)}
                    onClick={row.onExecute}
                  >
                    <span style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}>
                      {row.icon}
                      {row.title}
                    </span>
                    {row.subtitle && (
                      <span className="font-mono-code" style={{ fontSize: 11.5, color: "var(--c-text-secondary)", flexShrink: 0 }}>
                        {row.subtitle}
                      </span>
                    )}
                    {row.shortcut && <span className="kbd-cap">{row.shortcut}</span>}
                  </button>
                );
              })}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
};
