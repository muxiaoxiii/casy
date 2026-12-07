import type {
  PersonalBriefItem,
  PersonalBriefPayload,
  PersonalBriefSection,
} from "../../lib/types.ts";

export interface ResolvedFocusSource {
  item: PersonalBriefItem;
  location:
    | { kind: "section"; sectionIndex: number; itemIndex: number }
    | { kind: "tomorrowPreview"; itemIndex: number }
    | { kind: "completedToday"; itemIndex: number };
}

export function sanitizeHumanLegalNote(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";

  let s = trimmed.replace(/(20\d{6})[_-](20\d{2}-\d{2}-\d{2})/g, (full, ymd, dashed) =>
    ymd === dashed.replace(/-/g, "") ? dashed : full
  );
  s = s.replace(
    /\s*[（(][^）)]*(?:sha256|storagemode\s*=|mynasyncstatus\s*=|docdate\s*[\d-])[^）)]*[）)]/gi,
    ""
  );
  s = s.replace(
    /(?:,\s*|，\s*|\s)*(?:SHA256\s+[0-9a-fA-F.…]{4,}|storageMode\s*=\s*[a-zA-Z0-9_]+|mynaSyncStatus\s*=\s*[a-zA-Z0-9_]+|docDate\s*\d{2,4}[-/]\d{2}(?:[-/]\d{2})?)/gi,
    ""
  );
  s = s.replace(
    /(?:[，,;；\s]*)(?:暂存|现存放|存放于|存放在)?\s*00_待归案收件箱[^\s，,。；;）)]*/g,
    ""
  );
  s = s.replace(
    /(?:[；;。，,\s]*|[（(])(?:Maiia|Myna)[^。；;）)]*(?:不可用|无记录|未响应|暂未响应|令牌失效|token\s*失效|无法交叉核验|未能交叉核验|无法检索|暂不可用)[^。；;）)]*[）)]?[。；;]?/gi,
    "。"
  );
  s = s.replace(/经?\s*deadline_calc\s*复核\s*[:：]?/gi, "期限复核：");
  s = s.replace(/\s*[（(][\s，,；;。、]*[）)]/g, "");
  s = s.replace(/[ \t]{2,}/g, " ");
  s = s.replace(/([，,；;。])\s*[，,；;。]+/g, "$1");

  return s
    .split("\n")
    .map((ln) => ln.trim().replace(/^[；;]+|[；;]+$/g, "").trim())
    .filter((ln) => ln.length > 0 && ln !== "。" && ln !== "，" && ln !== ",")
    .join("\n")
    .replace(/。。/g, "。")
    .replace(/，，/g, "，")
    .trim();
}

export function sanitizeAllKeepsakeNotes(payload: PersonalBriefPayload): PersonalBriefPayload {
  const cleanItem = (item: PersonalBriefItem): PersonalBriefItem => ({
    ...item,
    title: sanitizeHumanLegalNote(item.title) || item.title,
    nextAction: sanitizeHumanLegalNote(item.nextAction),
  });
  return {
    ...payload,
    journalNote: sanitizeHumanLegalNote(payload.journalNote),
    sections: payload.sections.map((sec) => ({
      ...sec,
      items: sec.items.map(cleanItem),
    })),
    tomorrowPreview: payload.tomorrowPreview.map(cleanItem),
    completedToday: payload.completedToday.map(cleanItem),
    todosOpen: payload.todosOpen.map((t) => ({
      ...t,
      title: sanitizeHumanLegalNote(t.title) || t.title,
    })),
    todosDoneToday: payload.todosDoneToday.map((t) => ({
      ...t,
      title: sanitizeHumanLegalNote(t.title) || t.title,
    })),
  };
}

const FOCUS_SECTION_PRIORITY = ["tomorrow_todos", "hard", "urgent_now", "next_14d"];

