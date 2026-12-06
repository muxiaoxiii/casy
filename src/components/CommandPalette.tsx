import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Briefcase,
  FileDown,
  FileText,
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
} from "lucide-react";
import { LinearPriorityBars, LinearStatusGlyph } from "./ui/Primitives";
import { isImeComposing, useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { CASY_THEMES, type DossierEntry, type Matter, type NodeItem, type ThemeId, type ViewId } from "../lib/types";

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
  onOpenSettings: () => void;
  onOpenAiSettings?: () => void;
  onOpenReportsTab: () => void;
  onOpenScheduleTab?: (tab: "board" | "gantt" | "calendar" | "ledger" | "reports") => void;
  onSelectDossierEntry: (entryId: number) => void;
  onChangeTheme: (t: ThemeId) => void;
  onAskAi: (prompt: string) => void;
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
  onOpenSettings,
  onOpenAiSettings,
  onOpenReportsTab,
  onOpenScheduleTab,
  onSelectDossierEntry,
  onChangeTheme,
  onAskAi,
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

  const results = useMemo(() => {
    const q = query.trim().toLowerCase();
    const matchedMatters = matters
      .filter(
        (m) =>
          !q ||
          `${m.matterCode} ${m.title} ${m.clientGroup} ${m.patentNo} ${m.docketNo} ${m.forum} ${m.parties}`
            .toLowerCase()
            .includes(q)
      )
      .slice(0, 5);
    const matchedNodes = nodes
      .filter(
        (n) =>
          n.status !== "已完成" &&
          (!q || `${n.nodeCode} ${n.title} ${n.matterCode} ${n.windowLabel}`.toLowerCase().includes(q))
      )
      .slice(0, 6);
    const matchedFiles = dossierEntries
      .filter(
        (d) =>
          !q ||
          `${d.originalName} ${d.matterCode} ${d.evidenceNo} ${d.docReferenceNo}`.toLowerCase().includes(q)
      )
      .slice(0, 6);
    const matchedThemes = q
      ? CASY_THEMES.filter((t) => `${t.label} ${t.subtitle}`.toLowerCase().includes(q))
      : [];
    return { matchedMatters, matchedNodes, matchedFiles, matchedThemes };
  }, [query, matters, nodes, dossierEntries]);

  const rows: PaletteRow[] = useMemo(() => {
    const list: PaletteRow[] = [];
    const trimmed = query.trim();

    if (!trimmed) {
      list.push(
        ...(onOpenTaskCreate
          ? [
              {
                key: "act-task-create",
                section: "高频动作",
                icon: <ListPlus size={14} style={{ color: "var(--c-primary)" }} />,
                title: <strong>新建案件任务 / 粘贴邮件一键批量拆多条排期</strong>,
                shortcut: "⌘N",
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
                onExecute: () => {
                  onClose();
                  onOpenTaskCreate("extract");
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
          onExecute: () => {
            onClose();
            onOpenCaseIntake();
          },
        },
        {
          key: "act-reports",
          section: "高频动作",
          icon: <FileDown size={14} style={{ color: "var(--c-primary)" }} />,
          title: <strong>报告 · 手账中心（勾选确认导出 PDF/Excel · 晨晚待办周报 × 36皮肤）</strong>,
          shortcut: "⌘5",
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
                onExecute: () => {
                  onOpenScheduleTab("gantt");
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
          onExecute: () => {
            onNavigateView("cases");
            onClose();
          },
        },
        {
          key: "act-settings",
          section: "高频动作",
          icon: <Settings size={14} style={{ color: "var(--c-primary)" }} />,
          title: <strong>偏好设置 · 皮肤 / AI 模型 / 归档公式 / 剧本库 / 沙盒演练</strong>,
          shortcut: "⌘,",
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
                onExecute: () => {
                  onClose();
                  onOpenAiSettings();
                },
              },
            ]
          : [])
      );
    } else {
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
      list.push({
        key: `node-${n.id}`,
        section: "排期节点（回车直接编辑）",
        icon: (
          <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
            <LinearPriorityBars node={n} size={12} />
            <LinearStatusGlyph status={n.status} size={13} />
            <span className="font-mono-code" style={{ fontSize: 12, color: "var(--c-primary)" }}>
              {n.nodeCode}
            </span>
          </span>
        ),
        title: (
          <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
            {n.title}
          </span>
        ),
        subtitle: n.status === "待通知" ? "待排期窗口" : n.dueDate || "待定",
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
    onOpenCaseIntake,
    onOpenMatter,
    onOpenPocket,
    onOpenReportsTab,
    onOpenScheduleTab,
    onOpenSettings,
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
