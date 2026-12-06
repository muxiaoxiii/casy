import type { Matter, NodeItem } from "./types";

export const WEEKDAYS_CN = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"] as const;

export function getWeekdayCn(ymd?: string | null): string {
  if (!ymd || ymd.trim().length < 10) return "";
  const [y, m, d] = ymd.slice(0, 10).split("-").map(Number);
  if (!y || !m || !d) return "";
  const dt = new Date(Date.UTC(y, m - 1, d));
  if (Number.isNaN(dt.getTime())) return "";
  return WEEKDAYS_CN[dt.getUTCDay()] ?? "";
}

export function formatDateWithWeekday(ymd?: string | null, time?: string | null, compactMonthDay = false): string {
  if (!ymd || ymd.trim().length < 10) return "待定";
  const clean = ymd.slice(0, 10);
  const wd = getWeekdayCn(clean);
  const datePart = compactMonthDay ? clean.slice(5) : clean;
  const timePart = time?.trim() ? ` ${time.trim()}` : "";
  return `${datePart}${wd ? ` ${wd}` : ""}${timePart}`;
}

export function isNodeClosed(status: string): boolean {
  return status === "已完成" || status === "已取消";
}

export function isWbsL1(n: Pick<NodeItem, "wbsLevel" | "nodeKind">): boolean {
  return (n.wbsLevel || "").startsWith("L1") || n.nodeKind === "工作包/阶段(WP)";
}

export function isWbsL2(n: Pick<NodeItem, "wbsLevel" | "parentId">): boolean {
  return (n.wbsLevel || "").startsWith("L2") || Boolean(n.parentId);
}

export function isWaitingOfficial(n: Pick<NodeItem, "status" | "dateCertainty">): boolean {
  return n.status === "待通知" || n.dateCertainty === "待通知";
}

export function compactWindowBadge(windowLabel?: string | null): string {
  const w = (windowLabel || "").trim();
  if (!w) return "待官方通知";
  if (w.includes("2027") && (w.includes("第一季度") || w.includes("Q1"))) {
    return "预计 2027 Q1 · 待通知";
  }
  const beforeParen = w.split("（")[0]?.trim() || w;
  return beforeParen.length > 22 ? `${beforeParen.slice(0, 22)}…` : beforeParen;
}

export interface SmartDateDisplay {
  primaryLabel: string;
  compactLabel: string;
  relativeText: string;
  isWindowPlaceholder: boolean;
  fullBasis: string;
}

export function formatSmartNodeDate(n: NodeItem): SmartDateDisplay {
  const fullBasis = [n.windowLabel, n.sourceRef].filter((x) => x && x.trim()).join(" · ");
  if (isWaitingOfficial(n)) {
    const compact = compactWindowBadge(n.windowLabel);
    return {
      primaryLabel: compact,
      compactLabel: compact,
      relativeText: "等待法院/国知局通知",
      isWindowPlaceholder: true,
      fullBasis,
    };
  }
  if (!n.dueDate) {
    const compact = n.windowLabel ? compactWindowBadge(n.windowLabel) : "未设日期";
    return {
      primaryLabel: compact,
      compactLabel: compact,
      relativeText: n.dateCertainty || "待定",
      isWindowPlaceholder: Boolean(n.windowLabel),
      fullBasis,
    };
  }

  let relativeText = "";
  const d = n.daysRemaining;
  if (d !== undefined && d !== null) {
    if (d < 0) relativeText = `逾期 ${Math.abs(d)} 天`;
    else if (d === 0) relativeText = "今天";
    else if (d === 1) relativeText = "明天";
    else if (d === 2) relativeText = "后天";
    else relativeText = `${d} 天后`;
  }

  return {
    primaryLabel: formatDateWithWeekday(n.dueDate, n.dueTime, false),
    compactLabel: formatDateWithWeekday(n.dueDate, n.dueTime, true),
    relativeText,
    isWindowPlaceholder: false,
    fullBasis,
  };
}

export type NodeNatureKey =
  | "hearing"
  | "statutory"
  | "client_gate"
  | "phase_wp"
  | "quiet_window"
  | "internal";

export interface NodeNatureMeta {
  key: NodeNatureKey;
  label: string;
  chipClass: string;
  accentColor: string;
}

export function classifyNodeNature(n: NodeItem): NodeNatureMeta {
  if (isWaitingOfficial(n)) {
    return {
      key: "quiet_window",
      label: "待官方排期",
      chipClass: "dl-chip",
      accentColor: "var(--c-text-secondary)",
    };
  }
  if (n.nodeKind === "开庭/口审") {
    return {
      key: "hearing",
      label: "庭审 / 听证",
      chipClass: "dl-chip dl-chip--r1",
      accentColor: "var(--c-danger)",
    };
  }
  if (n.nodeKind === "法定期限") {
    return {
      key: "statutory",
      label: "法定绝限",
      chipClass: "dl-chip dl-chip--r1",
      accentColor: "var(--c-danger)",
    };
  }
  if (n.nodeKind === "待客户决策" || n.nodeKind === "待澄清事项" || n.status === "待客户确认") {
    return {
      key: "client_gate",
      label: n.nodeKind === "待澄清事项" ? "待澄清事项" : "待客户拍板",
      chipClass: "dl-chip dl-chip--r3",
      accentColor: "var(--c-waiting)",
    };
  }
  if (isWbsL1(n)) {
    return {
      key: "phase_wp",
      label: "阶段包 WP",
      chipClass: "dl-chip",
      accentColor: "var(--c-primary)",
    };
  }
  return {
    key: "internal",
    label: "我方推进",
    chipClass: "dl-chip dl-chip--r4",
    accentColor: "var(--c-success)",
  };
}

