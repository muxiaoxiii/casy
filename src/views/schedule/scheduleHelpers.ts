import {
  addCalendarDays,
  isNodeClosed,
  isStatutoryLocked,
  isWaitingOfficial,
} from "../../lib/nodeSemantics.ts";
import type { CaseIntakeDraft, NodeItem } from "../../lib/types.ts";

export interface TaskCreatePresetLike {
  matterCodes?: string[];
  dueDate?: string;
  startDate?: string;
  status?: string;
  initialText?: string;
  mode?: "single" | "extract";
}

export interface StarterMilestonePreview {
  title: string;
  nodeKind: string;
  dateCertainty: string;
  estimatedDate: string;
  ruleSummary: string;
  status: string;
}

/**
 * Checks whether a node's due date is protected as a statutory deadline,
 * hearing/oral trial, or official fixed date.
 */
export function isNodeDateProtected(
  node: Pick<NodeItem, "nodeKind" | "dateCertainty">
): boolean {
  return isStatutoryLocked(node);
}

/**
 * Determines if inline due-date editing should proceed directly or requires
 * explicit user confirmation because the node is statutorily locked.
 */
export function canInlineEditDueDate(
  node: Pick<NodeItem, "nodeKind" | "dateCertainty">,
  overrideConfirmed: boolean
): boolean {
  if (!isNodeDateProtected(node)) return true;
  return overrideConfirmed;
}

/**
 * Guards Gantt dependency violation checks so nodes with empty/unscheduled dates
 * never trigger false-positive red violation lines.
 */
export function isDependencyViolated(
  fromDueDate?: string | null,
  toDueDate?: string | null
): boolean {
  const fromClean = (fromDueDate || "").trim();
  const toClean = (toDueDate || "").trim();
  if (!fromClean || !toClean) return false;
  return fromClean > toClean;
}

/**
 * Filters open, scheduled nodes within 14 days and sorts ascending by dueDate,
 * then daysRemaining, then sortOrder for the Calendar default right-hand agenda.
 */
export function sortCalendarAgendaNodes(nodes: NodeItem[]): NodeItem[] {
  return nodes
    .filter(
      (n) =>
        !isNodeClosed(n.status) &&
        !isWaitingOfficial(n) &&
        (n.daysRemaining ?? 99) <= 14
    )
    .slice()
    .sort((a, b) => {
      const da = a.dueDate || "9999-99-99";
      const db = b.dueDate || "9999-99-99";
      if (da !== db) return da.localeCompare(db);
      const ra = a.daysRemaining ?? 9999;
      const rb = b.daysRemaining ?? 9999;
      if (ra !== rb) return ra - rb;
      return a.sortOrder - b.sortOrder;
    });
}

/**
 * Resolves initial mode and title when opening TaskCreateModal from a preset
 * (e.g., promoting a QuickTodo in TodayView sets mode="single" + initialText).
 */
export function resolveTaskCreateInitialState(
  preset: TaskCreatePresetLike | null | undefined,
  matters: Array<{ matterCode: string }>
): {
  mode: "single" | "extract";
  title: string;
  rawText: string;
  selectedMatters: string[];
  dateCertainty: string;
} {
  const mode: "single" | "extract" =
    preset?.mode ?? (preset?.initialText?.trim() ? "extract" : "single");
  const initialText = preset?.initialText ?? "";
  const title = mode === "single" ? initialText.trim() : "";
  const rawText = mode === "extract" ? initialText : "";
  const defaultMcs = preset?.matterCodes?.filter(Boolean) ?? [];
  const selectedMatters =
    defaultMcs.length > 0
      ? defaultMcs
      : matters[0]?.matterCode
      ? [matters[0].matterCode]
      : [];
  const dateCertainty = preset?.dueDate ? "正式日期" : "客户约定";
  return { mode, title, rawText, selectedMatters, dateCertainty };
}

