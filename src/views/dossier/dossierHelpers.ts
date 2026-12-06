import type { DossierEntry, DossierQueryRequest } from "../../lib/types.ts";

export type DossierZoomTier = "table" | "card" | "gallery";

export const DOSSIER_ZOOM_LEVELS: readonly DossierZoomTier[] = [
  "table",
  "card",
  "gallery",
] as const;

export function resolveDossierZoomTier(
  viewDensity: "table" | "card",
  galleryZoom: boolean
): DossierZoomTier {
  return galleryZoom ? "gallery" : viewDensity;
}

export function isDossierEntryUnfiled(
  entry: Pick<DossierEntry, "matterCode" | "stageFolder">
): boolean {
  return !entry.matterCode || !entry.stageFolder || entry.stageFolder === "待归类";
}

export function parseDossierDropTarget(
  target: string | null
): { kind: "matter" | "stage"; value: string } | null {
  if (!target) return null;
  if (target.startsWith("matter:")) {
    const val = target.slice("matter:".length).trim();
    return val ? { kind: "matter", value: val } : null;
  }
  if (target.startsWith("stage:")) {
    const val = target.slice("stage:".length).trim();
    return val ? { kind: "stage", value: val } : null;
  }
  return null;
}

export function reorderArrayItems<T>(
  items: readonly T[],
  fromIdx: number,
  toIdx: number
): T[] {
  if (
    fromIdx < 0 ||
    toIdx < 0 ||
    fromIdx >= items.length ||
    toIdx >= items.length ||
    fromIdx === toIdx
  ) {
    return [...items];
  }
  const next = [...items];
  const [moved] = next.splice(fromIdx, 1);
  next.splice(toIdx, 0, moved);
  return next;
}

export interface DossierFilterState {
  matterFilter: string;
  rootId?: number;
  relDirPrefix: string;
  stageFolder: string;
  partyRole: string;
  pinFilter: string;
  collectionId?: number;
  extFilter: string;
  langFilter: string;
  smartView: string;
  sortBy: string;
  groupByFamily: boolean;
  search: string;
}

export const DEFAULT_DOSSIER_FILTERS: DossierFilterState = {
  matterFilter: "",
  rootId: undefined,
  relDirPrefix: "",
  stageFolder: "",
  partyRole: "",
  pinFilter: "",
  collectionId: undefined,
  extFilter: "",
  langFilter: "",
  smartView: "all",
  sortBy: "evidence",
  groupByFamily: true,
  search: "",
};

export function resetDossierFilters(
  preserveDisplayPrefs?: Pick<DossierFilterState, "sortBy" | "groupByFamily">
): DossierFilterState {
  return {
    ...DEFAULT_DOSSIER_FILTERS,
    sortBy: preserveDisplayPrefs?.sortBy ?? DEFAULT_DOSSIER_FILTERS.sortBy,
    groupByFamily:
      preserveDisplayPrefs?.groupByFamily ?? DEFAULT_DOSSIER_FILTERS.groupByFamily,
  };
}

export function serializeDossierViewQuery(
  filters: DossierFilterState,
  searchMode: "local" | "myna" = "local"
): DossierQueryRequest {
  const trimmedSearch = filters.search.trim();
  return {
    matterCode: filters.matterFilter || undefined,
    rootId: filters.rootId,
    relDirPrefix: filters.relDirPrefix || undefined,
    stageFolder: filters.stageFolder || undefined,
    partyRole: filters.partyRole || undefined,
    pinLabel: filters.pinFilter || undefined,
    collectionId: filters.collectionId,
    extFilter: filters.extFilter || undefined,
    langFilter: filters.langFilter || undefined,
    smartView: filters.smartView || "all",
    search: searchMode === "local" && trimmedSearch ? trimmedSearch : undefined,
    sortBy: filters.sortBy || "evidence",
    groupByFamily: filters.groupByFamily,
  };
}

export function deserializeDossierSavedView(queryJson: string): DossierFilterState {
  const q = JSON.parse(queryJson) as DossierQueryRequest;
  return {
    matterFilter: q.matterCode ?? "",
    rootId: q.rootId,
    relDirPrefix: q.relDirPrefix ?? "",
    stageFolder: q.stageFolder ?? "",
    partyRole: q.partyRole ?? "",
    pinFilter: q.pinLabel ?? "",
    collectionId: q.collectionId,
    extFilter: q.extFilter ?? "",
    langFilter: q.langFilter ?? "",
    smartView: q.smartView ?? "all",
    sortBy: q.sortBy ?? "evidence",
    groupByFamily: q.groupByFamily ?? true,
    search: q.search ?? "",
  };
}