export interface WbsPhaseGroup {
  phase: NodeItem;
  children: NodeItem[];
  doneCount: number;
  totalCount: number;
  pct: number;
}

export function buildMatterWbsTree(nodes: NodeItem[]): {
  phases: WbsPhaseGroup[];
  standalone: NodeItem[];
} {
  const phaseNodes = nodes.filter((n) => isWbsL1(n));
  const phaseIdSet = new Set(phaseNodes.map((p) => p.id));
  const childrenByParent = new Map<number, NodeItem[]>();
  const standalone: NodeItem[] = [];

  for (const n of nodes) {
    if (isWbsL1(n)) continue;
    if (n.parentId && phaseIdSet.has(n.parentId)) {
      const list = childrenByParent.get(n.parentId) ?? [];
      list.push(n);
      childrenByParent.set(n.parentId, list);
    } else {
      standalone.push(n);
    }
  }

  const phases: WbsPhaseGroup[] = phaseNodes.map((p) => {
    const ch = (childrenByParent.get(p.id) ?? []).slice().sort((a, b) => a.sortOrder - b.sortOrder || a.id - b.id);
    const doneCount = ch.filter((c) => isNodeClosed(c.status)).length;
    const totalCount = ch.length;
    const pct = totalCount > 0 ? Math.round((doneCount / totalCount) * 100) : isNodeClosed(p.status) ? 100 : p.progressPct;
    return { phase: p, children: ch, doneCount, totalCount, pct };
  });

  standalone.sort((a, b) => {
    const ca = isNodeClosed(a.status) ? 1 : 0;
    const cb = isNodeClosed(b.status) ? 1 : 0;
    if (ca !== cb) return ca - cb;
    return (a.dueDate || "9999-99-99").localeCompare(b.dueDate || "9999-99-99") || a.sortOrder - b.sortOrder;
  });

  return { phases, standalone };
}

/**
 * Finds parallel / sibling cases for quick switching and batch deadline entry
 * (e.g., same-patent civil / invalidation / admin tracks such as C-101 <-> C-102).
 */
export function findSiblingMatters(target: Matter | undefined | null, allMatters: Matter[]): Matter[] {
  if (!target) return [];
  const parseCode = (mc: string) => {
    const idx = mc.lastIndexOf("-");
    if (idx < 0) return { prefix: mc, num: NaN };
    return { prefix: mc.slice(0, idx), num: Number(mc.slice(idx + 1)) };
  };
  const base = parseCode(target.matterCode);
  return allMatters.filter((m) => {
    if (m.matterCode === target.matterCode) return false;
    if (m.clientGroup !== target.clientGroup || m.caseType !== target.caseType) return false;
    const cand = parseCode(m.matterCode);
    if (base.prefix !== cand.prefix) return false;
    if (!Number.isNaN(base.num) && !Number.isNaN(cand.num)) {
      if (Math.abs(base.num - cand.num) <= 20) return true;
      // Same 4-digit P-6xxx admin litigation batch
      if (target.caseType === "行政诉讼" && String(base.num).length === String(cand.num).length) {
        return true;
      }
      return false;
    }
    return false;
  });
}

export function extractMatterSummaryTags(m: Matter): string[] {
  const tags: string[] = [];
  if (m.docketNo) tags.push(m.docketNo);
  if (m.patentNo) tags.push(`专利 ${m.patentNo}`);
  if (m.forum) tags.push(m.forum);
  return tags;
}

export function subtractCalendarDays(ymd: string, days: number): string {
  if (!ymd || ymd.length < 10) return "";
  const [y, m, d] = ymd.slice(0, 10).split("-").map(Number);
  const dt = new Date(Date.UTC(y, m - 1, d - days));
  return dt.toISOString().slice(0, 10);
}

export function addCalendarDays(ymd: string, deltaDays: number): string {
  if (!ymd || ymd.length < 10) return "";
  const [y, m, d] = ymd.slice(0, 10).split("-").map(Number);
  const dt = new Date(Date.UTC(y, m - 1, d + deltaDays));
  return dt.toISOString().slice(0, 10);
}

/**
 * Formats a human-first concise case label (`客户简称 · 核心案名`) instead of cryptic codes.
 */
export function formatShortCaseName(
  m: Pick<Matter, "clientGroup" | "title" | "matterCode">
): string {
  const client = (m.clientGroup || "").trim();
  const rawTitle = (m.title || "").split("｜")[0]?.trim() || "";
  const cleanedTitle = rawTitle
    .replace(/^(?:侵害)?(?:发明|实用新型|外观设计)?专利权?(?:侵权)?纠纷/, "")
    .replace(/专利侵权诉讼|专利无效宣告(?:行政)?纠纷|民事诉讼/g, "")
    .replace(/^案[·\s-]*/, "")
    .trim();
  const shortClient = client.length > 10 ? client.slice(0, 10) : client;
  const shortTitle = cleanedTitle.length > 14 ? `${cleanedTitle.slice(0, 14)}…` : cleanedTitle;
  if (shortClient && shortTitle && !shortTitle.includes(shortClient)) {
    return `${shortClient} · ${shortTitle}`;
  }
  if (shortTitle) return shortTitle;
  if (shortClient) return `${shortClient}${m.matterCode ? ` · ${m.matterCode}` : ""}`;
  return m.matterCode || "未命名案件";
}

/**
 * Statutory deadlines & formal court/CNIPA fixed dates are locked against
 * casual Gantt/Calendar drag-rescheduling unless explicitly overridden (Alt+Drag).
 */
export function isStatutoryLocked(
  n: Pick<NodeItem, "nodeKind" | "dateCertainty">
): boolean {
  return (
    n.nodeKind === "法定期限" ||
    n.dateCertainty === "正式日期" ||
    n.nodeKind === "开庭/口审"
  );
}