function addApproxMonths(ymd: string, months: number): string {
  if (!ymd || ymd.length < 10) return "";
  const [y, m, d] = ymd.slice(0, 10).split("-").map(Number);
  if (!y || !m || !d) return "";
  const dt = new Date(Date.UTC(y, m - 1 + months, d));
  if (Number.isNaN(dt.getTime())) return "";
  return dt.toISOString().slice(0, 10);
}

/**
 * Mirrors backend `create_case_intake` starter node generation logic so users
 * see an accurate live preview of starter milestones & statutory rules before commit.
 */
export function computeStarterMilestonesPreview(
  draft: Pick<
    CaseIntakeDraft,
    | "procedureTrack"
    | "subTrack"
    | "ourRole"
    | "hasForeignNoDomicile"
    | "anchorDate"
    | "forum"
    | "createStarterNodes"
  >,
  fallbackTodayYmd: string
): StarterMilestonePreview[] {
  if (!draft.createStarterNodes) return [];
  const anchor = (draft.anchorDate || "").trim() || fallbackTodayYmd;
  const plus3wd = addCalendarDays(anchor, 4);
  const items: StarterMilestonePreview[] = [];

  if (draft.procedureTrack === "civil_litigation") {
    if (draft.ourRole === "被告" || draft.ourRole === "第三人") {
      const days = draft.hasForeignNoDomicile ? 30 : 15;
      items.push({
        title: `答辩期及管辖权异议法定绝限（${draft.hasForeignNoDomicile ? "涉外30日" : "境内15日"}）`,
        nodeKind: "法定期限",
        dateCertainty: "正式日期",
        estimatedDate: addCalendarDays(anchor, days),
        ruleSummary: draft.hasForeignNoDomicile
          ? "涉外无住所 30 日（按国务院节假日顺延）"
          : "民事诉讼法 15 日（按国务院节假日顺延）",
        status: "未开始",
      });
      items.push({
        title: "评估提起专利无效反制及管辖异议方案",
        nodeKind: "内部任务",
        dateCertainty: "内部目标",
        estimatedDate: plus3wd,
        ruleSummary: "起算日 +3 个工作日内控",
        status: "未开始",
      });
    } else {
      items.push({
        title: "确认法院立案受理、缴纳诉讼费及诉中保全评估",
        nodeKind: "内部任务",
        dateCertainty: "内部目标",
        estimatedDate: plus3wd,
        ruleSummary: "立案起算 +3 个工作日内控",
        status: "未开始",
      });
      items.push({
        title: `等待${draft.forum.trim() || "法院"}开庭/证据交换排期通知`,
        nodeKind: "开庭/口审",
        dateCertainty: "待通知",
        estimatedDate: "",
        ruleSummary: "静默等待官方排期",
        status: "待通知",
      });
    }
  } else if (draft.procedureTrack === "admin_ruling") {
    if (draft.ourRole === "请求人") {
      items.push({
        title: "跟进地方知产局立案审查通知（5个工作日）",
        nodeKind: "内部任务",
        dateCertainty: "正式日期",
        estimatedDate: addCalendarDays(anchor, 7),
        ruleSummary: "行政裁决 5 个工作日立案审查",
        status: "未开始",
      });
      items.push({
        title: "专利侵权行政裁决3个月法定审限监控",
        nodeKind: "法定期限",
        dateCertainty: "预计窗口",
        estimatedDate: addApproxMonths(anchor, 3),
        ruleSummary: "自立案起 3 个月法定审结（不服决定 15 日起诉）",
        status: "未开始",
      });
    } else {
      items.push({
        title: "行政裁决被请求人提交答辩书并举证绝限（15日）",
        nodeKind: "法定期限",
        dateCertainty: "正式日期",
        estimatedDate: addCalendarDays(anchor, 15),
        ruleSummary: "被请求人 15 日法定答辩期",
        status: "未开始",
      });
      items.push({
        title: "评估向国知局提专利无效并申请知产局中止行政处理",
        nodeKind: "待客户决策",
        dateCertainty: "内部目标",
        estimatedDate: plus3wd,
        ruleSummary: "起算日 +3 个工作日内控",
        status: "未开始",
      });
    }
  } else if (draft.procedureTrack === "patent_invalidation") {
    const isRequester = draft.ourRole === "请求人";
    items.push({
      title: isRequester
        ? "请求人补充无效理由/新证据法定绝限（1个月）"
        : "专利权人无效转送文件答辩与权要修改绝限（1个月不可延）",
      nodeKind: "法定期限",
      dateCertainty: "正式日期",
      estimatedDate: addApproxMonths(anchor, 1),
      ruleSummary: "《专利法实施细则》1个月答复/补充期（不得延长）",
      status: "未开始",
    });
    items.push({
      title: "等待国知局合议组口头审理通知书（收到后7日交回执）",
      nodeKind: "开庭/口审",
      dateCertainty: "待通知",
      estimatedDate: "",
      ruleSummary: "静默等待口审通知（回执限7日）",
      status: "待通知",
    });
  } else if (draft.procedureTrack === "admin_litigation") {
    if (draft.hasForeignNoDomicile) {
      items.push({
        title: "核办涉外主体资格与授权委托书公证/海牙认证转递",
        nodeKind: "内部任务",
        dateCertainty: "内部目标",
        estimatedDate: plus3wd,
        ruleSummary: "涉外授权手续监控",
        status: "未开始",
      });
    }
    if (draft.ourRole === "第三人" || draft.ourRole === "被告") {
      const days = draft.hasForeignNoDomicile ? 30 : 15;
      items.push({
        title: `行政诉讼第三人/被告答辩意见期限（${days}日）`,
        nodeKind: "法定期限",
        dateCertainty: "正式日期",
        estimatedDate: addCalendarDays(anchor, days),
        ruleSummary: draft.hasForeignNoDomicile
          ? "涉外无住所 30 日答辩期"
          : "行政诉讼 15 日答辩期",
        status: "未开始",
      });
    }
    items.push({
      title: `调阅原${draft.subTrack === "ruling_review" ? "行政裁决" : "专利无效审查"}档案并准备法庭争议焦点预演`,
      nodeKind: "内部任务",
      dateCertainty: "待通知",
      estimatedDate: "",
      ruleSummary:
        draft.subTrack === "ruling_review"
          ? "行政裁决救济 15 日起诉期"
          : "国知局决定救济 3 个月起诉期",
      status: "待通知",
    });
  } else if (draft.procedureTrack === "patent_prosecution") {
    items.push({
      title: "核查官方发文方式（电子无15日邮路）及对比文件分析",
      nodeKind: "内部任务",
      dateCertainty: "内部目标",
      estimatedDate: plus3wd,
      ruleSummary: "2024 电子送达当日计算（无 15 日邮路宽限）",
      status: "未开始",
    });
  } else {
    items.push({
      title: "明确委托范围、样品封存方案与实验室排期",
      nodeKind: "内部任务",
      dateCertainty: "内部目标",
      estimatedDate: plus3wd,
      ruleSummary: "诉前专项 +3 个工作日内控",
      status: "未开始",
    });
  }

  return items;
}