export function resolveKeepsakeFocusItem(
  payload: PersonalBriefPayload
): ResolvedFocusSource | null {
  for (const key of FOCUS_SECTION_PRIORITY) {
    const idx = payload.sections.findIndex((s) => s.key === key && s.items.length > 0);
    if (idx >= 0) {
      return {
        item: payload.sections[idx].items[0],
        location: { kind: "section", sectionIndex: idx, itemIndex: 0 },
      };
    }
  }
  if (payload.tomorrowPreview.length > 0) {
    return {
      item: payload.tomorrowPreview[0],
      location: { kind: "tomorrowPreview", itemIndex: 0 },
    };
  }
  const firstNonEmpty = payload.sections.findIndex((s) => s.items.length > 0);
  if (firstNonEmpty >= 0) {
    return {
      item: payload.sections[firstNonEmpty].items[0],
      location: { kind: "section", sectionIndex: firstNonEmpty, itemIndex: 0 },
    };
  }
  if (payload.completedToday.length > 0) {
    return {
      item: payload.completedToday[0],
      location: { kind: "completedToday", itemIndex: 0 },
    };
  }
  return null;
}

export function patchKeepsakeFocusItem(
  payload: PersonalBriefPayload,
  patch: Partial<PersonalBriefItem>
): PersonalBriefPayload {
  const resolved = resolveKeepsakeFocusItem(payload);
  if (!resolved) return payload;
  const targetCode = resolved.item.code;
  const apply = (item: PersonalBriefItem) => ({ ...item, ...patch });

  return {
    ...payload,
    sections: payload.sections.map((sec, sIdx) => ({
      ...sec,
      items: sec.items.map((item, iIdx) => {
        const hitLoc =
          resolved.location.kind === "section" &&
          resolved.location.sectionIndex === sIdx &&
          resolved.location.itemIndex === iIdx;
        const hitCode = Boolean(targetCode) && item.code === targetCode;
        return hitLoc || hitCode ? apply(item) : item;
      }),
    })),
    tomorrowPreview: payload.tomorrowPreview.map((item, iIdx) => {
      const hitLoc =
        resolved.location.kind === "tomorrowPreview" && resolved.location.itemIndex === iIdx;
      const hitCode = Boolean(targetCode) && item.code === targetCode;
      return hitLoc || hitCode ? apply(item) : item;
    }),
    completedToday: payload.completedToday.map((item, iIdx) => {
      const hitLoc =
        resolved.location.kind === "completedToday" && resolved.location.itemIndex === iIdx;
      const hitCode = Boolean(targetCode) && item.code === targetCode;
      return hitLoc || hitCode ? apply(item) : item;
    }),
  };
}

export interface KeepsakeBlockInput {
  id: string;
  title: string;
  subtitle?: string;
  body: string;
}

export function splitVisibleBriefSections(visibleSections: PersonalBriefSection[]): {
  leftSection?: PersonalBriefSection;
  rightSection?: PersonalBriefSection;
  extraSections: PersonalBriefSection[];
} {
  return {
    leftSection: visibleSections[0],
    rightSection: visibleSections[1],
    extraSections: visibleSections.slice(2),
  };
}

export function getOverflowItemCount(totalCount: number, limit: number): number {
  if (limit <= 0) return Math.max(0, totalCount);
  return Math.max(0, totalCount - limit);
}

export type ReportDetailLevel = "summary" | "standard" | "detailed";