export function isDossierFiltered(
  filters: Pick<
    DossierFilterState,
    | "search"
    | "matterFilter"
    | "rootId"
    | "relDirPrefix"
    | "stageFolder"
    | "partyRole"
    | "pinFilter"
    | "collectionId"
    | "extFilter"
    | "langFilter"
    | "smartView"
  >
): boolean {
  return Boolean(
    filters.search ||
      filters.matterFilter ||
      filters.rootId !== undefined ||
      filters.relDirPrefix ||
      filters.stageFolder ||
      filters.partyRole ||
      filters.pinFilter ||
      filters.collectionId !== undefined ||
      filters.extFilter ||
      filters.langFilter ||
      filters.smartView !== "all"
  );
}

export function areSavedViewQueriesEqual(aJson: string, bJson: string): boolean {
  try {
    const a = deserializeDossierSavedView(aJson);
    const b = deserializeDossierSavedView(bJson);
    return (
      a.matterFilter === b.matterFilter &&
      a.rootId === b.rootId &&
      a.relDirPrefix === b.relDirPrefix &&
      a.stageFolder === b.stageFolder &&
      a.partyRole === b.partyRole &&
      a.pinFilter === b.pinFilter &&
      a.collectionId === b.collectionId &&
      a.extFilter === b.extFilter &&
      a.langFilter === b.langFilter &&
      a.smartView === b.smartView &&
      a.sortBy === b.sortBy &&
      a.groupByFamily === b.groupByFamily &&
      a.search === b.search
    );
  } catch {
    return false;
  }
}

export function getQuickLookAdjacentIndex(
  total: number,
  currentIndex: number,
  direction: -1 | 1
): number | null {
  if (total <= 0) return null;
  if (currentIndex < 0 || currentIndex >= total) {
    return direction === 1 ? 0 : total - 1;
  }
  const next = currentIndex + direction;
  if (next < 0 || next >= total) return null;
  return next;
}

export function tokenizeSearchQuery(query: string): string[] {
  return query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean);
}

export function scoreMultiTokenMatch(haystack: string, tokens: string[]): number {
  if (tokens.length === 0) return 1;
  const hay = haystack.toLowerCase();
  let score = 0;
  for (const tok of tokens) {
    const idx = hay.indexOf(tok);
    if (idx === -1) return 0;
    score += 10;
    if (idx === 0 || /[\s\-_./·]/.test(hay[idx - 1] || "")) {
      score += 5;
    }
    if (idx < 24) {
      score += 2;
    }
  }
  // Exact full-phrase contiguous bonus
  const fullPhrase = tokens.join(" ");
  if (tokens.length > 1 && hay.includes(fullPhrase)) {
    score += 8;
  }
  return score;
}

export function filterAndScorePaletteItems<T>(
  items: T[],
  getHaystack: (item: T) => string,
  query: string,
  limit: number,
  basePriority?: (item: T) => number
): T[] {
  const tokens = tokenizeSearchQuery(query);
  if (tokens.length === 0) {
    const ordered = basePriority
      ? [...items].sort((a, b) => basePriority(b) - basePriority(a))
      : items;
    return ordered.slice(0, limit);
  }
  const scored: Array<{ item: T; score: number; idx: number }> = [];
  for (let i = 0; i < items.length; i++) {
    const item = items[i];
    const matchScore = scoreMultiTokenMatch(getHaystack(item), tokens);
    if (matchScore <= 0) continue;
    const prio = basePriority ? basePriority(item) : 0;
    scored.push({ item, score: matchScore + prio, idx: i });
  }
  scored.sort((a, b) => (b.score !== a.score ? b.score - a.score : a.idx - b.idx));
  return scored.slice(0, limit).map((x) => x.item);
}

export function isOmniPreviewStale(
  previewText: string | null,
  submittedText: string
): boolean {
  const trimmed = submittedText.trim();
  if (!trimmed) return false;
  return previewText === null || previewText !== trimmed;
}