export function sliceBoardColumnCards<T>(
  items: T[],
  colId: string
): { visible: T[]; total: number; limit: number; truncated: boolean } {
  const limit = colId === "done" ? 25 : 80;
  const total = items.length;
  const visible = items.slice(0, limit);
  return { visible, total, limit, truncated: total > limit };
}

export function formatBoardOverflowLabel(total: number, limit: number): string {
  return `仅展示前 ${limit} 项，共 ${total} 项`;
}

export interface NodeInspectorFormFields {
  title: string;
  nodeKind: string;
  dateCertainty: string;
  status: string;
  reviewStatus: string;
  startDate: string;
  dueDate: string;
  dueTime: string;
  windowLabel: string;
  assignee: string;
  nextAction: string;
  progressNote: string;
  sourceRef: string;
  wbsLevel: string;
  parentIdStr: string;
  progressPct: number;
  clientVisible: boolean;
  draftStart: string;
  reviewDate: string;
  sendClientDate: string;
}

export function buildNodeInspectorSnapshot(
  node: Pick<
    NodeItem,
    | "title"
    | "nodeKind"
    | "dateCertainty"
    | "status"
    | "reviewStatus"
    | "startDate"
    | "dueDate"
    | "dueTime"
    | "windowLabel"
    | "assignee"
    | "nextAction"
    | "progressNote"
    | "sourceRef"
    | "wbsLevel"
    | "parentId"
    | "progressPct"
    | "clientVisible"
    | "internalDraftStart"
    | "internalReviewDate"
    | "sendClientDate"
  >
): NodeInspectorFormFields {
  return {
    title: node.title,
    nodeKind: node.nodeKind,
    dateCertainty: node.dateCertainty,
    status: node.status,
    reviewStatus: node.reviewStatus,
    startDate: node.startDate,
    dueDate: node.dueDate,
    dueTime: node.dueTime,
    windowLabel: node.windowLabel,
    assignee: node.assignee,
    nextAction: node.nextAction,
    progressNote: node.progressNote,
    sourceRef: node.sourceRef,
    wbsLevel: node.wbsLevel || "独立节点",
    parentIdStr: node.parentId ? String(node.parentId) : "-1",
    progressPct: node.progressPct ?? 0,
    clientVisible: node.clientVisible,
    draftStart: node.internalDraftStart,
    reviewDate: node.internalReviewDate,
    sendClientDate: node.sendClientDate,
  };
}