export function serializeKeepsakeMarkdown(
  payload: PersonalBriefPayload,
  opts?: {
    hiddenBlocks?: string[];
    customBlocks?: KeepsakeBlockInput[];
    polishedNarrative?: string;
    detailLevel?: ReportDetailLevel;
  }
): string {
  const detailLevel = opts?.detailLevel ?? "standard";
  const hiddenSet = new Set(opts?.hiddenBlocks ?? []);
  const isVisible = (id: string) => !hiddenSet.has(id);
  const lines: string[] = [];

  lines.push(`# ${payload.headline}`);
  if (payload.subtitle && detailLevel !== "summary") {
    lines.push(`_${payload.subtitle}_`);
  }
  const dateLabel =
    payload.kind === "weekly" ? `${payload.weekStart} ~ ${payload.weekEnd}` : payload.date;
  lines.push(`> 日期：${dateLabel} | 类型：${payload.kind}`);
  lines.push("");

  if (isVisible("stats") && payload.stats.length > 0) {
    lines.push("## 核心指标");
    for (const st of payload.stats.slice(0, 4)) {
      lines.push(`- **${st.label}**：${st.value}${st.note ? `（${st.note}）` : ""}`);
    }
    lines.push("");
  }

  if (isVisible("narrative") && (payload.journalNote.trim() || opts?.polishedNarrative?.trim())) {
    lines.push("## 案头手记与润色");
    if (payload.journalNote.trim()) {
      lines.push(payload.journalNote.trim());
    }
    if (opts?.polishedNarrative?.trim()) {
      lines.push("");
      lines.push("### AI 润色手记");
      lines.push(opts.polishedNarrative.trim());
    }
    lines.push("");
  }

  if (isVisible("todos") && (payload.todosOpen.length > 0 || payload.todosDoneToday.length > 0)) {
    lines.push("## 个人随手待办");
    const doneList = detailLevel === "summary" ? payload.todosDoneToday.slice(0, 5) : payload.todosDoneToday;
    const openList = detailLevel === "summary" ? payload.todosOpen.slice(0, 5) : payload.todosOpen;
    for (const t of doneList) {
      const caseSuffix = t.clientGroup || t.matterCode ? ` (${t.clientGroup || t.matterCode})` : "";
      lines.push(`- [x] ${t.title}${caseSuffix}`);
    }
    for (const t of openList) {
      const caseSuffix = t.clientGroup || t.matterCode ? ` (${t.clientGroup || t.matterCode})` : "";
      const dueSuffix = t.dueDate ? ` · ${t.dueDate}` : "";
      lines.push(`- [ ] ${t.title}${caseSuffix}${dueSuffix}`);
    }
    if (detailLevel === "summary" && (payload.todosDoneToday.length > 5 || payload.todosOpen.length > 5)) {
      lines.push(`- （精简摘要模式：其余待办已略，共 ${payload.todosDoneToday.length + payload.todosOpen.length} 条）`);
    }
    lines.push("");
  }

  const visibleSections = payload.sections.filter((sec) => isVisible(`section:${sec.key}`));
  for (const sec of visibleSections) {
    lines.push(`## ${sec.title}`);
    if (sec.subtitle && detailLevel !== "summary") {
      lines.push(`_${sec.subtitle}_`);
    }
    if (sec.items.length === 0) {
      lines.push("- 当前时段暂无该类别事项。");
    } else {
      const itemsToRender = detailLevel === "summary" ? sec.items.slice(0, 5) : sec.items;
      for (const item of itemsToRender) {
        const due = item.dueDate || item.windowLabel || "待定";
        const action = detailLevel !== "summary" && item.nextAction ? ` · ${item.nextAction}` : "";
        const caseLabel = item.clientGroup || item.matterCode;
        const extraDetail =
          detailLevel === "detailed"
            ? `（${[item.nodeKind, item.dateCertainty, item.matterTitle].filter(Boolean).join(" / ")}）`
            : "";
        lines.push(`- **${item.title}** [${caseLabel} · ${item.status} · ${due}]${extraDetail}${action}`);
      }
      if (detailLevel === "summary" && sec.items.length > 5) {
        lines.push(`- （其余 ${sec.items.length - 5} 项已折叠）`);
      }
    }
    lines.push("");
  }

  const visibleCustom = (opts?.customBlocks ?? []).filter(
    (cb) => isVisible(`custom:${cb.id}`) && (cb.title.trim() || cb.body.trim())
  );
  for (const cb of visibleCustom) {
    lines.push(`## ${cb.title.trim() || "补充说明"}`);
    if (cb.body.trim()) {
      lines.push(cb.body.trim());
    }
    lines.push("");
  }

  if (payload.reflectionQuote.trim() && detailLevel !== "summary") {
    lines.push(`---`);
    lines.push(`> ${payload.reflectionQuote.trim()}`);
  }

  return lines.join("\n").trimEnd();
}
