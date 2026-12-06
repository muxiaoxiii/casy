import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  BookOpenText,
  CalendarClock,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  ClipboardList,
  DownloadCloud,
  FlaskConical,
  FolderOpenDot,
  ListPlus,
  Mail,
  Moon,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
  Square,
  Sunrise,
  Trash2,
} from "lucide-react";
import { OmniComposer } from "../components/OmniComposer";
import type { TaskCreatePreset } from "../components/TaskCreateModal";
import {
  CustomSelect,
  DeadlineChip,
  EffortFootprint,
  NodeNatureBadge,
} from "../components/ui/Primitives";
import { api, localTodayYmd } from "../lib/ipc";
import { isImeComposing } from "../lib/keyboard";
import {
  addCalendarDays,
  formatShortCaseName,
  formatSmartNodeDate,
  getWeekdayCn,
  isNodeClosed,
  isWaitingOfficial,
  isWbsL1,
} from "../lib/nodeSemantics";
import { playCheckChime } from "../lib/sound";
import type {
  DashboardData,
  DossierEntry,
  DossierSummary,
  Matter,
  MatterProcedureBundle,
  NodeItem,
  QuickTodo,
  TodayRhythm,
} from "../lib/types";

export interface ReportsOpenPreset {
  tab?: "pro" | "keepsake";
  personalKind?: "morning" | "evening" | "todo" | "weekly";
  preselectedMatterCodes?: string[];
  preselectedNodeCodes?: string[];
}

interface Props {
  data: DashboardData | null;
  rhythm: TodayRhythm | null;
  matters: Matter[];
  nodes: NodeItem[];
  dossierEntries: DossierEntry[];
  dossierSummary?: DossierSummary | null;
  procedureBundles?: Record<string, MatterProcedureBundle>;
  bootError?: string | null;
  sandboxMode?: boolean;
  seedingDemo?: boolean;
  onSeedDemoData?: () => void;
  onRefresh: () => void;
  onMutated: () => void;
  onOpenMatter: (matterCode: string) => void;
  onJumpToDossier: (matterCode: string) => void;
  onInspectNode: (nodeCode: string) => void;
  onCompleteNode: (node: NodeItem, note?: string) => void;
  onOpenQuickCapture: (matterCode?: string) => void;
  onOpenCaseIntake?: (seedText?: string) => void;
  onOpenTaskCreate: (preset?: TaskCreatePreset) => void;
  onOpenReports: (preset: ReportsOpenPreset) => void;
  onOpenPocket: (paths?: string[], matterCode?: string, note?: string) => void;
  onPullFromFeishu?: () => void;
  onSubmittedCourtSms: (rawSms: string) => Promise<void>;
  onAskAi: (prompt: string, matterCode?: string) => void;
  onTriggerSeal: (
    title: string,
    subtitle?: string,
    tone?: "oxblood" | "gold",
    undo?: { label?: string; onUndo: () => void }
  ) => void;
}

function getGreeting(): string {
  const hr = new Date().getHours();
  if (hr < 11) return "早安。全景排期与今日待办已就绪，核心绝限与客户待确认项按人类语言直观排布。";
  if (hr < 14) return "午间稳步推进。紧迫截点、随手待办与晨晚报手账均在同一视线内。";
  if (hr < 18) return "下午聚焦攻克临期节点与待客户拍板项，完成事项将自动汇入今晚复盘。";
  return "夜色沉静。今日推进的每一份案件节点与随手待办，皆可一键沉淀为晚报与周末手账。";
}

const INLINE_STATUS_OPTIONS = ["未开始", "进行中", "待客户确认", "待召开", "待核验", "已完成"] as const;