export function isNodeInspectorDirty(
  current: NodeInspectorFormFields,
  baseline: NodeInspectorFormFields | null
): boolean {
  if (!baseline) return false;
  return (
    current.title !== baseline.title ||
    current.nodeKind !== baseline.nodeKind ||
    current.dateCertainty !== baseline.dateCertainty ||
    current.status !== baseline.status ||
    current.reviewStatus !== baseline.reviewStatus ||
    current.startDate !== baseline.startDate ||
    current.dueDate !== baseline.dueDate ||
    current.dueTime !== baseline.dueTime ||
    current.windowLabel !== baseline.windowLabel ||
    current.assignee !== baseline.assignee ||
    current.nextAction !== baseline.nextAction ||
    current.progressNote !== baseline.progressNote ||
    current.sourceRef !== baseline.sourceRef ||
    current.wbsLevel !== baseline.wbsLevel ||
    current.parentIdStr !== baseline.parentIdStr ||
    current.progressPct !== baseline.progressPct ||
    current.clientVisible !== baseline.clientVisible ||
    current.draftStart !== baseline.draftStart ||
    current.reviewDate !== baseline.reviewDate ||
    current.sendClientDate !== baseline.sendClientDate
  );
}

export interface JournalSnapshotState {
  text: string;
  mood: string;
}

/**
 * Normalizes loaded journal note state so switching to a date with null note
 * always resets text to "" and falls back to the default mood.
 */
export function resolveJournalNoteState(
  note: { noteText?: string | null; mood?: string | null } | null | undefined,
  defaultMood: string
): JournalSnapshotState {
  return {
    text: note?.noteText ?? "",
    mood: note?.mood || defaultMood,
  };
}

export function isJournalNoteDirty(
  current: JournalSnapshotState,
  saved: JournalSnapshotState
): boolean {
  return current.text !== saved.text || current.mood !== saved.mood;
}

// ─── Multi-Scale Calendar Zoom & Viewport Companion List Helpers ───

export type CalendarScale = "year" | "month" | "two_week" | "week" | "day";

export const CALENDAR_SCALES_ORDERED: CalendarScale[] = [
  "year",
  "month",
  "two_week",
  "week",
  "day",
];

/**
 * Steps between calendar zoom levels.
 * "in" zooms closer toward "day"; "out" zooms out toward "year".
 */
