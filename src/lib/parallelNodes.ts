import { formatShortCaseName } from "./nodeSemantics.ts";
import type { Matter, NodeItem, PersonalBriefItem } from "./types";

export interface ParallelNodeGroup {
  key: string;
  primary: NodeItem;
  items: NodeItem[];
  matterCodes: string[];
  mergedCaseLabel: string;
  isMerged: boolean;
}

export type MergedBriefItem = PersonalBriefItem & {
  mergedMatterCodes?: string[];
  mergedCaseDisplay?: string;
};

export function normalizeParallelTaskTitle(title: string): string {
  return title
    .trim()
    .replace(/[（]/g, "(")
    .replace(/[）]/g, ")")
    .replace(/\s+/g, " ");
}

function extractLeadingTrackLabel(shortCase: string): string {
  // e.g., "甲科技 · 5号专利侵权 vs 乙方" -> "5号"
  const m = shortCase.match(/(?:^|[·\s])(\d+号|[（(][一二三四五六七八九十]+[）)]|[IVX]+)/u);
  return m?.[1] ?? "";
}

/**
 * Formats a concise combined shorthand for parallel sibling cases, e.g.:
 * "甲科技 · 5号 / 6号专利侵权（2案）" or "甲科技 · P-404 / P-405".
 */
export function formatMergedCaseLabel(
  items: Array<{ matterCode: string; clientGroup?: string; matterTitle?: string }>,
  matterByCode?: Map<string, Matter>
): string {
  if (items.length === 0) return "";
  if (items.length === 1) {
    const m = matterByCode?.get(items[0].matterCode);
    return m ? formatShortCaseName(m) : items[0].matterCode;
  }

  const client =
    matterByCode?.get(items[0].matterCode)?.clientGroup?.trim() ||
    items[0].clientGroup?.trim() ||
    "";

  const shortNames = items.map((it) => {
    const m = matterByCode?.get(it.matterCode);
    if (m) return formatShortCaseName(m);
    return it.matterTitle || it.matterCode;
  });

  const trackNums = shortNames.map(extractLeadingTrackLabel);
  if (trackNums.every(Boolean) && new Set(trackNums).size === trackNums.length) {
    const joined = trackNums.join(" / ");
    const firstShort = shortNames[0] || "";
    // Remove leading client prefix if present, keep common track suffix like "专利侵权"
    const withoutClient = client && firstShort.startsWith(`${client}`)
      ? firstShort.slice(client.length).replace(/^[\s·]+/, "")
      : firstShort;
    const suffixMatch = withoutClient.replace(trackNums[0], "").split(/\s+vs\s+/i)[0]?.trim();
    const core = suffixMatch ? `${joined}${suffixMatch}` : joined;
    return client ? `${client} · ${core}（${items.length}案）` : `${core}（${items.length}案）`;
  }

  const codes = items.map((it) => it.matterCode).join(" / ");
  return client ? `${client} · ${codes}（${items.length}案）` : codes;
}

/**
 * Groups identical tasks created across sibling parallel cases (e.g. P-404 & P-405)
 * that share the same clientGroup, normalized title, dueDate/window, and status.
 */
export function groupParallelNodes(
  nodes: NodeItem[],
  matterByCode?: Map<string, Matter>
): ParallelNodeGroup[] {
  const groups: ParallelNodeGroup[] = [];
  const indexByKey = new Map<string, number>();

  for (const n of nodes) {
    const cg = (matterByCode?.get(n.matterCode)?.clientGroup || n.clientGroup || "").trim();
    const normTitle = normalizeParallelTaskTitle(n.title);
    const dateKey = (n.dueDate || n.windowLabel || "").trim();
    const key =
      cg && normTitle
        ? `${cg}||${normTitle}||${dateKey}||${n.status}`
        : `single:${n.nodeCode}`;

    const existingIdx = indexByKey.get(key);
    if (existingIdx !== undefined) {
      const grp = groups[existingIdx];
      if (!grp.matterCodes.includes(n.matterCode)) {
        grp.items.push(n);
        grp.matterCodes.push(n.matterCode);
        grp.isMerged = grp.items.length > 1;
        grp.mergedCaseLabel = formatMergedCaseLabel(grp.items, matterByCode);
      } else {
        // Same matterCode -> do not falsely collapse distinct nodes inside one matter
        groups.push({
          key: `single:${n.nodeCode}`,
          primary: n,
          items: [n],
          matterCodes: [n.matterCode],
          mergedCaseLabel: formatMergedCaseLabel([n], matterByCode),
          isMerged: false,
        });
      }
    } else {
      indexByKey.set(key, groups.length);
      groups.push({
        key,
        primary: n,
        items: [n],
        matterCodes: [n.matterCode],
        mergedCaseLabel: formatMergedCaseLabel([n], matterByCode),
        isMerged: false,
      });
    }
  }

  return groups;
}

/**
 * Groups identical sibling-case PersonalBriefItems for clean display in Keepsake reports.
 */
export function groupParallelBriefItems(items: PersonalBriefItem[]): MergedBriefItem[] {
  const out: Array<{
    key: string;
    bucket: PersonalBriefItem[];
    codes: string[];
  }> = [];
  const idxMap = new Map<string, number>();

  for (const item of items) {
    const cg = (item.clientGroup || "").trim();
    const normTitle = normalizeParallelTaskTitle(item.title);
    const dt = (item.dueDate || item.windowLabel || "").trim();
    const key =
      cg && normTitle && item.matterCode
        ? `${cg}||${normTitle}||${dt}||${item.status}`
        : `single:${item.code}:${out.length}`;
    const hit = idxMap.get(key);
    if (hit !== undefined && !out[hit].codes.includes(item.matterCode)) {
      out[hit].bucket.push(item);
      out[hit].codes.push(item.matterCode);
    } else {
      idxMap.set(key, out.length);
      out.push({
        key,
        bucket: [item],
        codes: item.matterCode ? [item.matterCode] : [],
      });
    }
  }

  return out.map(({ bucket }) => {
    const first = bucket[0];
    if (bucket.length === 1) return first;
    const matterCodes = Array.from(new Set(bucket.map((b) => b.matterCode).filter(Boolean)));
    const longerNext = bucket.reduce(
      (best, cur) => (cur.nextAction.length > best.length ? cur.nextAction : best),
      first.nextAction
    );
    const shortDisplay = formatMergedCaseLabel(
      bucket.map((b) => ({
        matterCode: b.matterCode,
        clientGroup: b.clientGroup,
        matterTitle: b.matterTitle,
      }))
    );
    return {
      ...first,
      matterCode: matterCodes.join(" / "),
      nextAction: longerNext,
      mergedMatterCodes: matterCodes,
      mergedCaseDisplay: shortDisplay,
    };
  });
}
