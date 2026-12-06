import type { PersonalBriefPayload, PersonalBriefSection } from "../../lib/types.ts";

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

export function serializeKeepsakeMarkdown(
  payload: PersonalBriefPayload,
  opts?: {
    hiddenBlocks?: string[];
    customBlocks?: KeepsakeBlockInput[];
    polishedNarrative?: string;
  }
): string {
  const hiddenSet = new Set(opts?.hiddenBlocks ?? []);
  const isVisible = (id: string) => !hiddenSet.has(id);
  const lines: string[] = [];

  lines.push(`# ${payload.headline}`);
  if (payload.subtitle) {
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
    for (const t of payload.todosDoneToday) {
      const caseSuffix = t.clientGroup || t.matterCode ? ` (${t.clientGroup || t.matterCode})` : "";
      lines.push(`- [x] ${t.title}${caseSuffix}`);
    }
    for (const t of payload.todosOpen) {
      const caseSuffix = t.clientGroup || t.matterCode ? ` (${t.clientGroup || t.matterCode})` : "";
      const dueSuffix = t.dueDate ? ` · ${t.dueDate}` : "";
      lines.push(`- [ ] ${t.title}${caseSuffix}${dueSuffix}`);
    }
    lines.push("");
  }

  const visibleSections = payload.sections.filter((sec) => isVisible(`section:${sec.key}`));
  for (const sec of visibleSections) {
    lines.push(`## ${sec.title}`);
    if (sec.subtitle) {
      lines.push(`_${sec.subtitle}_`);
    }
    if (sec.items.length === 0) {
      lines.push("- 当前时段暂无该类别事项。");
    } else {
      for (const item of sec.items) {
        const due = item.dueDate || item.windowLabel || "待定";
        const action = item.nextAction ? ` · ${item.nextAction}` : "";
        const caseLabel = item.clientGroup || item.matterCode;
        lines.push(`- **${item.title}** [${caseLabel} · ${item.status} · ${due}]${action}`);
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

  if (payload.reflectionQuote.trim()) {
    lines.push(`---`);
    lines.push(`> ${payload.reflectionQuote.trim()}`);
  }

  return lines.join("\n").trimEnd();
}