export function stepCalendarScale(
  current: CalendarScale,
  direction: "in" | "out"
): CalendarScale {
  const idx = CALENDAR_SCALES_ORDERED.indexOf(current);
  const safeIdx = idx === -1 ? 1 : idx;
  if (direction === "in") {
    return CALENDAR_SCALES_ORDERED[Math.min(CALENDAR_SCALES_ORDERED.length - 1, safeIdx + 1)];
  }
  return CALENDAR_SCALES_ORDERED[Math.max(0, safeIdx - 1)];
}

/**
 * Accumulates trackpad pinch / Ctrl+Wheel deltaY until crossing threshold.
 * Negative deltaY means zoom in (pinch open); positive deltaY means zoom out.
 */
export function accumulateWheelZoom(
  accDelta: number,
  deltaY: number,
  threshold = 75
): { nextAcc: number; step: "in" | "out" | null } {
  if (!Number.isFinite(deltaY) || deltaY === 0) {
    return { nextAcc: accDelta, step: null };
  }
  const sameSign = (accDelta >= 0 && deltaY > 0) || (accDelta <= 0 && deltaY < 0);
  const combined = sameSign ? accDelta + deltaY : deltaY;
  if (combined <= -threshold) {
    return { nextAcc: 0, step: "in" };
  }
  if (combined >= threshold) {
    return { nextAcc: 0, step: "out" };
  }
  return { nextAcc: combined, step: null };
}

function getMondayOfWeekYmd(anchorYmd: string): string {
  const clean = (anchorYmd || "").slice(0, 10);
  const d = new Date(`${clean}T00:00:00Z`);
  if (Number.isNaN(d.getTime())) return clean;
  const monDelta = -((d.getUTCDay() + 6) % 7);
  return addCalendarDays(clean, monDelta);
}

/**
 * Computes inclusive [startYmd, endYmd] viewport bounds and header label for a given calendar scale.
 */
export function computeCalendarViewportRange(
  scale: CalendarScale,
  calMonth: { year: number; month: number },
  anchorYmd: string
): { startYmd: string; endYmd: string; label: string } {
  const y = calMonth.year;
  const m = calMonth.month; // 0..11
  const mm = String(m + 1).padStart(2, "0");

  if (scale === "year") {
    return {
      startYmd: `${y}-01-01`,
      endYmd: `${y}-12-31`,
      label: `${y} 年全景`,
    };
  }
  if (scale === "month") {
    const lastDay = new Date(Date.UTC(y, m + 1, 0)).getUTCDate();
    return {
      startYmd: `${y}-${mm}-01`,
      endYmd: `${y}-${mm}-${String(lastDay).padStart(2, "0")}`,
      label: `${y} 年 ${m + 1} 月`,
    };
  }
  if (scale === "two_week") {
    const startYmd = getMondayOfWeekYmd(anchorYmd);
    const endYmd = addCalendarDays(startYmd, 13);
    return {
      startYmd,
      endYmd,
      label: `${startYmd} 至 ${endYmd}`,
    };
  }
  if (scale === "week") {
    const startYmd = getMondayOfWeekYmd(anchorYmd);
    const endYmd = addCalendarDays(startYmd, 6);
    return {
      startYmd,
      endYmd,
      label: `${startYmd} 至 ${endYmd} 周视图`,
    };
  }
  const day = (anchorYmd || `${y}-${mm}-01`).slice(0, 10);
  return {
    startYmd: day,
    endYmd: day,
    label: `${day} 单日详情`,
  };
}

/**
 * Unscheduled pool collapses automatically whenever the current viewport/day has scheduled items,
 * unless manually toggled by the user (`manualOpen`). When 0 scheduled items exist, it auto-expands.
 */
export function shouldAutoCollapseUnscheduled(
  scheduledCount: number,
  manualOpen: boolean | null
): boolean {
  if (manualOpen !== null) return !manualOpen;
  return scheduledCount > 0;
}

export { shouldAutoCollapseCompanionPool } from "../../lib/companionPool.ts";