export const TodayView: React.FC<Props> = ({
  data,
  rhythm,
  matters,
  nodes,
  bootError,
  sandboxMode,
  seedingDemo,
  onSeedDemoData,
  onRefresh,
  onMutated,
  onOpenMatter,
  onJumpToDossier,
  onInspectNode,
  onCompleteNode,
  onOpenCaseIntake,
  onOpenTaskCreate,
  onOpenReports,
  onOpenPocket,
  onPullFromFeishu,
  onSubmittedCourtSms,
  onAskAi,
  onTriggerSeal,
}) => {
  const today = data?.today || rhythm?.dateYmd || localTodayYmd();
  const tomorrow = useMemo(() => addCalendarDays(today, 1), [today]);
  const isMorningDefault = new Date().getHours() < 14;

  const [focusScope, setFocusScope] = useState<"all" | "urgent_now" | "near7" | "client">("all");
  const [searchText, setSearchText] = useState("");
  const [showAllCasesDrawer, setShowAllCasesDrawer] = useState(false);

  // Quick Todos state
  const [todoInput, setTodoInput] = useState("");
  const [todoMatterCode, setTodoMatterCode] = useState("");
  const [todoDueDate, setTodoDueDate] = useState(today);
  const [todoFilter, setTodoFilter] = useState<"open" | "all" | "done">("open");
  const [todos, setTodos] = useState<QuickTodo[]>(rhythm?.quickTodos ?? []);
  const [addingTodo, setAddingTodo] = useState(false);

  // Morning / Evening briefing card state
  const [briefMode, setBriefMode] = useState<"morning" | "evening">(
    isMorningDefault ? "morning" : "evening"
  );
  const [morningNote, setMorningNote] = useState("");
  const [eveningNote, setEveningNote] = useState("");
  const [savingNote, setSavingNote] = useState(false);

  const loadTodos = useCallback(() => {
    api
      .quickTodoList(true)
      .then(setTodos)
      .catch(() => {
        if (rhythm?.quickTodos) setTodos(rhythm.quickTodos);
      });
  }, [rhythm?.quickTodos]);

  useEffect(() => {
    loadTodos();
  }, [loadTodos, nodes]);

  useEffect(() => {
    let active = true;
    api
      .loadJournalNote("morning", today)
      .then((n) => {
        if (active && n?.noteText) setMorningNote(n.noteText);
      })
      .catch(() => {});
    api
      .loadJournalNote("evening", today)
      .then((n) => {
        if (active && n?.noteText) setEveningNote(n.noteText);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [today]);

  const matterByCode = useMemo(() => {
    const map = new Map<string, Matter>();
    for (const m of matters) map.set(m.matterCode, m);
    return map;
  }, [matters]);

  const openActionNodes = useMemo(() => {
    return nodes
      .filter((n) => !isNodeClosed(n.status) && !isWbsL1(n))
      .slice()
      .sort((a, b) => {
        const wa = isWaitingOfficial(a) ? 1 : 0;
        const wb = isWaitingOfficial(b) ? 1 : 0;
        if (wa !== wb) return wa - wb;
        const da = a.dueDate || "9999-99-99";
        const db = b.dueDate || "9999-99-99";
        if (da !== db) return da.localeCompare(db);
        return a.sortOrder - b.sortOrder;
      });
  }, [nodes]);

  const overdueOrTodayNodes = useMemo(
    () =>
      openActionNodes.filter(
        (n) => !isWaitingOfficial(n) && n.dueDate && (n.isOverdue || (n.daysRemaining ?? 99) <= 0)
      ),
    [openActionNodes]
  );

  const near7dNodes = useMemo(
    () =>
      openActionNodes.filter(
        (n) =>
          !isWaitingOfficial(n) &&
          n.dueDate &&
          (n.daysRemaining ?? 99) <= 7
      ),
    [openActionNodes]
  );

  const clientGateNodes = useMemo(
    () =>
      openActionNodes.filter(
        (n) =>
          n.status === "待客户确认" ||
          n.nodeKind === "待客户决策" ||
          n.nodeKind === "待澄清事项"
      ),
    [openActionNodes]
  );

  const visibleStreamNodes = useMemo(() => {
    const q = searchText.trim().toLowerCase();
    return openActionNodes.filter((n) => {
      if (focusScope === "urgent_now") {
        if (isWaitingOfficial(n) || !n.dueDate || (n.daysRemaining ?? 99) > 3) return false;
      } else if (focusScope === "near7") {
        if (isWaitingOfficial(n) || !n.dueDate || (n.daysRemaining ?? 99) > 7) return false;
      } else if (focusScope === "client") {
        if (
          n.status !== "待客户确认" &&
          n.nodeKind !== "待客户决策" &&
          n.nodeKind !== "待澄清事项"
        ) {
          return false;
        }
      }
      if (!q) return true;
      const m = matterByCode.get(n.matterCode);
      const hay = `${n.title} ${n.matterCode} ${n.clientGroup} ${m?.title ?? ""} ${n.nextAction}`.toLowerCase();
      return hay.includes(q);
    });
  }, [openActionNodes, focusScope, searchText, matterByCode]);

  const spotlightNode = visibleStreamNodes[0] ?? openActionNodes[0] ?? null;

  const urgent3dGroup = useMemo(
    () =>
      visibleStreamNodes.filter(
        (n) =>
          n.nodeCode !== spotlightNode?.nodeCode &&
          !isWaitingOfficial(n) &&
          Boolean(n.dueDate) &&
          (n.daysRemaining ?? 99) <= 3
      ),
    [visibleStreamNodes, spotlightNode?.nodeCode]
  );

  const near14dGroup = useMemo(
    () =>
      visibleStreamNodes.filter(
        (n) =>
          n.nodeCode !== spotlightNode?.nodeCode &&
          !isWaitingOfficial(n) &&
          Boolean(n.dueDate) &&
          (n.daysRemaining ?? 99) > 3 &&
          (n.daysRemaining ?? 99) <= 14
      ),
    [visibleStreamNodes, spotlightNode?.nodeCode]
  );

  const clientFollowGroup = useMemo(
    () =>
      visibleStreamNodes.filter(
        (n) =>
          n.nodeCode !== spotlightNode?.nodeCode &&
          !urgent3dGroup.some((u) => u.nodeCode === n.nodeCode) &&
          !near14dGroup.some((u) => u.nodeCode === n.nodeCode) &&
          (n.status === "待客户确认" || n.nodeKind === "待客户决策" || n.nodeKind === "待澄清事项")
      ),
    [visibleStreamNodes, spotlightNode?.nodeCode, urgent3dGroup, near14dGroup]
  );

  const openTodos = useMemo(() => todos.filter((t) => !t.done), [todos]);
  const doneTodayTodos = useMemo(
    () => todos.filter((t) => t.done && t.completedAt.startsWith(today)),
    [todos, today]
  );
  const filteredTodos = useMemo(() => {
    if (todoFilter === "open") return openTodos;
    if (todoFilter === "done") return todos.filter((t) => t.done);
    return todos;
  }, [todos, openTodos, todoFilter]);

  const nodesDoneToday = useMemo(
    () =>
      nodes.filter(
        (n) =>
          isNodeClosed(n.status) &&
          (n.updatedAt.startsWith(today) || n.finalSubmitNote.includes(today.slice(5)))
      ),
    [nodes, today]
  );

  const tomorrowNodes = useMemo(
    () =>
      openActionNodes.filter(
        (n) => n.dueDate && (n.dueDate === tomorrow || ((n.daysRemaining ?? 99) >= 1 && (n.daysRemaining ?? 99) <= 3))
      ),
    [openActionNodes, tomorrow]
  );

  const handleQuickStatus = async (node: NodeItem, status: string) => {
    try {
      const prevStatus = node.status;
      await api.updateNode(node.nodeCode, { status });
      onMutated();
      onTriggerSeal(`状态已切换为「${status}」`, node.title, "gold", {
        label: "撤回状态",
        onUndo: async () => {
          await api.updateNode(node.nodeCode, { status: prevStatus });
          onMutated();
        },
      });
    } catch (e) {
      onTriggerSeal("状态切换失败", String(e), "oxblood");
    }
  };

  const handleAddTodo = async () => {
    const clean = todoInput.trim();
    if (!clean || addingTodo) return;
    setAddingTodo(true);
    try {
      const created = await api.quickTodoCreate(clean, todoMatterCode || undefined, todoDueDate || undefined);
      setTodos((prev) => [created, ...prev]);
      setTodoInput("");
      playCheckChime();
    } catch (e) {
      onTriggerSeal("添加待办失败", String(e), "oxblood");
    } finally {
      setAddingTodo(false);
    }
  };

  const handleToggleTodo = async (todo: QuickTodo) => {
    try {
      const updated = await api.quickTodoToggle(todo.id, !todo.done);
      setTodos((prev) => prev.map((t) => (t.id === updated.id ? updated : t)));
      if (updated.done) playCheckChime();
    } catch (e) {
      onTriggerSeal("更新待办失败", String(e), "oxblood");
    }
  };

  const handleDeleteTodo = async (id: number) => {
    try {
      await api.quickTodoDelete(id);
      setTodos((prev) => prev.filter((t) => t.id !== id));
    } catch (e) {
      onTriggerSeal("删除待办失败", String(e), "oxblood");
    }
  };

  const handleSaveBriefNote = async (kind: "morning" | "evening") => {
    setSavingNote(true);
    try {
      const text = kind === "morning" ? morningNote : eveningNote;
      await api.saveJournalNote(kind, today, kind === "morning" ? "聚焦推进" : "晚间复盘", text);
      onTriggerSeal(
        kind === "morning" ? "今日晨报规划已保存" : "今日晚报复盘已保存",
        `${today} · 已同步入典藏手账生成器`,
        "gold"
      );
    } catch (e) {
      onTriggerSeal("保存手记失败", String(e), "oxblood");
    } finally {
      setSavingNote(false);
    }
  };

  const renderNodeRow = (n: NodeItem) => {
    const matter = matterByCode.get(n.matterCode);
    const shortCase = matter
      ? formatShortCaseName(matter)
      : `${n.clientGroup ? `${n.clientGroup} · ` : ""}${n.matterTitle || n.matterCode}`;
    const sd = formatSmartNodeDate(n);
    return (
      <div
        key={n.nodeCode}
        style={{
          padding: "10px 12px",
          borderRadius: 10,
          background: "var(--c-bg-page)",
          border: "1px solid var(--c-border-light)",
          display: "flex",
          alignItems: "flex-start",
          justifyContent: "space-between",
          gap: 10,
        }}
      >
        <div
          style={{ minWidth: 0, flex: 1, cursor: "pointer" }}
          onClick={() => onInspectNode(n.nodeCode)}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", marginBottom: 4 }}>
            <span
              style={{
                fontSize: 11.5,
                fontWeight: 700,
                padding: "1px 7px",
                borderRadius: 99,
                background: "color-mix(in srgb, var(--c-primary) 11%, transparent)",
                color: "var(--c-primary)",
              }}
            >
              {shortCase}
            </span>
            <NodeNatureBadge node={n} />
            <DeadlineChip
              daysRemaining={n.daysRemaining}
              status={n.status}
              needsReview={n.needsReview}
              dateCertainty={n.dateCertainty}
              dueDate={n.dueDate}
              windowLabel={n.windowLabel}
            />
            <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
              {sd.primaryLabel}
            </span>
          </div>
          <div style={{ fontSize: 13.5, fontWeight: 700, color: "var(--c-text-heading)", lineHeight: 1.4 }}>
            {n.title}
          </div>
          {n.nextAction && (
            <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginTop: 2, lineHeight: 1.4 }}>
              下一步：{n.nextAction}
            </div>
          )}
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 5, flexShrink: 0 }}>
          <select
            value={n.status}
            onChange={(e) => void handleQuickStatus(n, e.target.value)}
            onClick={(e) => e.stopPropagation()}
            aria-label="切换状态"
            style={{
              fontSize: 11.5,
              padding: "4px 6px",
              borderRadius: 7,
              border: "1px solid var(--c-border)",
              background: "var(--c-bg-elevated)",
              color: "var(--c-text)",
              cursor: "pointer",
            }}
          >
            {INLINE_STATUS_OPTIONS.map((st) => (
              <option key={st} value={st}>
                {st}
              </option>
            ))}
          </select>
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "4px 9px" }}
            onClick={() => onCompleteNode(n, `${today} 首页直接办结`)}
            title="一键盖章办结（支持撤销）"
          >
            <Check size={12} /> 办结
          </button>
        </div>
      </div>
    );
  };

  // Empty state if DB has zero matters
  if (matters.length === 0) {
    return (
      <div className="ui-card" style={{ padding: 28, display: "flex", flexDirection: "column", gap: 14 }}>
        <div style={{ fontSize: 20, fontWeight: 700, color: "var(--c-text-heading)" }}>
          {sandboxMode ? "当前沙盒工作台暂无演示数据" : "尚未检测到本地案件台账"}
        </div>
        {bootError && (
          <div style={{ fontSize: 12.5, color: "var(--c-danger)" }}>{bootError}</div>
        )}
        <div style={{ display: "flex", gap: 10, flexWrap: "wrap" }}>
          {sandboxMode && onSeedDemoData && (
            <button type="button" className="btn-primary" disabled={seedingDemo} onClick={onSeedDemoData}>
              <FlaskConical size={14} /> {seedingDemo ? "正在生成沙盒四轨数据…" : "载入四轨演示台账"}
            </button>
          )}
          {onPullFromFeishu && !sandboxMode && (
            <button type="button" className="btn-primary" onClick={onPullFromFeishu}>
              <DownloadCloud size={14} /> 从飞书拉取台账
            </button>
          )}
          {onOpenCaseIntake && (
            <button type="button" className="btn-secondary" onClick={() => onOpenCaseIntake("")}>
              + 新建立案
            </button>
          )}
          <button type="button" className="btn-secondary" onClick={onRefresh}>
            <RefreshCw size={14} /> 重试
          </button>
        </div>
      </div>
    );
  }

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
      {/* Header Command Strip */}
      <div
        className="ui-card paper-grain-surface"
        style={{
          padding: "16px 20px",
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 16,
          flexWrap: "wrap",
        }}
      >
        <div style={{ display: "flex", flexDirection: "column", gap: 5, minWidth: 260, flex: 1 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
            <h1 className="font-serif-sc" style={{ margin: 0, fontSize: 22, fontWeight: 700, color: "var(--c-text-heading)" }}>
              {today} {getWeekdayCn(today)}
            </h1>
            {overdueOrTodayNodes.length > 0 && (
              <span className="dl-chip dl-chip--r1" style={{ fontSize: 11.5 }}>
                🔥 {overdueOrTodayNodes.length} 项今日或已逾期必办
              </span>
            )}
            <span className="dl-chip dl-chip--r4" style={{ fontSize: 11.5 }}>
              在办 {matters.length} 宗 · 待办 {openTodos.length} 项
            </span>
          </div>
          <div style={{ fontSize: 13, color: "var(--c-text-secondary)", lineHeight: 1.5 }}>
            {getGreeting()}
          </div>
          {rhythm?.footprint28d && rhythm.footprint28d.length > 0 && (
            <div style={{ marginTop: 4 }}>
              <EffortFootprint cells={rhythm.footprint28d} />
            </div>
          )}
        </div>

        {/* Direct Creation & Personal Report Action Buttons */}
        <div style={{ display: "flex", flexDirection: "column", alignItems: "flex-end", gap: 8 }}>
          <div style={{ display: "flex", gap: 7, flexWrap: "wrap", justifyContent: "flex-end" }}>
            <button
              type="button"
              className="btn-primary"
              onClick={() => onOpenTaskCreate({ mode: "single" })}
              title="结构化新建单条或多案同步任务 (⌘N)"
            >
              <ListPlus size={14} /> + 新建任务
            </button>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => onOpenTaskCreate({ mode: "extract" })}
              title="直接粘贴中英文工作邮件或会议纪要，一键拆解成多条案件排期"
            >
              <Mail size={14} /> 粘贴邮件拆多条任务
            </button>
            <button
              type="button"
              className="btn-secondary"
              style={{
                borderColor: "var(--c-primary)",
                color: "var(--c-primary)",
              }}
              onClick={() =>
                onOpenReports({
                  tab: "keepsake",
                  personalKind: isMorningDefault ? "morning" : "evening",
                })
              }
            >
              {isMorningDefault ? <Sunrise size={14} /> : <Moon size={14} />}
              {isMorningDefault ? "晨间规划 · 晨报" : "晚间总结 · 晚报"}
            </button>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => onOpenReports({ tab: "keepsake", personalKind: "todo" })}
            >
              <ClipboardList size={14} /> 待办专报
            </button>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => onOpenReports({ tab: "keepsake", personalKind: "weekly" })}
            >
              <BookOpenText size={14} /> 周报手账
            </button>
          </div>
        </div>
      </div>

      {/* Quick OmniComposer */}
      <OmniComposer
        matters={matters}
        variant="inline"
        onAttachFiles={(paths) => onOpenPocket(paths)}
        onOpenModalWithFiles={(paths, note) => onOpenPocket(paths, undefined, note)}
        onSubmittedUniversal={() => {
          onMutated();
          loadTodos();
        }}
        onSubmittedCourtSms={onSubmittedCourtSms}
        onOpenNewCaseIntake={onOpenCaseIntake}
        onOpenAiDrawerWithQuery={onAskAi}
        onOpenTaskCreate={onOpenTaskCreate}
      />

      {/* 4 Interactive KPI Filter Strip Cards */}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(4, minmax(150px, 1fr))",
          gap: 10,
        }}
      >
        {[
          {
            id: "urgent_now" as const,
            label: "🔥 3日内与逾期必办",
            value: openActionNodes.filter((n) => !isWaitingOfficial(n) && n.dueDate && (n.daysRemaining ?? 99) <= 3).length,
            sub: overdueOrTodayNodes[0] ? `最近: ${overdueOrTodayNodes[0].title.slice(0, 14)}` : "暂无紧迫逾期",
            active: focusScope === "urgent_now",
            accent: "var(--c-danger)",
          },
          {
            id: "near7" as const,
            label: "⚡ 7日内紧迫推进",
            value: near7dNodes.length,
            sub: "点击仅看未来7日排期",
            active: focusScope === "near7",
            accent: "var(--c-primary)",
          },
          {
            id: "client" as const,
            label: "💬 待客户反馈跟进",
            value: clientGateNodes.length,
            sub: "需要催办或客户拍板",
            active: focusScope === "client",
            accent: "var(--c-waiting)",
          },
          {
            id: "all" as const,
            label: "✅ 随手待办 / 全部视图",
            value: openTodos.length,
            sub: `未完 ${openTodos.length} · 已完今日 ${doneTodayTodos.length}`,
            active: focusScope === "all",
            accent: "var(--c-success)",
          },
        ].map((card) => (
          <button
            key={card.id}
            type="button"
            className="ui-card"
            onClick={() =>
              setFocusScope((prev) => (prev === card.id ? "all" : card.id))
            }
            style={{
              padding: "11px 14px",
              textAlign: "left",
              cursor: "pointer",
              borderColor: card.active ? card.accent : undefined,
              boxShadow: card.active ? `0 0 0 1px ${card.accent}` : undefined,
            }}
          >
            <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", fontWeight: 600 }}>
              {card.label}
            </div>
            <div
              className="tabular-nums font-serif-sc"
              style={{ fontSize: 24, fontWeight: 700, color: card.accent, marginTop: 2 }}
            >
              {card.value}
            </div>
            <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 2, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              {card.sub}
            </div>
          </button>
        ))}
      </div>

      {/* Main 2-Column Asymmetric Command Grid */}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "minmax(0, 1.55fr) minmax(350px, 1fr)",
          gap: 16,
          alignItems: "start",
        }}
      >
        {/* LEFT COLUMN: Spotlight + Human-Readable Action Stream */}
        <div style={{ display: "flex", flexDirection: "column", gap: 14, minWidth: 0 }}>
          {/* Spotlight #1 Card */}
          {spotlightNode && (
            <div
              className="ui-card"
              style={{
                padding: "16px 18px",
                borderLeft: "4px solid var(--c-primary)",
                display: "flex",
                flexDirection: "column",
                gap: 10,
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 10, flexWrap: "wrap" }}>
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <span className="dl-chip dl-chip--r1" style={{ fontSize: 11 }}>
                    🎯 头号聚焦事项
                  </span>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{
                      padding: "2px 8px",
                      fontSize: 12,
                      fontWeight: 700,
                      color: "var(--c-primary)",
                      background: "color-mix(in srgb, var(--c-primary) 10%, transparent)",
                      borderRadius: 99,
                    }}
                    onClick={() => onOpenMatter(spotlightNode.matterCode)}
                  >
                    {(() => {
                      const m = matterByCode.get(spotlightNode.matterCode);
                      return m ? formatShortCaseName(m) : spotlightNode.matterTitle || spotlightNode.matterCode;
                    })()}
                  </button>
                  <DeadlineChip
                    daysRemaining={spotlightNode.daysRemaining}
                    status={spotlightNode.status}
                    needsReview={spotlightNode.needsReview}
                    dateCertainty={spotlightNode.dateCertainty}
                    dueDate={spotlightNode.dueDate}
                    windowLabel={spotlightNode.windowLabel}
                  />
                </div>
                <span className="font-mono-code" style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
                  {formatSmartNodeDate(spotlightNode).primaryLabel}
                </span>
              </div>

              <div
                style={{ fontSize: 17, fontWeight: 700, color: "var(--c-text-heading)", cursor: "pointer", lineHeight: 1.4 }}
                onClick={() => onInspectNode(spotlightNode.nodeCode)}
              >
                {spotlightNode.title}
              </div>

              {spotlightNode.nextAction && (
                <div style={{ fontSize: 12.5, color: "var(--c-text-regular)", lineHeight: 1.55 }}>
                  推进要点：{spotlightNode.nextAction}
                </div>
              )}

              {/* Direct Inline Status Bar + Actions */}
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap", paddingTop: 4, borderTop: "1px dashed var(--c-border-light)" }}>
                <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                  {(["未开始", "进行中", "待客户确认", "待召开", "待核验"] as const).map((st) => {
                    const active = spotlightNode.status === st;
                    return (
                      <button
                        key={st}
                        type="button"
                        className={active ? "pill-btn is-active" : "pill-btn"}
                        style={{ fontSize: 11, padding: "2px 8px" }}
                        onClick={() => void handleQuickStatus(spotlightNode, st)}
                      >
                        {st}
                      </button>
                    );
                  })}
                </div>
                <div style={{ display: "flex", gap: 6 }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5 }}
                    onClick={() => onAskAi(`请针对「${spotlightNode.title}」（${spotlightNode.matterCode}）给出今天可直接发出的推进动作或文书框架。`, spotlightNode.matterCode)}
                  >
                    <Sparkles size={12} /> AI 助写
                  </button>
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ fontSize: 12 }}
                    onClick={() => onCompleteNode(spotlightNode, `${today} 头号聚焦办结`)}
                  >
                    <CheckCircle2 size={13} /> 立即办结
                  </button>
                </div>
              </div>
            </div>
          )}

          {/* Filter & Search Bar for Action Stream */}
          <div className="ui-card" style={{ padding: "12px 14px", display: "flex", flexDirection: "column", gap: 12 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                <strong style={{ fontSize: 14, color: "var(--c-text-heading)" }}>近期紧迫推进清单</strong>
                <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                  ({visibleStreamNodes.length} 项在途)
                </span>
              </div>
              <div style={{ position: "relative", minWidth: 200 }}>
                <Search size={13} style={{ position: "absolute", left: 9, top: "50%", transform: "translateY(-50%)", color: "var(--c-text-secondary)" }} />
                <input
                  className="input-token"
                  style={{ paddingLeft: 28, fontSize: 12, width: "100%" }}
                  placeholder="搜客户、案名、任务或要点..."
                  value={searchText}
                  onChange={(e) => setSearchText(e.target.value)}
                />
              </div>
            </div>

            {urgent3dGroup.length > 0 && (
              <div style={{ display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-danger)" }}>
                  🔥 逾期与 3 日内硬截点 ({urgent3dGroup.length})
                </div>
                {urgent3dGroup.map(renderNodeRow)}
              </div>
            )}

            {near14dGroup.length > 0 && (
              <div style={{ display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-primary)" }}>
                  📅 近 14 日重要排期 ({near14dGroup.length})
                </div>
                {near14dGroup.slice(0, 12).map(renderNodeRow)}
              </div>
            )}

            {clientFollowGroup.length > 0 && (
              <div style={{ display: "flex", flexDirection: "column", gap: 7 }}>
                <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-waiting)" }}>
                  💬 待客户反馈与外部协同 ({clientFollowGroup.length})
                </div>
                {clientFollowGroup.slice(0, 10).map(renderNodeRow)}
              </div>
            )}

            {urgent3dGroup.length === 0 && near14dGroup.length === 0 && clientFollowGroup.length === 0 && (
              <div style={{ fontSize: 12.5, color: "var(--c-text-secondary)", padding: "8px 0" }}>
                当前筛选下无额外待推进节点；你可在下方查看其余远期排期或右侧随手待办。
              </div>
            )}

            {/* Collapsible Matter Stage Overview */}
            <div style={{ borderTop: "1px solid var(--c-border-light)", paddingTop: 10 }}>
              <button
                type="button"
                className="btn-ghost"
                style={{ width: "100%", justifyContent: "space-between", padding: "4px 6px", fontSize: 12.5, fontWeight: 700 }}
                onClick={() => setShowAllCasesDrawer((v) => !v)}
              >
                <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                  {showAllCasesDrawer ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                  在办案件全景阶段速览 ({matters.length} 宗)
                </span>
                <span style={{ fontSize: 11, color: "var(--c-text-secondary)", fontWeight: 500 }}>
                  按人类客户名展示最新进展
                </span>
              </button>
              {showAllCasesDrawer && (
                <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(260px, 1fr))", gap: 8, marginTop: 8 }}>
                  {matters.map((m) => (
                    <div
                      key={m.matterCode}
                      style={{
                        padding: "9px 11px",
                        borderRadius: 9,
                        background: "var(--c-bg-page)",
                        border: "1px solid var(--c-border-light)",
                        display: "flex",
                        flexDirection: "column",
                        gap: 4,
                      }}
                    >
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 0, fontWeight: 700, fontSize: 12.5, color: "var(--c-primary)", textAlign: "left" }}
                          onClick={() => onOpenMatter(m.matterCode)}
                        >
                          {formatShortCaseName(m)}
                        </button>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 2, fontSize: 11 }}
                          onClick={() => onJumpToDossier(m.matterCode)}
                          title="打开本案卷宗"
                        >
                          <FolderOpenDot size={12} />
                        </button>
                      </div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", lineHeight: 1.4 }}>
                        {m.stageSummary || m.nearestNodeTitle || "持续推进中"}
                      </div>
                      {m.nearestDueDate && (
                        <div className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-primary)" }}>
                          下一节点: {m.nearestDueDate} {m.nearestNodeTitle ? `· ${m.nearestNodeTitle}` : ""}
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>

        {/* RIGHT COLUMN: Always-Visible Quick Todo Checklist + Morning/Evening Brief Card */}
        <div style={{ display: "flex", flexDirection: "column", gap: 14, minWidth: 0 }}>
          {/* Card A: Quick Todo Checklist */}
          <div className="ui-card" style={{ padding: "14px 16px", display: "flex", flexDirection: "column", gap: 10 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                <CheckCircle2 size={16} style={{ color: "var(--c-primary)" }} />
                <strong style={{ fontSize: 14.5 }}>今日随手待办</strong>
                <span className="font-mono-code" style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                  {openTodos.length} 未完
                </span>
              </div>
              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() => onOpenReports({ tab: "keepsake", personalKind: "todo" })}
                title="生成今日待办事项专报与打印勾选单"
              >
                <ClipboardList size={12} /> 待办专报
              </button>
            </div>

            {/* Inline Quick-Add Todo */}
            <div style={{ display: "flex", flexDirection: "column", gap: 6, background: "var(--c-bg-page)", padding: 9, borderRadius: 9, border: "1px solid var(--c-border-light)" }}>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="input-token"
                  style={{ flex: 1, fontSize: 12.5 }}
                  placeholder="记一条随手待办（回车立即加入清单）…"
                  value={todoInput}
                  onChange={(e) => setTodoInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (isImeComposing(e)) return;
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handleAddTodo();
                    }
                  }}
                />
                <button
                  type="button"
                  className="btn-primary"
                  style={{ fontSize: 12, padding: "0 12px" }}
                  disabled={addingTodo || !todoInput.trim()}
                  onClick={() => void handleAddTodo()}
                >
                  <Plus size={13} /> 添加
                </button>
              </div>
              <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                <CustomSelect
                  compact
                  width={185}
                  value={todoMatterCode}
                  onChange={setTodoMatterCode}
                  options={[
                    { value: "", label: "不关联案件（个人待办）" },
                    ...matters.map((m) => ({
                      value: m.matterCode,
                      label: formatShortCaseName(m),
                      sublabel: m.matterCode,
                    })),
                  ]}
                />
                <input
                  type="date"
                  className="input-token font-mono-code"
                  style={{ fontSize: 11.5, width: 128 }}
                  value={todoDueDate}
                  onChange={(e) => setTodoDueDate(e.target.value)}
                />
              </div>
            </div>

            {/* Todo Filter Tabs */}
            <div style={{ display: "flex", gap: 4 }}>
              {(
                [
                  { id: "open", label: `未完成 (${openTodos.length})` },
                  { id: "done", label: `已办 (${todos.filter((t) => t.done).length})` },
                  { id: "all", label: `全部 (${todos.length})` },
                ] as const
              ).map((tab) => (
                <button
                  key={tab.id}
                  type="button"
                  className={todoFilter === tab.id ? "pill-btn is-active" : "pill-btn"}
                  style={{ fontSize: 11, padding: "2px 9px" }}
                  onClick={() => setTodoFilter(tab.id)}
                >
                  {tab.label}
                </button>
              ))}
            </div>

            {/* Todo Checklist Items */}
            <div style={{ display: "flex", flexDirection: "column", gap: 6, maxHeight: 320, overflowY: "auto" }}>
              {filteredTodos.length === 0 ? (
                <div style={{ fontSize: 12, color: "var(--c-text-secondary)", padding: "12px 4px", textAlign: "center" }}>
                  当前无匹配待办事项
                </div>
              ) : (
                filteredTodos.map((t) => {
                  const m = t.matterCode ? matterByCode.get(t.matterCode) : undefined;
                  return (
                    <div
                      key={t.id}
                      style={{
                        padding: "7px 9px",
                        borderRadius: 8,
                        background: "var(--c-bg-page)",
                        border: "1px solid var(--c-border-light)",
                        display: "flex",
                        alignItems: "flex-start",
                        justifyContent: "space-between",
                        gap: 8,
                        opacity: t.done ? 0.65 : 1,
                      }}
                    >
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: 2, marginTop: 1, color: t.done ? "var(--c-success)" : "var(--c-text-secondary)" }}
                        onClick={() => void handleToggleTodo(t)}
                        title={t.done ? "标为未完" : "打勾完成"}
                      >
                        {t.done ? <CheckCircle2 size={15} /> : <Square size={15} />}
                      </button>
                      <div style={{ flex: 1, minWidth: 0 }}>
                        <div
                          style={{
                            fontSize: 12.5,
                            fontWeight: 600,
                            textDecoration: t.done ? "line-through" : undefined,
                            lineHeight: 1.4,
                          }}
                        >
                          {t.title}
                        </div>
                        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 2, fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                          {m && <span style={{ color: "var(--c-primary)", fontWeight: 600 }}>{formatShortCaseName(m)}</span>}
                          {!m && t.matterCode && <span>{t.matterCode}</span>}
                          {t.dueDate && <span className="font-mono-code">截止 {t.dueDate}</span>}
                        </div>
                      </div>
                      <div style={{ display: "flex", gap: 2, flexShrink: 0 }}>
                        {!t.done && (
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: "2px 6px", fontSize: 10.5, color: "var(--c-primary)" }}
                            onClick={() =>
                              onOpenTaskCreate({
                                mode: "single",
                                matterCodes: t.matterCode ? [t.matterCode] : undefined,
                                dueDate: t.dueDate || undefined,
                                initialText: t.title,
                              })
                            }
                            title="升格为正式案件排期节点"
                          >
                            <CalendarClock size={12} /> 升格
                          </button>
                        )}
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 3, color: "var(--c-text-secondary)" }}
                          onClick={() => void handleDeleteTodo(t.id)}
                          title="删除"
                        >
                          <Trash2 size={12} />
                        </button>
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          </div>

          {/* Card B: Live Morning / Evening Brief Card */}
          <div className="ui-card" style={{ padding: "14px 16px", display: "flex", flexDirection: "column", gap: 10 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <div style={{ display: "inline-flex", background: "var(--c-bg-subtle)", padding: 3, borderRadius: 9 }}>
                <button
                  type="button"
                  onClick={() => setBriefMode("morning")}
                  style={{
                    border: 0,
                    borderRadius: 7,
                    padding: "4px 10px",
                    fontSize: 12,
                    fontWeight: briefMode === "morning" ? 700 : 500,
                    cursor: "pointer",
                    background: briefMode === "morning" ? "var(--c-bg-elevated)" : "transparent",
                    color: briefMode === "morning" ? "var(--c-primary)" : "var(--c-text-secondary)",
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 5,
                  }}
                >
                  <Sunrise size={13} /> 晨报 · 今日规划
                </button>
                <button
                  type="button"
                  onClick={() => setBriefMode("evening")}
                  style={{
                    border: 0,
                    borderRadius: 7,
                    padding: "4px 10px",
                    fontSize: 12,
                    fontWeight: briefMode === "evening" ? 700 : 500,
                    cursor: "pointer",
                    background: briefMode === "evening" ? "var(--c-bg-elevated)" : "transparent",
                    color: briefMode === "evening" ? "var(--c-primary)" : "var(--c-text-secondary)",
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 5,
                  }}
                >
                  <Moon size={13} /> 晚报 · 总结与明日
                </button>
              </div>

              <button
                type="button"
                className="btn-secondary"
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() =>
                  onOpenReports({ tab: "keepsake", personalKind: briefMode })
                }
              >
                <BookOpenText size={12} /> 36款典藏手账 ↗
              </button>
            </div>

            {briefMode === "morning" ? (
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                <div style={{ fontSize: 12, fontWeight: 700, color: "var(--c-text-heading)" }}>
                  今日焦点规划（共 {overdueOrTodayNodes.length + near7dNodes.length} 项重点排期 · {openTodos.length} 条待办）
                </div>
                <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                  {openActionNodes.slice(0, 3).map((n) => {
                    const m = matterByCode.get(n.matterCode);
                    return (
                      <div
                        key={n.nodeCode}
                        style={{
                          fontSize: 12,
                          padding: "5px 8px",
                          borderRadius: 7,
                          background: "var(--c-bg-page)",
                          display: "flex",
                          justifyContent: "space-between",
                          gap: 8,
                        }}
                      >
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          <strong>{m ? formatShortCaseName(m) : n.matterCode}</strong> · {n.title}
                        </span>
                        <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-primary)", flexShrink: 0 }}>
                          {n.dueDate || "待定"}
                        </span>
                      </div>
                    );
                  })}
                </div>
                <textarea
                  className="input-token"
                  rows={3}
                  style={{ fontSize: 12, resize: "vertical" }}
                  placeholder="写下今日晨间作战重心、客户沟通重点或开庭提醒…"
                  value={morningNote}
                  onChange={(e) => setMorningNote(e.target.value)}
                />
                <div style={{ display: "flex", justifyContent: "flex-end" }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5 }}
                    disabled={savingNote}
                    onClick={() => void handleSaveBriefNote("morning")}
                  >
                    保存今日晨报规划
                  </button>
                </div>
              </div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                <div style={{ padding: "8px 10px", borderRadius: 8, background: "var(--c-bg-page)", border: "1px solid var(--c-border-light)" }}>
                  <div style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-success)", marginBottom: 4 }}>
                    ✅ 今日战果汇总（办结 {nodesDoneToday.length} 项节点 · 完成 {doneTodayTodos.length} 条待办）
                  </div>
                  {nodesDoneToday.length === 0 && doneTodayTodos.length === 0 ? (
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>今日尚无已打勾办结记录，完成任意节点将自动收录。</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 2, fontSize: 11.5 }}>
                      {nodesDoneToday.slice(0, 4).map((n) => (
                        <div key={n.nodeCode}>· [节点] {n.title}</div>
                      ))}
                      {doneTodayTodos.slice(0, 4).map((t) => (
                        <div key={t.id}>· [待办] {t.title}</div>
                      ))}
                    </div>
                  )}
                </div>

                <div style={{ padding: "8px 10px", borderRadius: 8, background: "var(--c-bg-page)", border: "1px solid var(--c-border-light)" }}>
                  <div style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-primary)", marginBottom: 4 }}>
                    🌅 明日及近 3 日待办预告（{tomorrowNodes.length} 项排期 · {openTodos.length} 条待办）
                  </div>
                  {tomorrowNodes.length === 0 ? (
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>未来 3 日暂无临期硬截点。</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 2, fontSize: 11.5 }}>
                      {tomorrowNodes.slice(0, 4).map((n) => {
                        const m = matterByCode.get(n.matterCode);
                        return (
                          <div key={n.nodeCode} style={{ display: "flex", justifyContent: "space-between", gap: 6 }}>
                            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {m ? formatShortCaseName(m) : n.matterCode} · {n.title}
                            </span>
                            <span className="font-mono-code" style={{ flexShrink: 0 }}>{n.dueDate}</span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>

                <textarea
                  className="input-token"
                  rows={3}
                  style={{ fontSize: 12, resize: "vertical" }}
                  placeholder="记录今晚办案小结、未竟卡点与明日优先安排…"
                  value={eveningNote}
                  onChange={(e) => setEveningNote(e.target.value)}
                />
                <div style={{ display: "flex", justifyContent: "flex-end" }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5 }}
                    disabled={savingNote}
                    onClick={() => void handleSaveBriefNote("evening")}
                  >
                    保存今日晚间复盘
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
