import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  BookOpen,
  CheckSquare,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Cloud,
  Copy,
  Download,
  ExternalLink,
  FileArchive,
  FileJson,
  FileText,
  FlaskConical,
  Folder,
  FolderOpen,
  FolderPlus,
  Globe,
  GripVertical,
  HardDrive,
  Hash,
  Inbox,
  Layers,
  Link2,
  Maximize2,
  PackageCheck,
  Plus,
  RefreshCw,
  Scale,
  Search,
  Share2,
  Sparkles,
  Square,
  Star,
  Tag,
  Trash2,
  Unlink,
  Wand2,
  WifiOff,
  X,
} from "lucide-react";
import { DossierOrganizerModal } from "../components/DossierOrganizerModal";
import { InlineQuickCaseCreator } from "../components/InlineQuickCaseCreator";
import { NodeRecommendationPanel } from "../components/NodeRecommendationPanel";
import { CustomSelect, DataState } from "../components/ui/Primitives";
import { formatCompanionSummaryLabel, shouldAutoCollapseCompanionPool } from "../lib/companionPool";
import { beginPointerDrag } from "../lib/dragState";
import { api, toAssetUrl } from "../lib/ipc";
import { useOverlayEscape } from "../lib/keyboard";
import { hasOpenOverlay, isImeComposing } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { useWheelZoom } from "../lib/useWheelZoom";
import { useViewMemory } from "../lib/viewMemory";
import { DossierSplitPreview } from "./dossier/DossierSplitPreview";
import { EvidenceDirectoryModal } from "./dossier/EvidenceDirectoryModal";
import {
  areSavedViewQueriesEqual,
  deserializeDossierSavedView,
  DOSSIER_ZOOM_LEVELS,
  type DossierZoomTier,
  getQuickLookAdjacentIndex,
  isDossierEntryUnfiled,
  isDossierFiltered,
  parseDossierDropTarget,
  resetDossierFilters,
  resolveDossierZoomTier,
  serializeDossierViewQuery,
} from "./dossier/dossierHelpers";
import type {
  DossierCollectionSummary,
  DossierEntry,
  DossierInspectResult,
  DossierPageResult,
  DossierQueryRequest,
  DossierRoot,
  DossierSavedView,
  DossierSummary,
  DossierSyncChange,
  Matter,
  NodeItem,
} from "../lib/types";

interface Props {
  matters: Matter[];
  nodes?: NodeItem[];
  onInspectNode?: (nodeCode: string) => void;
  initialMatterFilter?: string;
  initialEntryId?: number | null;
  refreshRevision?: number;
  sandboxMode?: boolean;
  seedingMega?: boolean;
  onSeedMegaDossier?: () => void;
  onRefreshWorkbench: () => void;
  onMutated?: () => void;
  onAskAi: (prompt: string, matterCode?: string) => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
  onOpenPocket?: (paths?: string[], matterCode?: string) => void;
}

const CANONICAL_FOLDERS = [
  "01 官方文书",
  "02 代理文书",
  "03 证据材料",
  "04 检测与技术分析",
  "05 合同与委托手续",
  "06 往来函件与底稿",
];

const PIN_LABELS = [
  "庭审必带",
  "定稿提交",
  "核心争点",
  "待核质证",
  "原貌保护",
] as const;

const EXT_FILTERS = [
  { id: "", label: "全部" },
  { id: "pdf", label: "PDF" },
  { id: "word", label: "Word" },
  { id: "sheet_slide", label: "表格/PPT" },
  { id: "archive", label: "压缩包" },
  { id: "image", label: "图片" },
] as const;

type DisplayRow =
  | {
      kind: "item";
      entry: DossierEntry;
      rowKey: string;
      familyGroupKey: string;
      height: number;
    }
  | {
      kind: "family_member";
      entry: DossierEntry;
      parentEntry: DossierEntry;
      rowKey: string;
      familyGroupKey: string;
      height: number;
    };

function formatBytes(b: number): string {
  if (b <= 0) return "0 B";
  if (b < 1024) return `${b} B`;
  if (b < 1024 * 1024) return `${(b / 1024).toFixed(1)} KB`;
  return `${(b / (1024 * 1024)).toFixed(2)} MB`;
}

function pinChipStyle(label: string): React.CSSProperties {
  if (label === "庭审必带") {
    return {
      color: "var(--c-danger)",
      background: "var(--c-danger-light)",
      borderColor: "color-mix(in srgb, var(--c-danger) 40%, transparent)",
    };
  }
  if (label === "定稿提交") {
    return {
      color: "var(--c-success)",
      background: "var(--c-success-light)",
      borderColor: "color-mix(in srgb, var(--c-success) 38%, transparent)",
    };
  }
  if (label === "核心争点") {
    return {
      color: "var(--c-warning)",
      background: "var(--c-warning-light)",
      borderColor: "color-mix(in srgb, var(--c-warning) 40%, transparent)",
    };
  }
  return {
    color: "var(--c-primary)",
    background: "var(--c-primary-light)",
    borderColor: "color-mix(in srgb, var(--c-primary) 35%, transparent)",
  };
}

export const DossierView: React.FC<Props> = ({
  matters,
  nodes = [],
  onInspectNode,
  initialMatterFilter,
  initialEntryId,
  refreshRevision = 0,
  sandboxMode,
  seedingMega,
  onSeedMegaDossier,
  onRefreshWorkbench,
  onMutated,
  onAskAi,
  onTriggerSeal,
  onOpenPocket,
}) => {
  const [summary, setSummary] = useState<DossierSummary | null>(null);
  const [page, setPage] = useState<DossierPageResult | null>(null);
  const [entries, setEntries] = useState<DossierEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [rematching, setRematching] = useState(false);
  const [hashing, setHashing] = useState(false);
  const [showRecommender, setShowRecommender] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Query Filters
  const [matterFilter, setMatterFilter] = useState<string>(initialMatterFilter || "");
  const [rootId, setRootId] = useState<number | undefined>(undefined);
  const [relDirPrefix, setRelDirPrefix] = useState<string>("");
  const [leftNavMode, setLeftNavMode] = useViewMemory<"tree" | "stages">("dossier.leftNavMode", "tree");
  const [smartView, setSmartView] = useState<string>("all");
  const [stageFolder, setStageFolder] = useState<string>("");
  const [partyRole, setPartyRole] = useState<string>("");
  const [pinFilter, setPinFilter] = useState<string>("");
  const [collectionId, setCollectionId] = useState<number | undefined>(undefined);
  const [extFilter, setExtFilter] = useState<string>("");
  const [langFilter, setLangFilter] = useState<string>("");
  const [organizerOpen, setOrganizerOpen] = useState(false);
  const [organizerTab, setOrganizerTab] = useState<"tidy" | "rules" | "sync">("tidy");
  const [syncChanges, setSyncChanges] = useState<DossierSyncChange[]>([]);
  const [auditingCloud, setAuditingCloud] = useState(false);
  const [syncDrawerOpen, setSyncDrawerOpen] = useState(false);
  const [sortBy, setSortBy] = useViewMemory<string>("dossier.sortBy", "evidence");
  const [groupByFamily, setGroupByFamily] = useViewMemory<boolean>("dossier.groupByFamily", true);
  const [viewDensity, setViewDensity] = useViewMemory<"table" | "card">("dossier.viewDensity", "table");
  const [galleryZoom, setGalleryZoom] = useViewMemory<boolean>("dossier.galleryZoom", false);
  const [unfiledInboxEntries, setUnfiledInboxEntries] = useState<DossierEntry[]>([]);
  const [manualInboxOpen, setManualInboxOpen] = useState<boolean | null>(null);
  const [unfiledDrag, setUnfiledDrag] = useState<{
    entry: DossierEntry;
    x: number;
    y: number;
    hoverTarget: { kind: "matter" | "stage"; value: string } | null;
  } | null>(null);
  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [searchMode, setSearchMode] = useState<"local" | "myna">("local");
  const [mynaHits, setMynaHits] = useState<
    Array<{ file_name?: string; page?: number; snippet?: string }>
  >([]);

  // Family inline expansion + inspector sibling cache
  const [expandedFamilies, setExpandedFamilies] = useState<Record<string, boolean>>({});
  const [selectedFamilyOverride, setSelectedFamilyOverride] = useState<{
    parentEntry: DossierEntry;
    activeMember: DossierEntry;
  } | null>(null);

  // Selection, multi-select & batch operations
  const [selectedId, setSelectedId] = useState<number | null>(initialEntryId ?? null);
  const [checkedIds, setCheckedIds] = useState<Set<number>>(new Set());
  const [lastCheckedId, setLastCheckedId] = useState<number | null>(null);
  const [batchMatter, setBatchMatter] = useState<string>("");
  const [batchStage, setBatchStage] = useState<string>("");
  const [batchBusy, setBatchBusy] = useState(false);
  const [localCreatedMatters, setLocalCreatedMatters] = useState<Matter[]>([]);
  const [quickCaseTarget, setQuickCaseTarget] = useState<"batch" | "inspector" | null>(null);

  const allMatters = useMemo(() => {
    const map = new Map<string, Matter>();
    for (const m of localCreatedMatters) map.set(m.matterCode, m);
    for (const m of matters) {
      if (!map.has(m.matterCode)) map.set(m.matterCode, m);
    }
    return Array.from(map.values());
  }, [localCreatedMatters, matters]);

  // Virtual scroll state
  const listScrollRef = useRef<HTMLDivElement | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(520);

  // Modals / Popovers
  const [savingViewOpen, setSavingViewOpen] = useState(false);
  const [newViewName, setNewViewName] = useState("");
  const [collectionModalOpen, setCollectionModalOpen] = useState(false);
  const [newCollectionName, setNewCollectionName] = useState("");
  const [newCollectionKind, setNewCollectionKind] = useState<"submission" | "hearing_pack">("submission");
  const [newCollectionNote, setNewCollectionNote] = useState("");
  const [relinkModalRoot, setRelinkModalRoot] = useState<DossierRoot | null>(null);
  const [relinkPathInput, setRelinkPathInput] = useState("");
  const [manifestModalOpen, setManifestModalOpen] = useState(false);
  const [manifestPathInput, setManifestPathInput] = useState("");
  const [virtualRootInput, setVirtualRootInput] = useState("");
  const [manifestLabelInput, setManifestLabelInput] = useState("");
  const [manifestMatterInput, setManifestMatterInput] = useState("");

  // Inspector state
  const [inspect, setInspect] = useState<DossierInspectResult | null>(null);
  const [quickLookOpen, setQuickLookOpen] = useState(false);
  const [inspectorCollapsed, setInspectorCollapsed] = useState(false);
  const [splitPreview, setSplitPreview] = useViewMemory<boolean>("dossier.splitPreview", true);
  const [evidenceModalCollection, setEvidenceModalCollection] =
    useState<DossierCollectionSummary | null>(null);
  const [editMatter, setEditMatter] = useState("");
  const [editStage, setEditStage] = useState("");
  const [editParty, setEditParty] = useState("");
  const [editEvidenceNo, setEditEvidenceNo] = useState("");
  const [editFormTags, setEditFormTags] = useState("");
  const [editDocDate, setEditDocDate] = useState("");
  const [editVersionLabel, setEditVersionLabel] = useState("");
  const [editNotes, setEditNotes] = useState("");
  const [editLangVariant, setEditLangVariant] = useState("ZH");
  const [editAudienceScope, setEditAudienceScope] = useState("official");
  const [editTranslationStatus, setEditTranslationStatus] = useState("none");
  const [linkPartnerId, setLinkPartnerId] = useState("");
  const [partnerCandidates, setPartnerCandidates] = useState<DossierEntry[]>([]);
  const [physicalRenaming, setPhysicalRenaming] = useState(false);
  const [statusBanner, setStatusBanner] = useState<string | null>(null);
  const [confirmRemoveRootId, setConfirmRemoveRootId] = useState<number | null>(null);
  const [confirmDeleteCollectionId, setConfirmDeleteCollectionId] = useState<number | null>(null);
  const [exportMenuOpen, setExportMenuOpen] = useState(false);
  const exportMenuRef = useRef<HTMLDivElement | null>(null);
  const pendingScrollEntryIdRef = useRef<number | null>(initialEntryId ?? null);

  useOverlayEscape(quickLookOpen && Boolean(selectedId), () => setQuickLookOpen(false));
  useOverlayEscape(Boolean(relinkModalRoot), () => setRelinkModalRoot(null));
  useOverlayEscape(manifestModalOpen, () => setManifestModalOpen(false));
  useOverlayEscape(collectionModalOpen, () => setCollectionModalOpen(false));
  useOverlayEscape(savingViewOpen, () => setSavingViewOpen(false));
  useOverlayEscape(syncDrawerOpen, () => setSyncDrawerOpen(false));
  useOverlayEscape(exportMenuOpen, () => setExportMenuOpen(false));
  const { shouldRender: qlShouldRender, state: qlState } = useAnimatedPresence(quickLookOpen, 160);

  useEffect(() => {
    if (!exportMenuOpen) return;
    const onMouseDown = (e: MouseEvent) => {
      if (exportMenuRef.current && !exportMenuRef.current.contains(e.target as Node)) {
        setExportMenuOpen(false);
      }
    };
    window.addEventListener("mousedown", onMouseDown);
    return () => window.removeEventListener("mousedown", onMouseDown);
  }, [exportMenuOpen]);

  useEffect(() => {
    if (initialMatterFilter !== undefined) setMatterFilter(initialMatterFilter);
  }, [initialMatterFilter]);

  useEffect(() => {
    if (initialEntryId) {
      setSelectedId(initialEntryId);
      pendingScrollEntryIdRef.current = initialEntryId;
    }
  }, [initialEntryId]);

  // 180ms debounced local search
  useEffect(() => {
    if (searchMode !== "local") return;
    const t = window.setTimeout(() => {
      setDebouncedSearch(search);
    }, 180);
    return () => window.clearTimeout(t);
  }, [search, searchMode]);

  const currentQueryBase = useMemo<DossierQueryRequest>(
    () =>
      serializeDossierViewQuery(
        {
          matterFilter,
          rootId,
          relDirPrefix,
          stageFolder,
          partyRole,
          pinFilter,
          collectionId,
          extFilter,
          langFilter,
          smartView,
          sortBy,
          groupByFamily,
          search: debouncedSearch,
        },
        searchMode
      ),
    [
      matterFilter,
      rootId,
      relDirPrefix,
      stageFolder,
      partyRole,
      pinFilter,
      collectionId,
      extFilter,
      langFilter,
      smartView,
      searchMode,
      debouncedSearch,
      sortBy,
      groupByFamily,
    ]
  );

  const currentQueryJson = useMemo(() => JSON.stringify(currentQueryBase), [currentQueryBase]);

  const zoomTier = resolveDossierZoomTier(viewDensity, galleryZoom);
  const setZoomTier = useCallback(
    (next: DossierZoomTier) => {
      if (next === "gallery") {
        setGalleryZoom(true);
      } else {
        setGalleryZoom(false);
        setViewDensity(next);
      }
    },
    [setGalleryZoom, setViewDensity]
  );

  useWheelZoom({
    containerRef: listScrollRef,
    levels: DOSSIER_ZOOM_LEVELS,
    current: zoomTier,
    onChange: setZoomTier,
    enabled: searchMode === "local",
  });

  useEffect(() => {
    setManualInboxOpen(null);
  }, [matterFilter, stageFolder]);

  const loadList = useCallback(
    async (resetScroll = false) => {
      setLoading(true);
      setError(null);
      try {
        const [sum, pageRes, changesRes, unfiledRes] = await Promise.all([
          api.dossierSummary(),
          api.dossierQueryPage({
            ...currentQueryBase,
            offset: 0,
            limit: 2500,
          }),
          api.dossierListSyncChanges(undefined, false, 100).catch(() => []),
          api.dossierList({ smartView: "unfiled", limit: 80 }).catch(() => []),
        ]);
        setSummary(sum);
        setPage(pageRes);
        setEntries(pageRes.items);
        setSyncChanges(changesRes);
        setUnfiledInboxEntries(unfiledRes);
        if (resetScroll && listScrollRef.current) {
          listScrollRef.current.scrollTop = 0;
          setScrollTop(0);
        }
        setSelectedId((prev) => {
          const pendingId = pendingScrollEntryIdRef.current;
          const target = pendingId ?? prev;
          if (
            target &&
            pageRes.items.some(
              (x) =>
                x.id === target ||
                x.familyMembers?.some((m) => m.id === target)
            )
          ) {
            return target;
          }
          if (prev && pageRes.items.some((x) => x.id === prev)) return prev;
          return pageRes.items[0]?.id ?? null;
        });
      } catch (e) {
        setError(String(e));
      } finally {
        setLoading(false);
      }
    },
    [currentQueryBase]
  );

  useEffect(() => {
    void loadList(refreshRevision === 0);
  }, [loadList, refreshRevision]);

  const handleLoadMore = async () => {
    if (!page?.hasMore || loadingMore) return;
    setLoadingMore(true);
    try {
      const next = await api.dossierQueryPage({
        ...currentQueryBase,
        offset: entries.length,
        limit: 2500,
      });
      setPage(next);
      setEntries((prev) => [...prev, ...next.items]);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoadingMore(false);
    }
  };

  // Build virtualized display rows (top-level items + inline expanded family sub-rows)
  const displayRows = useMemo<DisplayRow[]>(() => {
    const mainH = viewDensity === "table" ? 44 : 82;
    const subH = viewDensity === "table" ? 38 : 46;
    const rows: DisplayRow[] = [];
    for (const item of entries) {
      const fKey = item.familyKey || `id-${item.id}`;
      rows.push({
        kind: "item",
        entry: item,
        rowKey: `item-${item.id}`,
        familyGroupKey: fKey,
        height: mainH,
      });
      if (groupByFamily && item.familyCount > 1 && expandedFamilies[fKey] && item.familyMembers?.length) {
        for (const mem of item.familyMembers) {
          if (mem.id === item.id) continue;
          rows.push({
            kind: "family_member",
            entry: mem,
            parentEntry: item,
            rowKey: `fam-${item.id}-${mem.id}`,
            familyGroupKey: fKey,
            height: subH,
          });
        }
      }
    }
    return rows;
  }, [entries, expandedFamilies, groupByFamily, viewDensity]);

  const { offsets, totalHeight } = useMemo(() => {
    const offs = new Array<number>(displayRows.length);
    let y = 0;
    for (let i = 0; i < displayRows.length; i++) {
      offs[i] = y;
      y += displayRows[i].height;
    }
    return { offsets: offs, totalHeight: y };
  }, [displayRows]);

  // Measure list viewport cleanly with ResizeObserver
  useEffect(() => {
    const el = listScrollRef.current;
    if (!el) return;
    const updateH = () => {
      if (el.clientHeight > 0) setViewportHeight(el.clientHeight);
    };
    updateH();
    if (typeof ResizeObserver !== "undefined") {
      const ro = new ResizeObserver(updateH);
      ro.observe(el);
      return () => ro.disconnect();
    }
    window.addEventListener("resize", updateH);
    return () => window.removeEventListener("resize", updateH);
  }, [inspectorCollapsed, entries.length]);

  const { renderStart, renderEnd } = useMemo(() => {
    const total = displayRows.length;
    if (total === 0) return { renderStart: 0, renderEnd: 0 };
    // Binary search first row overlapping scrollTop
    let lo = 0;
    let hi = total - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      const bottom = offsets[mid] + displayRows[mid].height;
      if (bottom <= scrollTop) {
        lo = mid + 1;
      } else {
        hi = mid;
      }
    }
    const startIdx = Math.max(0, lo - 10);
    const limitBottom = scrollTop + Math.max(viewportHeight, 480);
    let endIdx = lo;
    while (endIdx < total && offsets[endIdx] < limitBottom) {
      endIdx++;
    }
    return { renderStart: startIdx, renderEnd: Math.min(total, endIdx + 10) };
  }, [displayRows, offsets, scrollTop, viewportHeight]);

  // Resolve active selected entry (supporting both top-level & expanded family sub-members)
  const selected = useMemo(() => {
    if (selectedId === null) return null;
    for (const row of displayRows) {
      if (row.entry.id === selectedId) return row.entry;
    }
    if (selectedFamilyOverride && selectedFamilyOverride.activeMember.id === selectedId) {
      return selectedFamilyOverride.activeMember;
    }
    return null;
  }, [displayRows, selectedId, selectedFamilyOverride]);

  const selectedFamilyMembers = useMemo(() => {
    if (!selected) return [];
    if (selected.familyMembers && selected.familyMembers.length > 0) {
      return selected.familyMembers;
    }
    if (
      selectedFamilyOverride &&
      selectedFamilyOverride.parentEntry.familyMembers?.some((m) => m.id === selected.id)
    ) {
      return selectedFamilyOverride.parentEntry.familyMembers;
    }
    if (selected.familyKey && !selected.familyDetached) {
      const parent = entries.find(
        (e) =>
          e.id === selected.id ||
          e.familyMembers?.some((m) => m.id === selected.id)
      );
      if (parent?.familyMembers?.length) return parent.familyMembers;
      const matches = entries.filter((e) => e.familyKey === selected.familyKey);
      if (matches.length > 1) return matches;
    }
    return [];
  }, [selected, selectedFamilyOverride, entries]);

  useEffect(() => {
    if (!selected) {
      setInspect(null);
      return;
    }
    setEditMatter(selected.matterCode);
    setEditStage(selected.stageFolder);
    setEditParty(selected.partyRole);
    setEditEvidenceNo(selected.evidenceNo);
    setEditFormTags(selected.formTags);
    setEditDocDate(selected.docDate);
    setEditVersionLabel(selected.versionLabel || "");
    setEditNotes(selected.notes);
    setEditLangVariant(selected.langVariant || "ZH");
    setEditAudienceScope(selected.audienceScope || "official");
    setEditTranslationStatus(selected.translationStatus || "none");
    setLinkPartnerId("");
    api
      .dossierInspect(selected.fullPath)
      .then(setInspect)
      .catch(() => setInspect(null));
  }, [selected?.id, selected?.fullPath]);

  // Fetch matter-scoped partner candidates independently of active langFilter (e.g., EN partners when langFilter="ZH")
  useEffect(() => {
    if (!selected || selected.counterpartEntryId) {
      setPartnerCandidates([]);
      return;
    }
    let cancelled = false;
    api
      .dossierList({
        matterCode: selected.matterCode || undefined,
        limit: 300,
      })
      .then((rows) => {
        if (!cancelled) {
          setPartnerCandidates(rows.filter((x) => x.id !== selected.id));
        }
      })
      .catch(() => {
        if (!cancelled) setPartnerCandidates([]);
      });
    return () => {
      cancelled = true;
    };
  }, [selected?.id, selected?.matterCode, selected?.counterpartEntryId]);

  // Auto-scroll virtual list to keep selected row visible when navigating via keyboard
  const scrollToRowIndex = useCallback(
    (idx: number) => {
      const el = listScrollRef.current;
      if (!el || idx < 0 || idx >= displayRows.length) return;
      const rowTop = offsets[idx];
      const rowBottom = rowTop + displayRows[idx].height;
      if (rowTop < el.scrollTop) {
        el.scrollTop = rowTop;
      } else if (rowBottom > el.scrollTop + el.clientHeight) {
        el.scrollTop = Math.max(0, rowBottom - el.clientHeight);
      }
    },
    [displayRows, offsets]
  );

  // Scroll virtualized dossier list to initialEntryId once entries load
  useEffect(() => {
    const targetId = pendingScrollEntryIdRef.current;
    if (!targetId || displayRows.length === 0) return;
    const directIdx = displayRows.findIndex((r) => r.entry.id === targetId);
    if (directIdx !== -1) {
      pendingScrollEntryIdRef.current = null;
      const raf = window.requestAnimationFrame(() => {
        scrollToRowIndex(directIdx);
      });
      return () => window.cancelAnimationFrame(raf);
    }
    const parentWithMember = entries.find((e) =>
      e.familyMembers?.some((m) => m.id === targetId)
    );
    if (parentWithMember) {
      const fk = parentWithMember.familyKey || `id-${parentWithMember.id}`;
      const member = parentWithMember.familyMembers?.find((m) => m.id === targetId);
      if (member) {
        setSelectedFamilyOverride({ parentEntry: parentWithMember, activeMember: member });
      }
      if (!expandedFamilies[fk]) {
        setExpandedFamilies((prev) => ({ ...prev, [fk]: true }));
      }
    }
  }, [displayRows, entries, expandedFamilies, scrollToRowIndex]);

  const quickLookRowIndex = useMemo(
    () => (selectedId !== null ? displayRows.findIndex((r) => r.entry.id === selectedId) : -1),
    [displayRows, selectedId]
  );

  const stepQuickLook = useCallback(
    (dir: -1 | 1) => {
      const nextIdx = getQuickLookAdjacentIndex(displayRows.length, quickLookRowIndex, dir);
      if (nextIdx === null) return;
      const nextRow = displayRows[nextIdx];
      if (!nextRow) return;
      setSelectedId(nextRow.entry.id);
      if (nextRow.kind === "family_member") {
        setSelectedFamilyOverride({
          parentEntry: nextRow.parentEntry,
          activeMember: nextRow.entry,
        });
      } else {
        setSelectedFamilyOverride(null);
      }
      scrollToRowIndex(nextIdx);
    },
    [displayRows, quickLookRowIndex, scrollToRowIndex]
  );

  useEffect(() => {
    if (!quickLookOpen || !selected) return;
    const onQlKey = (e: KeyboardEvent) => {
      if (isImeComposing(e)) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        stepQuickLook(-1);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        stepQuickLook(1);
      }
    };
    window.addEventListener("keydown", onQlKey);
    return () => window.removeEventListener("keydown", onQlKey);
  }, [quickLookOpen, selected, stepQuickLook]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (isImeComposing(e) || hasOpenOverlay()) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (e.code === "Space" && selected) {
        e.preventDefault();
        setQuickLookOpen(true);
        return;
      }
      if (displayRows.length === 0) return;
      const idx = displayRows.findIndex((x) => x.entry.id === selectedId);
      if (e.key === "j") {
        const nextIdx = Math.min(displayRows.length - 1, Math.max(0, idx + 1));
        const next = displayRows[nextIdx];
        if (next) {
          setSelectedId(next.entry.id);
          scrollToRowIndex(nextIdx);
        }
      } else if (e.key === "k") {
        const prevIdx = Math.max(0, idx - 1);
        const prev = displayRows[prevIdx];
        if (prev) {
          setSelectedId(prev.entry.id);
          scrollToRowIndex(prevIdx);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [displayRows, selectedId, selected, scrollToRowIndex]);

  const activeRoot = useMemo(
    () => summary?.roots.find((r) => r.id === rootId) ?? null,
    [summary, rootId]
  );

  const activeCollection = useMemo(
    () => summary?.collections.find((c) => c.id === collectionId) ?? null,
    [summary, collectionId]
  );

  const matterCountMap = useMemo(() => {
    const m = new Map<string, number>();
    for (const mc of summary?.matterCounts ?? []) {
      m.set(mc.matterCode, mc.count);
    }
    return m;
  }, [summary]);

  const pinCountMap = useMemo(() => {
    const m = new Map<string, number>();
    for (const pc of summary?.pinCounts ?? []) {
      m.set(pc.label, pc.count);
    }
    return m;
  }, [summary]);

  const handleToggleCheck = (id: number, shiftKey: boolean) => {
    setCheckedIds((prev) => {
      const next = new Set(prev);
      if (shiftKey && lastCheckedId !== null) {
        const idxA = displayRows.findIndex((r) => r.entry.id === lastCheckedId);
        const idxB = displayRows.findIndex((r) => r.entry.id === id);
        if (idxA !== -1 && idxB !== -1) {
          const [lo, hi] = idxA <= idxB ? [idxA, idxB] : [idxB, idxA];
          for (let i = lo; i <= hi; i++) {
            next.add(displayRows[i].entry.id);
          }
          return next;
        }
      }
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
    setLastCheckedId(id);
  };

  const allVisibleChecked =
    entries.length > 0 && entries.every((e) => checkedIds.has(e.id));

  const toggleAllVisible = () => {
    if (allVisibleChecked) {
      setCheckedIds(new Set());
    } else {
      setCheckedIds(new Set(entries.map((e) => e.id)));
    }
  };

  const toggleFamilyExpand = (item: DossierEntry, ev: React.MouseEvent) => {
    ev.stopPropagation();
    const fk = item.familyKey || `id-${item.id}`;
    setExpandedFamilies((prev) => ({ ...prev, [fk]: !prev[fk] }));
  };

  const handleSyncRoots = async () => {
    setLoading(true);
    try {
      const s = await api.dossierSync();
      setSummary(s);
      await loadList();
      onRefreshWorkbench();
      onTriggerSeal("卷宗索引同步完成", `共索引 ${s.totalCount} 份真实材料（未改动原件）`, "gold");
    } catch (e) {
      setError(String(e));
      onTriggerSeal("卷宗索引同步失败", String(e), "oxblood");
    } finally {
      setLoading(false);
    }
  };

  const handleAuditCloudSync = async (targetRootId?: number) => {
    setAuditingCloud(true);
    try {
      const res = await api.dossierAuditCloudSync(targetRootId);
      await loadList();
      onRefreshWorkbench();
      onTriggerSeal(
        "网盘同步跟进巡检完成",
        `新增 ${res.addedCount} · 更新 ${res.modifiedCount} · 待下载占位 ${res.pendingCloudCount}`,
        res.pendingCloudCount > 0 ? "oxblood" : "gold"
      );
    } catch (e) {
      setError(String(e));
      onTriggerSeal("网盘巡检失败", String(e), "oxblood");
    } finally {
      setAuditingCloud(false);
    }
  };

  const handleAckAllSyncChanges = async (ids?: number[]) => {
    try {
      await api.dossierAckSyncChanges(ids);
      await loadList();
      onTriggerSeal("已确认网盘变更记录", ids?.length ? `已标记 ${ids.length} 条为已知晓` : "未确认队列已清零", "gold");
    } catch (e) {
      onTriggerSeal("确认变更失败", String(e), "oxblood");
    }
  };

  const handleRematchAll = async () => {
    setRematching(true);
    try {
      const updated = await api.dossierRematchAll(true);
      await loadList();
      onRefreshWorkbench();
      onTriggerSeal("已按实时案件库重新归案", `新匹配 ${updated} 份材料`, "gold");
    } catch (e) {
      onTriggerSeal("动态归案匹配失败", String(e), "oxblood");
    } finally {
      setRematching(false);
    }
  };

  const handleComputeHashes = async (targetRootId?: number) => {
    setHashing(true);
    try {
      const n = await api.dossierComputeHashes(targetRootId, 50);
      await loadList();
      onTriggerSeal("指纹哈希计算完成", `新生成 ${n} 份材料的 SHA-256 跨案查重指纹`, "gold");
    } catch (e) {
      onTriggerSeal("哈希计算失败", String(e), "oxblood");
    } finally {
      setHashing(false);
    }
  };

  const handleMountFolder = async () => {
    try {
      const folders = await api.pickLocalPaths(true, false);
      if (!folders.length) return;
      await api.dossierAddRoot("", folders[0], matterFilter || undefined);
      await loadList();
      onRefreshWorkbench();
      onTriggerSeal("案卷目录已挂载", folders[0], "gold");
    } catch (e) {
      onTriggerSeal("挂载案卷目录失败", String(e), "oxblood");
    }
  };

  const handleSaveMeta = async () => {
    if (!selected) return;
    try {
      await api.dossierUpdate(selected.id, {
        matterCode: editMatter,
        stageFolder: editStage,
        partyRole: editParty,
        evidenceNo: editEvidenceNo,
        formTags: editFormTags,
        docDate: editDocDate,
        versionLabel: editVersionLabel,
        notes: editNotes,
        langVariant: editLangVariant,
        audienceScope: editAudienceScope,
        translationStatus: editTranslationStatus,
      });
      await loadList();
      onRefreshWorkbench();
      setStatusBanner("已保存材料编目信息");
      window.setTimeout(() => setStatusBanner(null), 2400);
    } catch (e) {
      onTriggerSeal("保存编目信息失败", String(e), "oxblood");
    }
  };

  const handleQuickPinToggle = async (label: string) => {
    if (!selected) return;
    try {
      const nextPin = selected.pinLabel === label ? "" : label;
      await api.dossierUpdate(selected.id, { pinLabel: nextPin });
      await loadList();
      onTriggerSeal(
        nextPin ? `已标记「${nextPin}」` : "已取消重点标签",
        selected.originalName,
        "gold"
      );
    } catch (e) {
      onTriggerSeal("重点标签更新失败", String(e), "oxblood");
    }
  };

  const handleToggleFamilyDetached = async () => {
    if (!selected) return;
    try {
      const next = !selected.familyDetached;
      await api.dossierUpdate(selected.id, { familyDetached: next });
      await loadList();
      onTriggerSeal(
        next ? "已将该文件拆出独立成项" : "已恢复自动同族聚合",
        selected.originalName,
        "gold"
      );
    } catch (e) {
      onTriggerSeal("同族拆分操作失败", String(e), "oxblood");
    }
  };

  const handleToggleStar = async (e: DossierEntry) => {
    try {
      await api.dossierUpdate(e.id, { starred: !e.starred });
      await loadList();
    } catch (err) {
      onTriggerSeal("星标更新失败", String(err), "oxblood");
    }
  };

  const handleBatchApply = async (patch: {
    matterCode?: string;
    stageFolder?: string;
    pinLabel?: string;
    starred?: boolean;
  }) => {
    if (checkedIds.size === 0 || batchBusy) return;
    setBatchBusy(true);
    try {
      const updated = await api.dossierBatchUpdate({
        entryIds: Array.from(checkedIds),
        ...patch,
      });
      await loadList();
      onRefreshWorkbench();
      onMutated?.();
      onTriggerSeal(`已批量更新 ${updated} 份卷宗`, undefined, "gold");
    } catch (e) {
      onTriggerSeal("批量更新失败", String(e), "oxblood");
    } finally {
      setBatchBusy(false);
    }
  };

  const handleSaveCurrentView = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newViewName.trim()) return;
    try {
      const payload: DossierQueryRequest = {
        ...currentQueryBase,
      };
      const saved = await api.dossierSaveView(newViewName.trim(), JSON.stringify(payload));
      setNewViewName("");
      setSavingViewOpen(false);
      await loadList();
      onTriggerSeal("常用视图已保存", saved.name, "gold");
    } catch (err) {
      onTriggerSeal("保存常用视图失败", String(err), "oxblood");
    }
  };

  const handleApplySavedView = (view: DossierSavedView) => {
    try {
      const restored = deserializeDossierSavedView(view.queryJson);
      setMatterFilter(restored.matterFilter);
      setRootId(restored.rootId);
      setRelDirPrefix(restored.relDirPrefix);
      setStageFolder(restored.stageFolder);
      setPartyRole(restored.partyRole);
      setPinFilter(restored.pinFilter);
      setCollectionId(restored.collectionId);
      setExtFilter(restored.extFilter);
      setLangFilter(restored.langFilter);
      setSmartView(restored.smartView);
      setSortBy(restored.sortBy);
      setGroupByFamily(restored.groupByFamily);
      setSearch(restored.search);
      setDebouncedSearch(restored.search);
      setSearchMode("local");
      onTriggerSeal(`已切换视图「${view.name}」`, undefined, "gold");
    } catch {
      onTriggerSeal("视图解析失败", view.name, "oxblood");
    }
  };

  const handleCreateCollection = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newCollectionName.trim()) return;
    const ids =
      checkedIds.size > 0
        ? Array.from(checkedIds)
        : entries.slice(0, 100).map((x) => x.id);
    if (ids.length === 0) {
      onTriggerSeal("无法创建冻存批次", "请先勾选材料或确保当前筛选不为空", "oxblood");
      return;
    }
    try {
      const created = await api.dossierCreateCollection({
        name: newCollectionName.trim(),
        kind: newCollectionKind,
        matterCode: matterFilter || undefined,
        note: newCollectionNote.trim() || undefined,
        entryIds: ids,
      });
      setCollectionModalOpen(false);
      setNewCollectionName("");
      setNewCollectionNote("");
      setCollectionId(created.id);
      await loadList();
      onTriggerSeal(
        "提交批次快照已冻存",
        `${created.name}（固定 ${created.itemCount} 份材料原貌）`,
        "gold"
      );
    } catch (err) {
      onTriggerSeal("创建冻存批次失败", String(err), "oxblood");
    }
  };

  const handleSubmitRelink = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!relinkModalRoot || !relinkPathInput.trim()) return;
    try {
      const updated = await api.dossierRelinkRoot(relinkModalRoot.id, relinkPathInput.trim());
      setRelinkModalRoot(null);
      await loadList();
      onTriggerSeal(
        "卷宗根目录重定位完成",
        `${updated.label} -> ${updated.rootPath}`,
        "gold"
      );
    } catch (err) {
      onTriggerSeal("根目录重定位失败", String(err), "oxblood");
    }
  };

  const handleSubmitManifest = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!manifestPathInput.trim() || !virtualRootInput.trim() || !manifestLabelInput.trim()) {
      return;
    }
    try {
      const n = await api.dossierImportManifest(
        manifestPathInput.trim(),
        virtualRootInput.trim(),
        manifestLabelInput.trim(),
        manifestMatterInput.trim() || undefined
      );
      setManifestModalOpen(false);
      await loadList();
      onRefreshWorkbench();
      onTriggerSeal("已导入只读 manifest 索引", `共写入 ${n} 条编目记录`, "gold");
    } catch (err) {
      onTriggerSeal("manifest 导入失败", String(err), "oxblood");
    }
  };

  const handleExportCatalog = async (fmt: "html" | "md" | "csv") => {
    setExportMenuOpen(false);
    try {
      const res = await api.dossierExportCatalog(matterFilter || undefined, fmt);
      onTriggerSeal(`卷宗编目清单已生成 (${fmt.toUpperCase()})`, res.path, "gold");
      setStatusBanner(`已导出：${res.path}`);
    } catch (err) {
      onTriggerSeal("导出编目清单失败", String(err), "oxblood");
    }
  };

  const handleMynaSearch = async (e: React.FormEvent) => {
    e.preventDefault();
    if (searchMode !== "myna" || !search.trim()) return;
    try {
      const res = await api.mynaSearch(search.trim(), 18);
      setMynaHits(
        Array.isArray(res.hits)
          ? (res.hits as Array<{ file_name?: string; page?: number; snippet?: string }>)
          : []
      );
    } catch (err) {
      onTriggerSeal("Myna 正文检索失败", String(err), "oxblood");
    }
  };

  const handleResetAllFilters = () => {
    const reset = resetDossierFilters({ sortBy, groupByFamily });
    setSearch(reset.search);
    setDebouncedSearch(reset.search);
    setMatterFilter(reset.matterFilter);
    setRootId(reset.rootId);
    setRelDirPrefix(reset.relDirPrefix);
    setStageFolder(reset.stageFolder);
    setPartyRole(reset.partyRole);
    setPinFilter(reset.pinFilter);
    setCollectionId(reset.collectionId);
    setExtFilter(reset.extFilter);
    setLangFilter(reset.langFilter);
    setSmartView(reset.smartView);
  };

  const handleClearLocalFilters = useCallback(() => {
    setSearch("");
    setDebouncedSearch("");
    setRelDirPrefix("");
    setStageFolder("");
    setPartyRole("");
    setPinFilter("");
    setCollectionId(undefined);
    setExtFilter("");
    setLangFilter("");
    setSmartView("all");
    setStatusBanner("已清除当前局部筛选条件");
    window.setTimeout(() => setStatusBanner(null), 1600);
  }, []);

  const unfiledPoolItems = useMemo(() => {
    const map = new Map<number, DossierEntry>();
    for (const e of entries) {
      if (isDossierEntryUnfiled(e)) map.set(e.id, e);
    }
    for (const e of unfiledInboxEntries) {
      if (isDossierEntryUnfiled(e)) map.set(e.id, e);
    }
    return Array.from(map.values());
  }, [entries, unfiledInboxEntries]);

  const filedEntriesCount = useMemo(
    () => entries.filter((e) => !isDossierEntryUnfiled(e)).length,
    [entries]
  );

  const inboxCollapsed = shouldAutoCollapseCompanionPool(filedEntriesCount, manualInboxOpen);

  const handleSelectRow = useCallback(
    (row: DisplayRow) => {
      setSelectedId(row.entry.id);
      if (row.kind === "family_member") {
        setSelectedFamilyOverride({
          parentEntry: row.parentEntry,
          activeMember: row.entry,
        });
      } else {
        setSelectedFamilyOverride(null);
      }
      setInspectorCollapsed(false);
      setSplitPreview(true);
    },
    [setSplitPreview]
  );

  const handleDropUnfiledToTarget = useCallback(
    async (entry: DossierEntry, targetRaw: string | null) => {
      const target = parseDossierDropTarget(targetRaw);
      if (!target) return;
      try {
        if (target.kind === "matter") {
          const nextStage =
            entry.stageFolder && entry.stageFolder !== "待归类"
              ? entry.stageFolder
              : "03 证据材料";
          await api.dossierUpdate(entry.id, {
            matterCode: target.value,
            stageFolder: nextStage,
          });
          await api.createEvent({
            matterCode: target.value,
            category: "卷宗归档",
            title: `归档材料：${entry.originalName}`,
            detail: `从待归类收件箱归入案件 ${target.value}（${nextStage}）`,
            localFilePath: entry.fullPath,
          });
          onTriggerSeal("已归入案件", `${entry.originalName} → ${target.value}`, "gold");
        } else {
          const targetMatter = entry.matterCode || matterFilter || "";
          await api.dossierUpdate(entry.id, {
            stageFolder: target.value,
            ...(targetMatter && !entry.matterCode ? { matterCode: targetMatter } : {}),
          });
          if (targetMatter) {
            await api.createEvent({
              matterCode: targetMatter,
              category: "卷宗归档",
              title: `归入阶段「${target.value}」：${entry.originalName}`,
              detail: `拖拽材料归入阶段目录 ${target.value}`,
              localFilePath: entry.fullPath,
            });
          }
          onTriggerSeal("已归入阶段目录", `${entry.originalName} → ${target.value}`, "gold");
        }
        await loadList();
        onRefreshWorkbench();
        onMutated?.();
      } catch (err) {
        onTriggerSeal("归档失败", String(err), "oxblood");
      }
    },
    [matterFilter, loadList, onRefreshWorkbench, onMutated, onTriggerSeal]
  );

  const openDefaultLocalPath = useCallback(
    (fullPath: string) => {
      void api
        .openLocalPath(fullPath, false)
        .catch((e) => onTriggerSeal(`打开路径失败：${String(e)}`, undefined, "oxblood"));
    },
    [onTriggerSeal]
  );

  const isFiltered = isDossierFiltered({
    search,
    matterFilter,
    rootId,
    relDirPrefix,
    stageFolder,
    partyRole,
    pinFilter,
    collectionId,
    extFilter,
    langFilter,
    smartView,
  });

  const breadcrumbSegments = useMemo(() => {
    if (!relDirPrefix) return [];
    const parts = relDirPrefix.split("/").filter(Boolean);
    return parts.map((name, idx) => ({
      name,
      relDir: parts.slice(0, idx + 1).join("/"),
    }));
  }, [relDirPrefix]);

  return (
    <div
      className={`casy-dossier-grid ${inspectorCollapsed ? "is-inspector-collapsed" : ""}`}
      style={{
        height: "calc(100vh - 108px)",
        gridTemplateColumns:
          !inspectorCollapsed && splitPreview
            ? "204px minmax(280px, 1fr) minmax(420px, 46%)"
            : undefined,
      }}
    >
      {/* Left Rail: Matter, Saved Views, Smart Views, Pin Labels, Collections, Tree/Stage, Roots */}
      <div className="ui-card" style={{ display: "flex", flexDirection: "column", overflow: "hidden" }}>
        <div
          style={{
            padding: 10,
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            flexDirection: "column",
            gap: 6,
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-text-secondary)", letterSpacing: "0.05em" }}>
              按案件筛选
            </span>
            <span className="tabular-nums" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
              {summary?.totalCount ?? 0} 份 / {summary?.familyCount ?? 0} 族
            </span>
          </div>
          <CustomSelect
            compact
            width="100%"
            value={matterFilter}
            onChange={(val) => {
              setMatterFilter(val);
            }}
            options={[
              { value: "", label: `全部案件 (${summary?.totalCount ?? 0})` },
              ...matters.map((m) => ({
                value: m.matterCode,
                label: `${m.matterCode} (${matterCountMap.get(m.matterCode) ?? 0}) · ${m.clientGroup}`,
              })),
            ]}
          />
          {matters.length > 0 && (
            <div style={{ display: "flex", flexWrap: "wrap", gap: 4, maxHeight: 74, overflowY: "auto" }}>
              {matters.slice(0, 12).map((m) => {
                const active = matterFilter === m.matterCode;
                const isDropTarget =
                  unfiledDrag?.hoverTarget?.kind === "matter" &&
                  unfiledDrag.hoverTarget.value === m.matterCode;
                return (
                  <button
                    key={m.matterCode}
                    type="button"
                    data-dossier-matter={m.matterCode}
                    data-dossier-drop={`matter:${m.matterCode}`}
                    className={`${active ? "pill-btn is-active" : "pill-btn"} ${isDropTarget ? "dossier-drop-active" : ""}`}
                    style={{ fontSize: 10.5, padding: "2px 6px" }}
                    onClick={() => setMatterFilter(active ? "" : m.matterCode)}
                    title={`${m.matterCode} · ${m.title}${unfiledDrag ? "（松开鼠标归入此案）" : ""}`}
                  >
                    <span className="font-mono-code">{m.matterCode}</span>
                    <span className="tabular-nums" style={{ opacity: 0.78 }}>
                      {matterCountMap.get(m.matterCode) ?? 0}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
          {sandboxMode && onSeedMegaDossier && (
            <button
              type="button"
              className="btn-secondary"
              disabled={seedingMega}
              onClick={onSeedMegaDossier}
              style={{ width: "100%", fontSize: 11.5, padding: "5px 8px", justifyContent: "center" }}
              title="在隔离沙盒内一键生成 1,200 份含多格式同族、离线NAS与冻存批次的大卷宗测试样本"
            >
              <FlaskConical size={12} className={seedingMega ? "icon-spin" : undefined} />
              {seedingMega ? "注入 1,200 份中…" : "注入 1,200 份大卷宗压测"}
            </button>
          )}
        </div>

        <div style={{ flex: 1, overflowY: "auto", padding: 9, display: "flex", flexDirection: "column", gap: 12 }}>
          {/* Saved Views */}
          <div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "0 4px 4px" }}>
              <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-text-secondary)" }}>常用视图</span>
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 10.5, padding: "1px 5px", color: "var(--c-primary)" }}
                onClick={() => setSavingViewOpen((v) => !v)}
              >
                <Plus size={11} /> 保存当前
              </button>
            </div>
            {savingViewOpen && (
              <form onSubmit={handleSaveCurrentView} style={{ display: "flex", gap: 4, marginBottom: 5 }}>
                <input
                  className="input-token"
                  style={{ flex: 1, fontSize: 11.5, padding: "3px 7px", minWidth: 0 }}
                  placeholder="视图名称..."
                  value={newViewName}
                  onChange={(e) => setNewViewName(e.target.value)}
                />
                <button type="submit" className="btn-primary" style={{ fontSize: 11, padding: "3px 8px" }}>
                  存
                </button>
              </form>
            )}
            <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
              {(summary?.savedViews ?? []).length === 0 ? (
                <div style={{ fontSize: 11, color: "var(--c-text-placeholder)", padding: "2px 6px" }}>
                  可将高频筛选组合存为常用视图
                </div>
              ) : (
                (summary?.savedViews ?? []).map((v) => {
                  const isActiveView = areSavedViewQueriesEqual(v.queryJson, currentQueryJson);
                  return (
                    <div key={v.id} style={{ display: "flex", alignItems: "center", gap: 2 }}>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{
                          flex: 1,
                          justifyContent: "flex-start",
                          fontSize: 11.5,
                          padding: "4px 6px",
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          whiteSpace: "nowrap",
                          background: isActiveView ? "var(--c-bg-selected)" : undefined,
                          color: isActiveView ? "var(--c-primary)" : undefined,
                          fontWeight: isActiveView ? 600 : undefined,
                        }}
                        onClick={() => handleApplySavedView(v)}
                      >
                        {v.name}
                      </button>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: 2, color: "var(--c-text-placeholder)" }}
                        title="删除视图"
                        onClick={async () => {
                          try {
                            await api.dossierDeleteView(v.id);
                            await loadList();
                          } catch (err) {
                            onTriggerSeal("删除常用视图失败", String(err), "oxblood");
                          }
                        }}
                      >
                        <X size={11} />
                      </button>
                    </div>
                  );
                })
              )}
            </div>
          </div>

          {/* Smart Views */}
          <div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "0 4px 4px" }}>
              <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-text-secondary)" }}>智能视图</span>
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 10.5, padding: "1px 5px", color: "var(--c-primary)" }}
                disabled={rematching}
                onClick={handleRematchAll}
                title="依据最新 SQLite 案件库动态重匹配未归案文件"
              >
                {rematching ? "匹配中..." : "动态归案"}
              </button>
            </div>
            {[
              { id: "all", label: "全部卷宗材料", count: summary?.totalCount ?? 0 },
              { id: "evidence", label: "证据编目册", count: summary?.evidenceCount ?? 0 },
              { id: "starred", label: "核心星标材料", count: summary?.starredCount ?? 0, icon: "star" },
              { id: "pinned", label: "重点标记材料", count: summary?.pinnedCount ?? 0, icon: "tag" },
              { id: "bilingual_gap", label: "双语待办 / 滞后", count: summary?.bilingualGapCount ?? 0, icon: "globe" },
              { id: "unfiled", label: "待归案收件台", count: summary?.unfiledCount ?? 0 },
              { id: "shared", label: "跨案同源 (SHA)", count: summary?.sharedHashCount ?? 0 },
              { id: "offline", label: "离线 NAS 索引", count: summary?.offlineCount ?? 0, icon: "offline" },
            ].map((sv) => {
              const active = smartView === sv.id && !stageFolder && !pinFilter && collectionId === undefined;
              return (
                <button
                  key={sv.id}
                  type="button"
                  onClick={() => {
                    setSmartView(sv.id);
                    setStageFolder("");
                    setPinFilter("");
                    setCollectionId(undefined);
                  }}
                  style={{
                    width: "100%",
                    border: 0,
                    borderRadius: 6,
                    padding: "5px 7px",
                    background: active ? "var(--c-bg-selected)" : "transparent",
                    color: active ? "var(--c-primary)" : "var(--c-text-regular)",
                    fontWeight: active ? 600 : 500,
                    fontSize: 12,
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    cursor: "pointer",
                  }}
                >
                  <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                    {sv.icon === "star" && <Star size={11} />}
                    {sv.icon === "tag" && <Tag size={11} />}
                    {sv.icon === "globe" && <Globe size={11} />}
                    {sv.icon === "offline" && <WifiOff size={11} />}
                    {sv.label}
                  </span>
                  <span className="tabular-nums" style={{ fontSize: 11, opacity: 0.78 }}>{sv.count}</span>
                </button>
              );
            })}
          </div>

          {/* 5 Pin Labels */}
          <div>
            <div style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-text-secondary)", padding: "0 4px 4px" }}>
              重点标记 (5 级)
            </div>
            <div style={{ display: "flex", flexWrap: "wrap", gap: 4 }}>
              {PIN_LABELS.map((pl) => {
                const cnt = pinCountMap.get(pl) ?? 0;
                const active = pinFilter === pl;
                return (
                  <button
                    key={pl}
                    type="button"
                    className={active ? "pill-btn is-active" : "pill-btn"}
                    style={{ fontSize: 11, padding: "2px 7px" }}
                    onClick={() => {
                      setPinFilter(active ? "" : pl);
                      setSmartView("all");
                    }}
                  >
                    {pl} ({cnt})
                  </button>
                );
              })}
            </div>
          </div>

          {/* Frozen Submission Batches */}
          <div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "0 4px 4px" }}>
              <span style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-text-secondary)" }}>
                冻存提交批次
              </span>
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 10.5, padding: "1px 5px", color: "var(--c-primary)" }}
                onClick={() => setCollectionModalOpen(true)}
              >
                <Plus size={11} /> 新建批次
              </button>
            </div>
            <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
              {(summary?.collections ?? []).map((col) => {
                const active = collectionId === col.id;
                return (
                  <div
                    key={col.id}
                    style={{
                      borderRadius: 7,
                      padding: "5px 7px",
                      background: active ? "var(--c-bg-selected)" : "var(--c-bg-subtle)",
                      border: active ? "1px solid var(--c-primary)" : "1px solid transparent",
                      display: "flex",
                      flexDirection: "column",
                      gap: 3,
                    }}
                  >
                    <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 4 }}>
                      <button
                        type="button"
                        onClick={() => {
                          setCollectionId(active ? undefined : col.id);
                          setSmartView("all");
                        }}
                        style={{
                          border: 0,
                          background: "transparent",
                          padding: 0,
                          textAlign: "left",
                          cursor: "pointer",
                          color: active ? "var(--c-primary)" : "var(--c-text-heading)",
                          fontWeight: 600,
                          fontSize: 11.5,
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          whiteSpace: "nowrap",
                          flex: 1,
                        }}
                        title={col.name}
                      >
                        <PackageCheck size={11} style={{ verticalAlign: "-1px", marginRight: 4 }} />
                        {col.name}
                      </button>
                      <span className="tabular-nums" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                        {col.itemCount}
                      </span>
                    </div>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 10.5 }}>
                      <span style={{ color: "var(--c-text-secondary)" }}>{col.matterCode || "跨案"}</span>
                      <div style={{ display: "flex", gap: 4 }}>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 10.5, padding: "1px 5px", color: "var(--c-primary)", fontWeight: 700 }}
                          onClick={() => setEvidenceModalCollection(col)}
                          title="编排证明目的、页数并导出 Word (.docx) 证据目录"
                        >
                          证据目录
                        </button>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 10.5, padding: "1px 5px", color: "var(--c-primary)" }}
                          onClick={async () => {
                            try {
                              const res = await api.dossierExportCollection(col.id);
                              onTriggerSeal("提交批次清册已导出", res.path, "gold");
                              setStatusBanner(`已导出：${res.path}`);
                            } catch (err) {
                              onTriggerSeal("导出提交批次清册失败", String(err), "oxblood");
                            }
                          }}
                        >
                          清册
                        </button>
                        {confirmDeleteCollectionId === col.id ? (
                          <span style={{ display: "inline-flex", alignItems: "center", gap: 3 }}>
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ fontSize: 10, padding: "1px 5px", color: "var(--c-danger)", fontWeight: 700 }}
                              onClick={async () => {
                                setConfirmDeleteCollectionId(null);
                                try {
                                  await api.dossierDeleteCollection(col.id);
                                  if (collectionId === col.id) setCollectionId(undefined);
                                  await loadList();
                                  onTriggerSeal("已删除冻存批次", col.name, "gold");
                                } catch (err) {
                                  onTriggerSeal("删除冻存批次失败", String(err), "oxblood");
                                }
                              }}
                            >
                              确认删除
                            </button>
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ fontSize: 10, padding: "1px 4px" }}
                              onClick={() => setConfirmDeleteCollectionId(null)}
                            >
                              取消
                            </button>
                          </span>
                        ) : (
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: 2, color: "var(--c-danger)" }}
                            title="删除提交批次"
                            onClick={() => setConfirmDeleteCollectionId(col.id)}
                          >
                            <Trash2 size={10} />
                          </button>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>

          {/* Directory Tree vs 6 Canonical Stage Folders */}
          <div style={{ borderTop: "1px solid var(--c-border-light)", paddingTop: 8 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4, marginBottom: 6 }}>
              <div className="seg-tabs" role="tablist" style={{ padding: 2 }}>
                {(["tree", "stages"] as const).map((m) => (
                  <button
                    key={m}
                    type="button"
                    role="tab"
                    aria-selected={leftNavMode === m}
                    className={`seg-tab ${leftNavMode === m ? "is-active" : ""}`}
                    style={{ fontSize: 11, padding: "3px 7px", whiteSpace: "nowrap" }}
                    onClick={() => setLeftNavMode(m)}
                  >
                    {m === "tree" ? "目录树" : "6阶段"}
                  </button>
                ))}
              </div>
              {leftNavMode === "tree" && (
                <div style={{ display: "flex", gap: 2 }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: 3 }}
                    onClick={handleMountFolder}
                    title="挂载本地目录"
                  >
                    <FolderPlus size={12} />
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: 3 }}
                    onClick={() => setManifestModalOpen(true)}
                    title="导入只读 manifest.jsonl 索引"
                  >
                    <FileJson size={12} />
                  </button>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ padding: 3 }}
                    onClick={handleSyncRoots}
                    title="重扫已挂载卷宗目录"
                  >
                    <RefreshCw size={12} />
                  </button>
                </div>
              )}
            </div>

            {(leftNavMode === "stages" || Boolean(unfiledDrag)) && (
              <div style={{ display: "flex", flexDirection: "column", gap: 2, marginBottom: leftNavMode === "tree" ? 6 : 0 }}>
                {leftNavMode === "tree" && (
                  <div style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-primary)", padding: "2px 4px" }}>
                    拖拽至 01~06 阶段归类
                  </div>
                )}
                {CANONICAL_FOLDERS.map((folder) => {
                  const cnt = summary?.folderCounts.find((f) => f.folder === folder)?.count ?? 0;
                  const active = stageFolder === folder;
                  const isDropTarget =
                    unfiledDrag?.hoverTarget?.kind === "stage" &&
                    unfiledDrag.hoverTarget.value === folder;
                  return (
                    <button
                      key={folder}
                      type="button"
                      data-dossier-stage={folder}
                      data-dossier-drop={`stage:${folder}`}
                      className={isDropTarget ? "dossier-drop-active" : undefined}
                      onClick={() => {
                        setStageFolder(active ? "" : folder);
                        setSmartView("all");
                      }}
                      style={{
                        width: "100%",
                        border: isDropTarget ? "1px solid var(--c-primary)" : 0,
                        borderRadius: 6,
                        padding: "5px 7px",
                        background: active ? "var(--c-bg-selected)" : "transparent",
                        color: active ? "var(--c-primary)" : "var(--c-text-regular)",
                        fontWeight: active ? 600 : 500,
                        fontSize: 12,
                        display: "flex",
                        justifyContent: "space-between",
                        cursor: "pointer",
                      }}
                    >
                      <span>{folder}</span>
                      <span className="tabular-nums" style={{ fontSize: 11, opacity: 0.78 }}>{cnt}</span>
                    </button>
                  );
                })}
              </div>
            )}
            {leftNavMode === "tree" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 5 }}>
                {/* Cloud Drive Sync Follower Strip */}
                <div
                  style={{
                    padding: "6px 7px",
                    borderRadius: 7,
                    border: "1px solid var(--c-border-light)",
                    background:
                      syncChanges.length > 0
                        ? "color-mix(in srgb, var(--c-primary) 8%, transparent)"
                        : "var(--c-bg-page)",
                    display: "flex",
                    flexDirection: "column",
                    gap: 4,
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4 }}>
                    <span style={{ fontSize: 11, fontWeight: 700, display: "inline-flex", alignItems: "center", gap: 4 }}>
                      <Cloud size={12} style={{ color: "var(--c-primary)" }} />
                      网盘同步跟进
                    </span>
                    {syncChanges.length > 0 && (
                      <button
                        type="button"
                        className="pill-btn is-active"
                        style={{ fontSize: 10, padding: "1px 6px" }}
                        onClick={() => setSyncDrawerOpen(true)}
                      >
                        {syncChanges.length} 条变更
                      </button>
                    )}
                  </div>
                  <div style={{ display: "flex", gap: 4 }}>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 10.5, padding: "2px 6px" }}
                      disabled={auditingCloud}
                      onClick={() => void handleAuditCloudSync(rootId)}
                    >
                      <RefreshCw size={10} className={auditingCloud ? "icon-spin" : undefined} />{" "}
                      {auditingCloud ? "巡检中…" : "巡检网盘变更"}
                    </button>
                    {syncChanges.length > 0 && (
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 10.5, padding: "2px 6px" }}
                        onClick={() => setSyncDrawerOpen(true)}
                      >
                        查看明细
                      </button>
                    )}
                  </div>
                </div>

                <button
                  type="button"
                  onClick={() => {
                    setRootId(undefined);
                    setRelDirPrefix("");
                  }}
                  style={{
                    width: "100%",
                    border: 0,
                    borderRadius: 6,
                    padding: "4px 7px",
                    background: rootId === undefined && !relDirPrefix ? "var(--c-bg-selected)" : "transparent",
                    color: rootId === undefined && !relDirPrefix ? "var(--c-primary)" : "var(--c-text-regular)",
                    fontWeight: 600,
                    fontSize: 11.5,
                    display: "flex",
                    justifyContent: "space-between",
                    cursor: "pointer",
                  }}
                >
                  <span>全部磁盘根目录</span>
                  <span className="tabular-nums">{summary?.totalCount ?? 0}</span>
                </button>
                {(summary?.roots ?? []).map((r) => {
                  const active = rootId === r.id;
                  return (
                    <div
                      key={r.id}
                      style={{
                        padding: "6px 7px",
                        borderRadius: 7,
                        background: active ? "var(--c-bg-selected)" : "var(--c-bg-subtle)",
                        border: active ? "1px solid var(--c-primary)" : "1px solid transparent",
                        fontSize: 11.5,
                        display: "flex",
                        flexDirection: "column",
                        gap: 4,
                      }}
                    >
                      <button
                        type="button"
                        onClick={() => {
                          setRootId(active ? undefined : r.id);
                          setRelDirPrefix("");
                        }}
                        style={{
                          border: 0,
                          background: "transparent",
                          padding: 0,
                          textAlign: "left",
                          cursor: "pointer",
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          gap: 4,
                          width: "100%",
                          color: active ? "var(--c-primary)" : "var(--c-text-heading)",
                        }}
                      >
                        <span
                          style={{
                            fontWeight: 600,
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                            whiteSpace: "nowrap",
                            flex: 1,
                          }}
                          title={r.rootPath}
                        >
                          {r.online ? "●" : "○"} {r.label}
                          {(r.cloudProvider || r.syncKey) && (
                            <span
                              className="dl-chip font-mono-code"
                              style={{ fontSize: 9.5, marginLeft: 5, padding: "0 4px" }}
                            >
                              {r.cloudProvider || "云"}{r.syncKey ? `:${r.syncKey}` : ""}
                            </span>
                          )}
                        </span>
                        <span className="tabular-nums" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                          {r.entryCount ?? 0}
                        </span>
                      </button>
                      <div
                        className="font-mono-code"
                        style={{
                          fontSize: 10,
                          color: r.online ? "var(--c-text-secondary)" : "var(--c-warning)",
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          whiteSpace: "nowrap",
                        }}
                      >
                        {r.rootPath}
                      </div>
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                        <div style={{ display: "flex", gap: 4 }}>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ fontSize: 10, padding: "1px 5px", color: "var(--c-primary)" }}
                            onClick={() => {
                              setRelinkModalRoot(r);
                              setRelinkPathInput(r.rootPath);
                            }}
                          >
                            <Link2 size={10} /> 重定位
                          </button>
                          {r.online && (
                            <button
                              type="button"
                              className="btn-ghost"
                              disabled={hashing}
                              style={{ fontSize: 10, padding: "1px 5px" }}
                              onClick={() => void handleComputeHashes(r.id)}
                              title="仅计算该目录缺失哈希的小于50MB文件"
                            >
                              <Hash size={10} /> 补算哈希
                            </button>
                          )}
                        </div>
                        {confirmRemoveRootId === r.id ? (
                          <span style={{ display: "inline-flex", alignItems: "center", gap: 3 }}>
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ fontSize: 10, padding: "1px 5px", color: "var(--c-danger)", fontWeight: 700 }}
                              onClick={async () => {
                                setConfirmRemoveRootId(null);
                                try {
                                  await api.dossierRemoveRoot(r.id);
                                  if (rootId === r.id) {
                                    setRootId(undefined);
                                    setRelDirPrefix("");
                                  }
                                  await loadList();
                                  onRefreshWorkbench();
                                  onTriggerSeal("已移除挂载目录索引", r.label, "gold");
                                } catch (err) {
                                  onTriggerSeal("移除挂载目录失败", String(err), "oxblood");
                                }
                              }}
                            >
                              确认移除
                            </button>
                            <button
                              type="button"
                              className="btn-ghost"
                              style={{ fontSize: 10, padding: "1px 4px" }}
                              onClick={() => setConfirmRemoveRootId(null)}
                            >
                              取消
                            </button>
                          </span>
                        ) : (
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: 2, color: "var(--c-danger)" }}
                            title="移除该挂载目录"
                            onClick={() => setConfirmRemoveRootId(r.id)}
                          >
                            <Trash2 size={10} />
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Center Pane: Search, Format/Party/Family Controls, Subfolder Drilldown, Virtual List, Batch Bar */}
      <div className="ui-card" style={{ display: "flex", flexDirection: "column", overflow: "hidden", position: "relative" }}>
        <div
          style={{
            padding: "9px 12px",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            flexDirection: "column",
            gap: 6,
            flexShrink: 0,
          }}
        >
          {/* Row 1: Search, Mode Switch & Key Tools */}
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
            <form onSubmit={handleMynaSearch} style={{ position: "relative", flex: "1 1 200px", minWidth: 160 }}>
              <Search size={13} style={{ position: "absolute", left: 9, top: 8, color: "var(--c-text-secondary)" }} />
              <input
                className="input-token"
                style={{ width: "100%", paddingLeft: 28, paddingTop: 5, paddingBottom: 5, fontSize: 12 }}
                placeholder={
                  searchMode === "myna"
                    ? "回车触发 Myna OCR 全文检索..."
                    : "多词空格检索：文件名 / 证据号 / 案号 / 标签..."
                }
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </form>
            <div style={{ display: "flex", alignItems: "center", gap: 4, flexShrink: 0 }}>
              <div className="seg-tabs" role="tablist" style={{ padding: 2 }}>
                <button
                  type="button"
                  role="tab"
                  aria-selected={searchMode === "local"}
                  className={`seg-tab ${searchMode === "local" ? "is-active" : ""}`}
                  style={{ fontSize: 11, padding: "3px 8px", whiteSpace: "nowrap" }}
                  onClick={() => setSearchMode("local")}
                >
                  编目
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={searchMode === "myna"}
                  className={`seg-tab ${searchMode === "myna" ? "is-active" : ""}`}
                  style={{ fontSize: 11, padding: "3px 8px", whiteSpace: "nowrap" }}
                  onClick={() => setSearchMode("myna")}
                >
                  Myna正文
                </button>
              </div>
              <button
                type="button"
                className="btn-primary"
                style={{ fontSize: 11, padding: "4px 8px", whiteSpace: "nowrap" }}
                onClick={() => {
                  setOrganizerTab("tidy");
                  setOrganizerOpen(true);
                }}
                title="卷宗归整与同步"
              >
                <Wand2 size={12} /> 整卷与同步
              </button>
              {onOpenPocket && (
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11, padding: "4px 7px", whiteSpace: "nowrap" }}
                  onClick={() => onOpenPocket([], matterFilter || undefined)}
                  title="快速归档 (⌘I)"
                >
                  <Inbox size={12} /> 归档
                </button>
              )}
              <div ref={exportMenuRef} style={{ position: "relative" }}>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11, padding: "4px 7px", whiteSpace: "nowrap" }}
                  onClick={() => setExportMenuOpen((v) => !v)}
                  title="选择导出编目清单格式 (HTML / Markdown / CSV)"
                >
                  <Download size={12} /> 导出 <ChevronDown size={11} />
                </button>
                {exportMenuOpen && (
                  <div
                    className="ui-card casy-popover"
                    data-state="open"
                    style={{
                      position: "absolute",
                      right: 0,
                      top: "calc(100% + 4px)",
                      width: 176,
                      padding: 4,
                      zIndex: 65,
                      boxShadow: "var(--c-shadow-pop)",
                      display: "flex",
                      flexDirection: "column",
                      gap: 2,
                    }}
                  >
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ justifyContent: "flex-start", fontSize: 11.5, padding: "6px 8px" }}
                      onClick={() => void handleExportCatalog("html")}
                    >
                      导出 HTML 清册 (.html)
                    </button>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ justifyContent: "flex-start", fontSize: 11.5, padding: "6px 8px" }}
                      onClick={() => void handleExportCatalog("md")}
                    >
                      导出 Markdown (.md)
                    </button>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ justifyContent: "flex-start", fontSize: 11.5, padding: "6px 8px" }}
                      onClick={() => void handleExportCatalog("csv")}
                    >
                      导出 CSV 表格 (.csv)
                    </button>
                  </div>
                )}
              </div>
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 11, padding: "4px 6px", whiteSpace: "nowrap" }}
                onClick={() => setInspectorCollapsed((v) => !v)}
              >
                {inspectorCollapsed ? "展开预览" : "收起右栏"}
              </button>
            </div>
          </div>

          {/* Row 2: Format Pills + Party Select + Family Collapse + Density + Sort */}
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 5 }}>
            <div style={{ display: "flex", gap: 3, flexWrap: "wrap", alignItems: "center" }}>
              {EXT_FILTERS.map((ef) => (
                <button
                  key={ef.id || "all"}
                  type="button"
                  className={extFilter === ef.id ? "pill-btn is-active" : "pill-btn"}
                  style={{ fontSize: 10.5, padding: "2px 7px" }}
                  onClick={() => setExtFilter(ef.id)}
                >
                  {ef.label}
                </button>
              ))}
              <CustomSelect
                compact
                value={partyRole}
                onChange={setPartyRole}
                options={[
                  { value: "", label: "全部当事方" },
                  { value: "原告", label: "原告" },
                  { value: "被告", label: "被告" },
                  { value: "专利权人", label: "专利权人" },
                  { value: "第三人", label: "第三人" },
                ]}
              />
              {(["", "ZH", "EN", "BI"] as const).map((lf) => (
                <button
                  key={lf || "all-lang"}
                  type="button"
                  className={langFilter === lf ? "pill-btn is-active" : "pill-btn"}
                  style={{ fontSize: 10.5, padding: "2px 6px" }}
                  onClick={() => setLangFilter(lf)}
                >
                  {lf || "全语言"}
                </button>
              ))}
            </div>

            <div style={{ display: "flex", gap: 4, alignItems: "center", flexWrap: "wrap" }}>
              <button
                type="button"
                className={splitPreview ? "pill-btn is-active" : "pill-btn"}
                style={{ fontSize: 11, padding: "2px 8px", display: "inline-flex", alignItems: "center", gap: 4, whiteSpace: "nowrap" }}
                onClick={() => {
                  setSplitPreview((v) => {
                    const next = !v;
                    if (next) setInspectorCollapsed(false);
                    return next;
                  });
                }}
                title="分屏预览文档并与排期节点关联"
              >
                <BookOpen size={11} /> 分屏阅卷
              </button>
              <button
                type="button"
                className={groupByFamily ? "pill-btn is-active" : "pill-btn"}
                style={{ fontSize: 11, padding: "2px 8px", display: "inline-flex", alignItems: "center", gap: 4, whiteSpace: "nowrap" }}
                onClick={() => setGroupByFamily((v) => !v)}
                title="折叠同件多格式文件"
              >
                <Layers size={11} /> 材料族聚合
              </button>
              <div className="seg-tabs" role="tablist" style={{ padding: 2 }} title="支持触控板捏合或 Ctrl+滚轮切换显示密度">
                <button
                  type="button"
                  role="tab"
                  aria-selected={zoomTier === "table"}
                  className={`seg-tab ${zoomTier === "table" ? "is-active" : ""}`}
                  style={{ fontSize: 11, padding: "2px 8px", whiteSpace: "nowrap" }}
                  onClick={() => setZoomTier("table")}
                >
                  列表
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={zoomTier === "card"}
                  className={`seg-tab ${zoomTier === "card" ? "is-active" : ""}`}
                  style={{ fontSize: 11, padding: "2px 8px", whiteSpace: "nowrap" }}
                  onClick={() => setZoomTier("card")}
                >
                  卡片
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={zoomTier === "gallery"}
                  className={`seg-tab ${zoomTier === "gallery" ? "is-active" : ""}`}
                  style={{ fontSize: 11, padding: "2px 8px", whiteSpace: "nowrap" }}
                  onClick={() => setZoomTier("gallery")}
                >
                  文书画廊
                </button>
              </div>
              <CustomSelect
                compact
                value={sortBy}
                onChange={setSortBy}
                options={[
                  { value: "evidence", label: "按证据序号" },
                  { value: "recent", label: "按最近修改" },
                  { value: "name", label: "按文件名" },
                  { value: "size", label: "按文件大小" },
                ]}
              />
            </div>
          </div>

          {/* Row 3: Select-all Summary Bar + Active Breadcrumbs / Subfolder Drilldown */}
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6, fontSize: 11.5 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: "2px 6px", fontSize: 11.5 }}
                onClick={toggleAllVisible}
              >
                {allVisibleChecked ? <CheckSquare size={13} /> : <Square size={13} />}
                全选
              </button>
              <span className="tabular-nums" style={{ color: "var(--c-text-secondary)" }}>
                命中 <strong style={{ color: "var(--c-text-heading)" }}>{page?.totalMatched ?? entries.length}</strong> 份
                {groupByFamily && page ? `（折叠为 ${page.totalFamilies} 族）` : ""}
              </span>
              {activeCollection && (
                <div style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                  <span className="dl-chip dl-chip--r2">
                    批次：{activeCollection.name}
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ padding: 0, marginLeft: 3 }}
                      onClick={() => setCollectionId(undefined)}
                    >
                      <X size={10} />
                    </button>
                  </span>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11, padding: "1px 7px" }}
                    onClick={() => setEvidenceModalCollection(activeCollection)}
                  >
                    编排证据目录 (.docx)
                  </button>
                </div>
              )}
              {(activeRoot || relDirPrefix) && (
                <div style={{ display: "inline-flex", alignItems: "center", gap: 4, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11, padding: "1px 5px", color: "var(--c-primary)" }}
                    onClick={() => {
                      setRelDirPrefix("");
                    }}
                  >
                    <HardDrive size={11} /> {activeRoot?.label ?? "全部根目录"}
                  </button>
                  {breadcrumbSegments.map((seg) => (
                    <React.Fragment key={seg.relDir}>
                      <span style={{ color: "var(--c-text-placeholder)" }}>/</span>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "1px 5px", color: "var(--c-primary)" }}
                        onClick={() => setRelDirPrefix(seg.relDir)}
                      >
                        {seg.name}
                      </button>
                    </React.Fragment>
                  ))}
                </div>
              )}
            </div>
            {isFiltered && (
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 11, color: "var(--c-text-secondary)", padding: "1px 6px" }}
                onClick={handleResetAllFilters}
              >
                清除筛选
              </button>
            )}
          </div>

          {/* Subfolder Drilldown Chips */}
          {searchMode === "local" && (page?.subfolders?.length ?? 0) > 0 && (
            <div style={{ display: "flex", gap: 5, flexWrap: "wrap", alignItems: "center", maxHeight: 54, overflowY: "auto" }}>
              {page!.subfolders.slice(0, 18).map((sf) => (
                <button
                  key={sf.relDir}
                  type="button"
                  className="pill-btn"
                  style={{ fontSize: 11, padding: "2px 8px", display: "inline-flex", alignItems: "center", gap: 4 }}
                  onClick={() => setRelDirPrefix(sf.relDir)}
                  title={`下钻子目录：${sf.relDir}`}
                >
                  <Folder size={11} />
                  <span>{sf.name}</span>
                  <span className="tabular-nums" style={{ opacity: 0.72 }}>({sf.count})</span>
                </button>
              ))}
            </div>
          )}
        </div>

        {/* Smart Auto-Folding Unfiled Inbox */}
        {searchMode === "local" && (
          <div style={{ padding: "8px 12px 0", flexShrink: 0 }}>
            <div className="companion-pool-tray">
              <button
                type="button"
                className="companion-pool-header"
                onClick={() => setManualInboxOpen(inboxCollapsed)}
              >
                <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                  <Inbox size={13} style={{ color: "var(--c-primary)" }} />
                  {formatCompanionSummaryLabel(
                    "待归类收件箱",
                    unfiledPoolItems.length,
                    inboxCollapsed,
                    "当前无待归类材料"
                  )}
                </span>
                <ChevronDown
                  size={13}
                  className="casy-chevron"
                  data-open={!inboxCollapsed ? "true" : "false"}
                />
              </button>
              {!inboxCollapsed && (
                <div className="companion-pool-body">
                  {unfiledPoolItems.length === 0 ? (
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
                      暂无待归类材料。新入库文件未指派案号或阶段时将暂存于此，可直接拖拽到左侧案件或 01~06 阶段目录完成归档。
                    </div>
                  ) : (
                    <div style={{ display: "flex", flexWrap: "wrap", gap: 6, maxHeight: 118, overflowY: "auto" }}>
                      {unfiledPoolItems.slice(0, 24).map((u) => (
                        <div
                          key={u.id}
                          onPointerDown={(ev) => {
                            if (ev.button !== 0) return;
                            beginPointerDrag({
                              startX: ev.clientX,
                              startY: ev.clientY,
                              hitAttr: "data-dossier-drop",
                              onMove: (x, y, targetVal) => {
                                setUnfiledDrag({
                                  entry: u,
                                  x,
                                  y,
                                  hoverTarget: parseDossierDropTarget(targetVal),
                                });
                              },
                              onCancel: () => setUnfiledDrag(null),
                              onDrop: (targetVal) => {
                                setUnfiledDrag(null);
                                void handleDropUnfiledToTarget(u, targetVal);
                              },
                            });
                          }}
                          onClick={() => {
                            setSelectedId(u.id);
                            setSelectedFamilyOverride(null);
                            setInspectorCollapsed(false);
                            setSplitPreview(true);
                          }}
                          onDoubleClick={() => {
                            setSelectedId(u.id);
                            setSelectedFamilyOverride(null);
                            setQuickLookOpen(true);
                          }}
                          title="拖拽至左侧案件或 01~06 阶段目录归档；左键预览，双击全屏阅读"
                          style={{
                            padding: "4px 8px",
                            borderRadius: 7,
                            border: "1px dashed var(--c-border-strong)",
                            background: "var(--c-bg-card)",
                            fontSize: 11.5,
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 5,
                            cursor: "grab",
                            userSelect: "none",
                            maxWidth: 260,
                          }}
                        >
                          <GripVertical size={11} style={{ color: "var(--c-text-secondary)", flexShrink: 0 }} />
                          <span className="font-mono-code" style={{ fontSize: 10, color: "var(--c-warning)", flexShrink: 0 }}>
                            {u.matterCode || "未归案"}
                          </span>
                          <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", fontWeight: 500 }}>
                            {u.originalName}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </div>
          </div>
        )}

        {/* Scrollable Virtualized File List / Gallery */}
        <div
          ref={listScrollRef}
          onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
          onContextMenu={(e) => {
            e.preventDefault();
            handleClearLocalFilters();
          }}
          style={{
            flex: 1,
            overflowY: "auto",
            paddingBottom: checkedIds.size > 0 ? 64 : 0,
          }}
        >
          {searchMode === "myna" ? (
            <div className="ui-hairline-list">
              {mynaHits.length === 0 ? (
                <div style={{ padding: 24, textAlign: "center", color: "var(--c-text-secondary)", fontSize: 12.5 }}>
                  在顶部输入关键词并按回车，即可检索 MynaLibrary OCR 正文。
                </div>
              ) : (
                mynaHits.map((h, i) => (
                  <div key={i} className="ui-hairline-row">
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 13 }}>
                        {h.file_name} (第 {h.page || 1} 页)
                      </div>
                      {h.snippet && (
                        <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 3 }}>
                          {h.snippet}
                        </div>
                      )}
                    </div>
                  </div>
                ))
              )}
            </div>
          ) : (
            <DataState
              loading={loading && entries.length === 0}
              error={error}
              empty={entries.length === 0}
              filtered={isFiltered}
              onRetry={() => void loadList()}
              onResetFilter={handleResetAllFilters}
            >
              {zoomTier === "gallery" ? (
                <div className="dossier-gallery-grid" style={{ padding: 12 }}>
                  {displayRows.map((row) => {
                    const item = row.entry;
                    const active = item.id === selectedId;
                    const checked = checkedIds.has(item.id);
                    const extLower = (item.ext || "").toLowerCase().replace(/^\./, "");
                    const isImg = ["png", "jpg", "jpeg", "webp", "gif", "svg"].includes(extLower);
                    return (
                      <div
                        key={row.rowKey}
                        data-dossier-row="true"
                        className={`dossier-gallery-tile ${active ? "is-selected" : ""}`}
                        onClick={() => handleSelectRow(row)}
                        onDoubleClick={() => {
                          handleSelectRow(row);
                          setQuickLookOpen(true);
                        }}
                      >
                        <div
                          style={{
                            height: 112,
                            borderRadius: 6,
                            border: "1px solid var(--c-border-light)",
                            background: "var(--c-bg-page)",
                            overflow: "hidden",
                            display: "flex",
                            flexDirection: "column",
                            justifyContent: "space-between",
                            padding: isImg && item.pathOnline ? 0 : 8,
                            position: "relative",
                          }}
                        >
                          {isImg && item.pathOnline ? (
                            <img
                              src={toAssetUrl(item.fullPath)}
                              alt={item.originalName}
                              loading="lazy"
                              style={{ width: "100%", height: "100%", objectFit: "cover" }}
                            />
                          ) : (
                            <>
                              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4 }}>
                                <span className="dl-chip font-mono-code" style={{ fontSize: 9.5, padding: "0 5px" }}>
                                  {(extLower || "FILE").toUpperCase()}
                                </span>
                                {item.evidenceNo && (
                                  <span className="dl-chip dl-chip--r2" style={{ fontSize: 9.5, padding: "0 5px" }}>
                                    {item.evidenceNo}
                                  </span>
                                )}
                              </div>
                              <div
                                style={{
                                  fontSize: 11,
                                  lineHeight: 1.45,
                                  color: "var(--c-text-secondary)",
                                  overflow: "hidden",
                                  display: "-webkit-box",
                                  WebkitLineClamp: 3,
                                  WebkitBoxOrient: "vertical",
                                }}
                              >
                                {item.notes || item.standardNameProposal || item.parentRelDir || item.originalName}
                              </div>
                              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 10, color: "var(--c-text-muted)" }}>
                                <span>{item.stageFolder || "待归类"}</span>
                                <span className="tabular-nums">{formatBytes(item.sizeBytes)}</span>
                              </div>
                            </>
                          )}
                        </div>
                        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 4 }}>
                          <div style={{ display: "flex", alignItems: "center", gap: 5, minWidth: 0 }}>
                            <input
                              type="checkbox"
                              checked={checked}
                              onChange={() => {}}
                              onClick={(ev) => {
                                ev.stopPropagation();
                                handleToggleCheck(item.id, ev.shiftKey);
                              }}
                              style={{ flexShrink: 0, cursor: "pointer" }}
                            />
                            <span className="font-mono-code" style={{ fontSize: 10.5, fontWeight: 700, color: item.matterCode ? "var(--c-primary)" : "var(--c-warning)" }}>
                              {item.matterCode || "待归案"}
                            </span>
                          </div>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: 2, color: item.starred ? "var(--c-warning)" : "var(--c-text-placeholder)" }}
                            onClick={(ev) => {
                              ev.stopPropagation();
                              void handleToggleStar(item);
                            }}
                          >
                            <Star size={12} fill={item.starred ? "currentColor" : "none"} />
                          </button>
                        </div>
                        <div
                          style={{
                            fontSize: 12,
                            fontWeight: 600,
                            color: "var(--c-text-heading)",
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                            whiteSpace: "nowrap",
                          }}
                          title={item.originalName}
                        >
                          {item.originalName}
                        </div>
                      </div>
                    );
                  })}
                </div>
              ) : (
              <div style={{ position: "relative", height: totalHeight, width: "100%" }}>
                <div
                  style={{
                    position: "absolute",
                    top: offsets[renderStart] ?? 0,
                    left: 0,
                    right: 0,
                  }}
                >
                  {displayRows.slice(renderStart, renderEnd).map((row) => {
                    const item = row.entry;
                    const active = item.id === selectedId;
                    const checked = checkedIds.has(item.id);
                    const isSub = row.kind === "family_member";
                    const isExpanded = Boolean(expandedFamilies[row.familyGroupKey]);

                    if (viewDensity === "table") {
                      return (
                        <div
                          key={row.rowKey}
                          data-dossier-row="true"
                          className={active ? "is-selected" : undefined}
                          onClick={() => handleSelectRow(row)}
                          onDoubleClick={() => {
                            handleSelectRow(row);
                            setQuickLookOpen(true);
                          }}
                          style={{
                            height: row.height,
                            boxSizing: "border-box",
                            display: "flex",
                            alignItems: "center",
                            gap: 8,
                            padding: isSub ? "0 12px 0 34px" : "0 12px 0 10px",
                            borderBottom: "1px solid var(--c-border-light)",
                            borderLeft: active
                              ? "3px solid var(--c-primary)"
                              : isSub
                                ? "3px solid var(--c-border)"
                                : "3px solid transparent",
                            background: active
                              ? "var(--c-bg-selected)"
                              : isSub
                                ? "color-mix(in srgb, var(--c-bg-subtle) 65%, transparent)"
                                : "transparent",
                            cursor: "pointer",
                            overflow: "hidden",
                          }}
                        >
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() => {}}
                            onClick={(ev) => {
                              ev.stopPropagation();
                              handleToggleCheck(item.id, ev.shiftKey);
                            }}
                            style={{ flexShrink: 0, cursor: "pointer" }}
                          />

                          {!isSub && groupByFamily && item.familyCount > 1 ? (
                            <button
                              type="button"
                              className="pill-btn"
                              style={{
                                fontSize: 10.5,
                                padding: "1px 6px",
                                flexShrink: 0,
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 2,
                              }}
                              onClick={(ev) => toggleFamilyExpand(item, ev)}
                              title={`同族多格式共 ${item.familyCount} 份 (${item.familyExts.join(", ")})`}
                            >
                              {isExpanded ? <ChevronDown size={11} /> : <ChevronRight size={11} />}
                              同族×{item.familyCount}
                            </button>
                          ) : (
                            <span
                              className="font-mono-code"
                              style={{
                                fontSize: 10,
                                color: "var(--c-text-secondary)",
                                minWidth: 34,
                                textTransform: "uppercase",
                                flexShrink: 0,
                              }}
                            >
                              {item.ext || "FILE"}
                            </span>
                          )}

                          <span
                            className="font-mono-code"
                            style={{
                              fontSize: 11,
                              fontWeight: 700,
                              color: item.matterCode ? "var(--c-primary)" : "var(--c-warning)",
                              width: 58,
                              flexShrink: 0,
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                          >
                            {item.matterCode || "待归案"}
                          </span>

                          <div
                            style={{
                              flex: 1,
                              minWidth: 0,
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                              fontSize: 12.5,
                              fontWeight: isSub ? 500 : 600,
                              color: "var(--c-text-heading)",
                            }}
                            title={item.fullPath}
                          >
                            {item.originalName}
                          </div>

                          {item.versionLabel && (
                            <span className="dl-chip" style={{ fontSize: 10, padding: "0 5px", flexShrink: 0 }}>
                              {item.versionLabel}
                            </span>
                          )}
                          {(item.langVariant === "EN" || item.langVariant === "BI") && (
                            <span className="dl-chip" style={{ fontSize: 10, padding: "0 5px", flexShrink: 0 }}>
                              {item.langVariant}
                            </span>
                          )}
                          {(item.translationStatus === "outdated" || item.translationStatus === "needed") && (
                            <span className="dl-chip dl-chip--r1" style={{ fontSize: 10, padding: "0 5px", flexShrink: 0 }}>
                              {item.translationStatus === "outdated" ? "译文滞后" : "待译"}
                            </span>
                          )}
                          {item.pinLabel && (
                            <span
                              className="dl-chip"
                              style={{ fontSize: 10, padding: "0 6px", flexShrink: 0, ...pinChipStyle(item.pinLabel) }}
                            >
                              {item.pinLabel}
                            </span>
                          )}
                          {item.evidenceNo && (
                            <span className="dl-chip dl-chip--r2" style={{ fontSize: 10, padding: "0 5px", flexShrink: 0 }}>
                              {item.evidenceNo}
                            </span>
                          )}
                          {!item.pathOnline && (
                            <span className="dl-chip dl-chip--r1" style={{ fontSize: 10, padding: "0 5px", flexShrink: 0 }}>
                              离线
                            </span>
                          )}
                          {item.sharedCount > 1 && (
                            <span className="dl-chip dl-chip--r3" style={{ fontSize: 10, padding: "0 5px", flexShrink: 0 }}>
                              同源×{item.sharedCount}
                            </span>
                          )}
                          <span
                            className="font-mono-code tabular-nums"
                            style={{ fontSize: 10.5, color: "var(--c-text-secondary)", width: 62, textAlign: "right", flexShrink: 0 }}
                          >
                            {formatBytes(item.sizeBytes)}
                          </span>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{
                              padding: 3,
                              flexShrink: 0,
                              color: item.starred ? "var(--c-warning)" : "var(--c-text-placeholder)",
                            }}
                            onClick={(ev) => {
                              ev.stopPropagation();
                              void handleToggleStar(item);
                            }}
                            title={item.starred ? "取消星标" : "设为星标"}
                          >
                            <Star size={13} fill={item.starred ? "currentColor" : "none"} />
                          </button>
                        </div>
                      );
                    }

                    // Card Density Row
                    return (
                      <div
                        key={row.rowKey}
                        data-dossier-row="true"
                        className={active ? "is-selected" : undefined}
                        onClick={() => handleSelectRow(row)}
                        onDoubleClick={() => {
                          handleSelectRow(row);
                          setQuickLookOpen(true);
                        }}
                        style={{
                          height: row.height,
                          boxSizing: "border-box",
                          display: "flex",
                          alignItems: "center",
                          gap: 10,
                          padding: isSub ? "6px 14px 6px 36px" : "8px 14px 8px 11px",
                          borderBottom: "1px solid var(--c-border-light)",
                          borderLeft: active
                            ? "3px solid var(--c-primary)"
                            : isSub
                              ? "3px solid var(--c-border)"
                              : "3px solid transparent",
                          background: active
                            ? "var(--c-bg-selected)"
                            : isSub
                              ? "color-mix(in srgb, var(--c-bg-subtle) 65%, transparent)"
                              : "transparent",
                          cursor: "pointer",
                          overflow: "hidden",
                        }}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => {}}
                          onClick={(ev) => {
                            ev.stopPropagation();
                            handleToggleCheck(item.id, ev.shiftKey);
                          }}
                          style={{ flexShrink: 0, cursor: "pointer" }}
                        />
                        <div style={{ minWidth: 0, flex: 1, overflow: "hidden" }}>
                          <div style={{ display: "flex", alignItems: "center", gap: 6, overflow: "hidden", whiteSpace: "nowrap" }}>
                            {!isSub && groupByFamily && item.familyCount > 1 && (
                              <button
                                type="button"
                                className="pill-btn"
                                style={{ fontSize: 10.5, padding: "1px 6px", display: "inline-flex", alignItems: "center", gap: 2 }}
                                onClick={(ev) => toggleFamilyExpand(item, ev)}
                              >
                                {isExpanded ? <ChevronDown size={11} /> : <ChevronRight size={11} />}
                                同族×{item.familyCount} ({item.familyExts.join("/")})
                              </button>
                            )}
                            {item.matterCode ? (
                              <span className="font-mono-code" style={{ fontSize: 11, fontWeight: 700, color: "var(--c-primary)" }}>
                                {item.matterCode}
                              </span>
                            ) : (
                              <span className="dl-chip dl-chip--review">待归案</span>
                            )}
                            {item.pinLabel && (
                              <span className="dl-chip" style={pinChipStyle(item.pinLabel)}>
                                {item.pinLabel}
                              </span>
                            )}
                            {item.evidenceNo && (
                              <span className="dl-chip dl-chip--r2">
                                {item.partyRole ? `${item.partyRole} · ` : ""}{item.evidenceNo}
                              </span>
                            )}
                            {item.versionLabel && (
                              <span className="dl-chip">{item.versionLabel}</span>
                            )}
                            {(item.langVariant === "EN" || item.langVariant === "BI") && (
                              <span className="dl-chip">{item.langVariant}</span>
                            )}
                            {(item.translationStatus === "outdated" || item.translationStatus === "needed") && (
                              <span className="dl-chip dl-chip--r1">
                                {item.translationStatus === "outdated" ? "译文滞后" : "待译英文"}
                              </span>
                            )}
                            {item.sharedCount > 1 && (
                              <span className="dl-chip dl-chip--r3">
                                <Share2 size={10} /> 同源×{item.sharedCount}
                              </span>
                            )}
                            {!item.pathOnline && <span className="dl-chip dl-chip--r1">路径离线</span>}
                          </div>
                          <div
                            style={{
                              fontSize: 13,
                              fontWeight: 600,
                              color: "var(--c-text-heading)",
                              marginTop: 4,
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                          >
                            {item.originalName}
                          </div>
                          {!isSub && (
                            <div
                              style={{
                                fontSize: 11,
                                color: "var(--c-text-secondary)",
                                marginTop: 2,
                                overflow: "hidden",
                                textOverflow: "ellipsis",
                                whiteSpace: "nowrap",
                              }}
                            >
                              {item.stageFolder} · {formatBytes(item.sizeBytes)}
                              {item.parentRelDir ? ` · ${item.parentRelDir}` : ""}
                              {item.docReferenceNo ? ` · ${item.docReferenceNo}` : ""}
                            </div>
                          )}
                        </div>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ color: item.starred ? "var(--c-warning)" : "var(--c-text-placeholder)", flexShrink: 0 }}
                          onClick={(ev) => {
                            ev.stopPropagation();
                            void handleToggleStar(item);
                          }}
                        >
                          <Star size={14} fill={item.starred ? "currentColor" : "none"} />
                        </button>
                      </div>
                    );
                  })}
                </div>
              </div>
              )}
              {page?.hasMore && (
                <div style={{ padding: 14, textAlign: "center" }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    disabled={loadingMore}
                    onClick={() => void handleLoadMore()}
                  >
                    {loadingMore
                      ? "加载中…"
                      : `加载更多（当前已显示 ${entries.length} / ${page.totalFamilies} 族）`}
                  </button>
                </div>
              )}
            </DataState>
          )}
        </div>

        {/* Sticky Bottom Batch Action Bar */}
        {checkedIds.size > 0 && (
          <div
            style={{
              position: "absolute",
              left: 10,
              right: 10,
              bottom: 10,
              zIndex: 25,
              padding: "8px 12px",
              borderRadius: 10,
              background: "var(--c-bg-elevated)",
              border: "1px solid var(--c-primary)",
              boxShadow: "0 8px 24px rgba(0,0,0,0.18)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 8,
              flexWrap: "wrap",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 12, fontWeight: 700 }}>
              <span className="dl-chip dl-chip--r2">已选 {checkedIds.size} 项</span>
              <button
                type="button"
                className="btn-ghost"
                style={{ fontSize: 11, padding: "2px 6px" }}
                onClick={() => setCheckedIds(new Set())}
              >
                清空
              </button>
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
              <CustomSelect
                compact
                value={batchMatter}
                onChange={(mc) => {
                  if (mc === "__CREATE_NEW_MATTER__") {
                    setQuickCaseTarget("batch");
                    return;
                  }
                  setBatchMatter(mc);
                  if (mc) void handleBatchApply({ matterCode: mc });
                }}
                placeholder="批量归案…"
                options={[
                  { value: "", label: "批量归案…" },
                  { value: "__CREATE_NEW_MATTER__", label: "＋ 自动新建案件并批量归案…" },
                  ...allMatters.map((m) => ({ value: m.matterCode, label: m.matterCode })),
                ]}
              />
              <CustomSelect
                compact
                value={batchStage}
                onChange={(sf) => {
                  setBatchStage(sf);
                  if (sf) void handleBatchApply({ stageFolder: sf });
                }}
                placeholder="设阶段…"
                options={[
                  { value: "", label: "设阶段…" },
                  ...CANONICAL_FOLDERS.map((f) => ({ value: f, label: f })),
                ]}
              />
              {PIN_LABELS.map((pl) => (
                <button
                  key={pl}
                  type="button"
                  disabled={batchBusy}
                  className="pill-btn"
                  style={{ fontSize: 11, padding: "2px 7px" }}
                  onClick={() => void handleBatchApply({ pinLabel: pl })}
                >
                  <Tag size={10} /> {pl}
                </button>
              ))}
              <button
                type="button"
                disabled={batchBusy}
                className="btn-secondary"
                style={{ fontSize: 11, padding: "3px 8px" }}
                onClick={() => void handleBatchApply({ pinLabel: "" })}
              >
                去标签
              </button>
              <button
                type="button"
                disabled={batchBusy}
                className="btn-secondary"
                style={{ fontSize: 11, padding: "3px 8px" }}
                onClick={() => void handleBatchApply({ starred: true })}
              >
                <Star size={11} /> 批量星标
              </button>
              <button
                type="button"
                disabled={batchBusy}
                className="btn-primary"
                style={{ fontSize: 11, padding: "4px 9px" }}
                onClick={() => setCollectionModalOpen(true)}
              >
                <PackageCheck size={12} /> 建冻存批次
              </button>
              {(summary?.collections?.length ?? 0) > 0 && (
                <CustomSelect
                  compact
                  value=""
                  onChange={async (val) => {
                    if (!val || checkedIds.size === 0) return;
                    const cid = Number(val);
                    try {
                      const added = await api.dossierAddToCollection(cid, Array.from(checkedIds));
                      await loadList();
                      onTriggerSeal(`已加入提交批次 (+${added})`, undefined, "gold");
                    } catch (err) {
                      onTriggerSeal("加入提交批次失败", String(err), "oxblood");
                    }
                  }}
                  placeholder="加入已有批次…"
                  options={[
                    { value: "", label: "加入已有批次…" },
                    ...(summary?.collections ?? []).map((c) => ({
                      value: String(c.id),
                      label: c.name,
                    })),
                  ]}
                />
              )}
            </div>
            {quickCaseTarget === "batch" && (
              <div style={{ flexBasis: "100%", marginTop: 4 }}>
                <InlineQuickCaseCreator
                  compact
                  defaultCreateStarterNodes={false}
                  titleLabel="自动新建案件并批量归入已选文件"
                  onCancel={() => setQuickCaseTarget(null)}
                  onCreated={(res) => {
                    setLocalCreatedMatters((prev) => [res.matter, ...prev]);
                    setQuickCaseTarget(null);
                    setBatchMatter(res.matter.matterCode);
                    onMutated?.();
                    onRefreshWorkbench();
                    void handleBatchApply({ matterCode: res.matter.matterCode });
                  }}
                />
              </div>
            )}
          </div>
        )}
      </div>

      {/* Right Inspector: Offline Banner, Pin Pills, Family Matrix, Preview & Legal Metadata */}
      {!inspectorCollapsed && (
        <div className="ui-card" style={{ display: "flex", flexDirection: "column", overflow: "hidden" }}>
          {!selected ? (
            <div style={{ padding: 24, color: "var(--c-text-secondary)", fontSize: 13 }}>
              在中间列表点选任意材料，即可查看原件预览、同族文件对照与结构化编目（按空格键全屏预看）。
            </div>
          ) : (
            <>
              <div
                style={{
                  padding: "10px 13px",
                  borderBottom: "1px solid var(--c-border-light)",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: 8,
                }}
              >
                <div style={{ minWidth: 0 }}>
                  <div style={{ fontSize: 12.5, fontWeight: 700, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    {selected.originalName}
                  </div>
                  <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                    按 <span className="kbd-cap">Space</span> 放大 · <span className="kbd-cap">j/k</span> 上下切换
                  </div>
                </div>
                <div style={{ display: "flex", gap: 5, flexShrink: 0, alignItems: "center" }}>
                  <div className="seg-tabs" style={{ padding: 2 }}>
                    <button
                      type="button"
                      className={`seg-tab ${splitPreview ? "is-active" : ""}`}
                      style={{ fontSize: 10.5, padding: "2px 7px" }}
                      onClick={() => setSplitPreview(true)}
                    >
                      阅卷
                    </button>
                    <button
                      type="button"
                      className={`seg-tab ${!splitPreview ? "is-active" : ""}`}
                      style={{ fontSize: 10.5, padding: "2px 7px" }}
                      onClick={() => setSplitPreview(false)}
                    >
                      编目
                    </button>
                  </div>
                  <button type="button" className="btn-ghost" onClick={() => setQuickLookOpen(true)} title="全屏预览">
                    <Maximize2 size={13} />
                  </button>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 11.5, padding: "4px 8px" }}
                    disabled={!selected.pathOnline}
                    onClick={() =>
                      void api
                        .openLocalPath(selected.fullPath, true)
                        .catch((e) => onTriggerSeal(`打开路径失败：${String(e)}`, undefined, "oxblood"))
                    }
                    title="在访达中定位"
                  >
                    <FolderOpen size={12} />
                  </button>
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ fontSize: 11.5, padding: "4px 9px" }}
                    disabled={!selected.pathOnline}
                    onClick={() => openDefaultLocalPath(selected.fullPath)}
                  >
                    <ExternalLink size={12} /> 打开
                  </button>
                </div>
              </div>

              {statusBanner && (
                <div style={{ padding: "6px 12px", background: "var(--c-success-light)", color: "var(--c-success)", fontSize: 12 }}>
                  {statusBanner}
                </div>
              )}

              {splitPreview ? (
                <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
                  <DossierSplitPreview
                    entry={selected}
                    inspect={inspect}
                    nodes={nodes}
                    onInspectNode={onInspectNode}
                    onSavedNote={() => {
                      void loadList();
                      onMutated?.();
                    }}
                    onError={(title, detail) => onTriggerSeal(title, detail, "oxblood")}
                    onSwitchToMeta={() => setSplitPreview(false)}
                    onCloseSplit={() => setSplitPreview(false)}
                  />
                </div>
              ) : (
              <div style={{ flex: 1, overflowY: "auto", padding: 12, display: "flex", flexDirection: "column", gap: 11 }}>
                {/* Offline NAS Banner */}
                {!selected.pathOnline && (
                  <div
                    style={{
                      padding: "9px 11px",
                      borderRadius: 9,
                      border: "1px solid color-mix(in srgb, var(--c-warning) 50%, transparent)",
                      background: "var(--c-warning-light)",
                      fontSize: 12,
                      display: "flex",
                      flexDirection: "column",
                      gap: 6,
                    }}
                  >
                    <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 700, color: "var(--c-warning)" }}>
                      <WifiOff size={14} /> 离线 NAS / 移动目录索引模式
                    </div>
                    <div style={{ fontSize: 11.5, color: "var(--c-text-regular)", lineHeight: 1.45 }}>
                      原文件路径 <span className="font-mono-code">{selected.fullPath}</span> 当前不可访问；案卷编目、同族关系、重点标签与冻存批次完整保留。
                    </div>
                    {selected.rootId && (
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ alignSelf: "flex-start", fontSize: 11.5, padding: "3px 9px" }}
                        onClick={() => {
                          const rt = summary?.roots.find((r) => r.id === selected.rootId);
                          if (rt) {
                            setRelinkModalRoot(rt);
                            setRelinkPathInput(rt.rootPath);
                          }
                        }}
                      >
                        <Link2 size={12} /> 重定位根目录以恢复连接
                      </button>
                    )}
                  </div>
                )}

                {/* 1-Click 5-Level Pin Label Bar */}
                <div style={{ display: "flex", flexDirection: "column", gap: 5 }}>
                  <div style={{ fontSize: 11, fontWeight: 700, color: "var(--c-text-secondary)" }}>
                    一键重点标签
                  </div>
                  <div style={{ display: "flex", flexWrap: "wrap", gap: 5 }}>
                    {PIN_LABELS.map((pl) => {
                      const active = selected.pinLabel === pl;
                      return (
                        <button
                          key={pl}
                          type="button"
                          className={active ? "pill-btn is-active" : "pill-btn"}
                          style={{ fontSize: 11, padding: "2px 8px" }}
                          onClick={() => void handleQuickPinToggle(pl)}
                        >
                          {pl}
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Family Versions & Replicas Matrix */}
                {(selectedFamilyMembers.length > 1 || selected.familyDetached) && (
                  <div className="ui-panel-subtle" style={{ padding: 9, fontSize: 11.5, display: "flex", flexDirection: "column", gap: 6 }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <span style={{ fontWeight: 700, color: "var(--c-text-heading)", display: "inline-flex", alignItems: "center", gap: 5 }}>
                        <Layers size={12} /> 同族版本与多处副本 ({selectedFamilyMembers.length || 1})
                      </span>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 10.5, padding: "1px 6px", color: "var(--c-primary)" }}
                        onClick={() => void handleToggleFamilyDetached()}
                      >
                        <Unlink size={11} />
                        {selected.familyDetached ? "恢复归族" : "拆出独立成项"}
                      </button>
                    </div>
                    {selectedFamilyMembers.map((fm) => {
                      const isCurr = fm.id === selected.id;
                      return (
                        <button
                          key={fm.id}
                          type="button"
                          onClick={() => {
                            setSelectedId(fm.id);
                            setSelectedFamilyOverride({
                              parentEntry: selectedFamilyMembers[0],
                              activeMember: fm,
                            });
                          }}
                          style={{
                            border: isCurr ? "1px solid var(--c-primary)" : "1px solid var(--c-border-light)",
                            borderRadius: 6,
                            padding: "5px 7px",
                            background: isCurr ? "var(--c-bg-selected)" : "var(--c-bg-page)",
                            textAlign: "left",
                            cursor: "pointer",
                            display: "flex",
                            justifyContent: "space-between",
                            alignItems: "center",
                            gap: 6,
                          }}
                        >
                          <div style={{ minWidth: 0, flex: 1 }}>
                            <div style={{ fontWeight: isCurr ? 700 : 500, fontSize: 11.5, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {fm.originalName}
                            </div>
                            <div style={{ fontSize: 10, color: "var(--c-text-secondary)" }}>
                              .{fm.ext.toUpperCase()} {fm.versionLabel ? `· ${fm.versionLabel}` : ""} · {formatBytes(fm.sizeBytes)}
                              {!fm.pathOnline ? " · 离线" : ""}
                            </div>
                          </div>
                          {fm.pinLabel && (
                            <span className="dl-chip" style={{ fontSize: 10, ...pinChipStyle(fm.pinLabel) }}>
                              {fm.pinLabel}
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                )}

                {/* Built-in Preview Box */}
                <div
                  style={{
                    border: "1px solid var(--c-border)",
                    borderRadius: 10,
                    overflow: "hidden",
                    background: "var(--c-bg-page)",
                    minHeight: 220,
                  }}
                >
                  {!selected.pathOnline || inspect?.previewKind === "missing" ? (
                    <div style={{ padding: 24, textAlign: "center", fontSize: 12, color: "var(--c-text-secondary)" }}>
                      <WifiOff size={22} style={{ marginBottom: 6, opacity: 0.7 }} />
                      <div>文件当前离线或待重定位，重挂载对应 NAS / 文件夹后自动恢复原件直览</div>
                    </div>
                  ) : inspect?.previewKind === "pdf" ? (
                    <iframe
                      src={`${toAssetUrl(selected.fullPath)}#view=FitH`}
                      title={selected.originalName}
                      style={{ width: "100%", height: 260, border: 0, display: "block" }}
                    />
                  ) : inspect?.previewKind === "image" ? (
                    <img
                      src={toAssetUrl(selected.fullPath)}
                      alt={selected.originalName}
                      style={{ width: "100%", maxHeight: 260, objectFit: "contain", display: "block" }}
                    />
                  ) : inspect?.previewKind === "zip" ? (
                    <div style={{ padding: 10, maxHeight: 240, overflowY: "auto", fontSize: 11.5 }}>
                      <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 700, marginBottom: 6 }}>
                        <FileArchive size={14} /> 压缩包透视（已适配中文编码 · 共 {inspect.zipEntries.length} 项）
                      </div>
                      {inspect.zipEntries.map((ze, idx) => (
                        <div key={idx} style={{ padding: "3px 0", borderBottom: "1px solid var(--c-border-light)", display: "flex", justifyContent: "space-between", gap: 8 }}>
                          <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{ze.name}</span>
                          <span className="font-mono-code" style={{ color: "var(--c-text-secondary)", flexShrink: 0 }}>{formatBytes(ze.sizeBytes)}</span>
                        </div>
                      ))}
                    </div>
                  ) : inspect?.previewKind === "text" ? (
                    <pre className="font-mono-code" style={{ margin: 0, padding: 10, fontSize: 11, maxHeight: 240, overflow: "auto", whiteSpace: "pre-wrap" }}>
                      {inspect.textPreview}
                    </pre>
                  ) : (
                    <div style={{ padding: 24, textAlign: "center", fontSize: 12, color: "var(--c-text-secondary)" }}>
                      <FileText size={22} style={{ marginBottom: 6, opacity: 0.7 }} />
                      <div>{selected.ext ? `.${selected.ext.toUpperCase()} 原件` : "文件"} · 点击右上角「打开」用本机默认程序阅览</div>
                    </div>
                  )}
                </div>

                {/* Standard Citation Proposal + AI Explain */}
                <div className="ui-panel-subtle" style={{ padding: 9, fontSize: 12, display: "flex", flexDirection: "column", gap: 5 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span style={{ fontWeight: 600, color: "var(--c-text-secondary)" }}>规范编目建议</span>
                    <div style={{ display: "flex", gap: 5 }}>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "2px 6px" }}
                        disabled={physicalRenaming || !selected.pathOnline}
                        onClick={async () => {
                          const proposal = inspect?.standardNameProposal || selected.standardNameProposal;
                          if (!proposal || physicalRenaming) return;
                          setPhysicalRenaming(true);
                          try {
                            await api.organizerRenameEntry(selected.id, proposal);
                            await loadList();
                            onTriggerSeal("已重命名原件", proposal, "gold");
                          } catch (err) {
                            onTriggerSeal("重命名原件失败", String(err), "oxblood");
                          } finally {
                            setPhysicalRenaming(false);
                          }
                        }}
                        title="按规范编目建议重命名原件（可在整卷中心撤销）"
                      >
                        {physicalRenaming ? "重命名中..." : "重命名原件"}
                      </button>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "2px 6px" }}
                        onClick={() => {
                          const text = inspect?.standardNameProposal || selected.standardNameProposal;
                          void navigator.clipboard
                            .writeText(text)
                            .then(() => onTriggerSeal("已复制规范名称", text, "gold"))
                            .catch((err) => onTriggerSeal("复制失败", String(err), "oxblood"));
                        }}
                      >
                        <Copy size={11} /> 复制
                      </button>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, padding: "2px 6px", color: "var(--c-primary)" }}
                        onClick={() =>
                          onAskAi(
                            `请查看这件卷宗材料在库中的关联信息：文件名「${selected.originalName}」，归属案件「${selected.matterCode || "未归案"}」，参考号「${selected.docReferenceNo || "无"}」，请帮我确认它的程序定位与下一步是否需要更新排期。`,
                            selected.matterCode || undefined
                          )
                        }
                      >
                        <Sparkles size={11} /> 问 AI
                      </button>
                    </div>
                  </div>
                  <div style={{ fontWeight: 600, wordBreak: "break-all" }}>
                    {inspect?.standardNameProposal || selected.standardNameProposal}
                  </div>
                </div>

                {/* Bilingual Dual-Track & Mirror Sync Pairing Card */}
                <div className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 8, fontSize: 12 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span style={{ fontWeight: 700, color: "var(--c-text-secondary)", display: "inline-flex", alignItems: "center", gap: 5 }}>
                      <Globe size={12} /> 中英双轨与客户交付属性
                    </span>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11, padding: "1px 6px" }}
                      onClick={() => {
                        setOrganizerTab("sync");
                        setOrganizerOpen(true);
                      }}
                    >
                      打开镜像同步中心
                    </button>
                  </div>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 6 }}>
                    <div>
                      <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>语言</div>
                      <CustomSelect
                        compact
                        width="100%"
                        value={editLangVariant}
                        onChange={setEditLangVariant}
                        options={[
                          { value: "ZH", label: "ZH 中文" },
                          { value: "EN", label: "EN 英文" },
                          { value: "BI", label: "BI 双语" },
                        ]}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>适用对象</div>
                      <CustomSelect
                        compact
                        width="100%"
                        value={editAudienceScope}
                        onChange={setEditAudienceScope}
                        options={[
                          { value: "official", label: "官方/质证" },
                          { value: "client", label: "客户交付" },
                          { value: "internal", label: "内部底稿" },
                        ]}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 2 }}>译文同步</div>
                      <CustomSelect
                        compact
                        width="100%"
                        value={editTranslationStatus}
                        onChange={setEditTranslationStatus}
                        options={[
                          { value: "none", label: "无需翻译" },
                          { value: "needed", label: "待翻英文" },
                          { value: "in_progress", label: "翻译推进中" },
                          { value: "synced", label: "双语已对齐" },
                          { value: "outdated", label: "英文滞后" },
                        ]}
                      />
                    </div>
                  </div>
                  {selected.counterpartEntryId ? (
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, background: "var(--c-bg-page)", padding: "5px 8px", borderRadius: 6 }}>
                      <span style={{ fontSize: 11, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        对应件：{selected.counterpartName || `#${selected.counterpartEntryId}`}
                      </span>
                      <div style={{ display: "flex", gap: 4, flexShrink: 0 }}>
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ fontSize: 11, padding: "2px 6px" }}
                          onClick={() => setSelectedId(selected.counterpartEntryId!)}
                        >
                          跳转
                        </button>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 11, padding: "2px 6px" }}
                          onClick={async () => {
                            try {
                              await api.dossierUnlinkBilingual(selected.id);
                              await loadList();
                              onTriggerSeal("已解除中英对应关系", selected.originalName, "gold");
                            } catch (err) {
                              onTriggerSeal("解绑中英对应件失败", String(err), "oxblood");
                            }
                          }}
                        >
                          解绑
                        </button>
                      </div>
                    </div>
                  ) : (
                    <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                      <div style={{ flex: 1, minWidth: 0 }}>
                        <CustomSelect
                          compact
                          width="100%"
                          searchable
                          value={linkPartnerId}
                          onChange={setLinkPartnerId}
                          placeholder="选择同案中/英文对应件进行配对..."
                          options={[
                            { value: "", label: "选择同案中/英文对应件进行配对..." },
                            ...partnerCandidates.map((x) => ({
                              value: String(x.id),
                              label: `[${x.langVariant || "ZH"}] ${x.originalName}`,
                              sublabel: x.matterCode || undefined,
                            })),
                          ]}
                        />
                      </div>
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11, whiteSpace: "nowrap" }}
                        disabled={!linkPartnerId}
                        onClick={async () => {
                          if (!linkPartnerId) return;
                          try {
                            await api.dossierLinkBilingual(selected.id, Number(linkPartnerId));
                            setLinkPartnerId("");
                            await loadList();
                            onTriggerSeal("中英对应件已配对关联", selected.originalName, "gold");
                          } catch (err) {
                            onTriggerSeal("中英配对关联失败", String(err), "oxblood");
                          }
                        }}
                      >
                        <Link2 size={11} /> 配对
                      </button>
                    </div>
                  )}
                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 11, flex: 1 }}
                      onClick={async () => {
                        try {
                          const res = await api.dossierCreateFollowupTask(selected.id, "translation_en");
                          await loadList();
                          onMutated?.();
                          onRefreshWorkbench();
                          onTriggerSeal(
                            res.nodeCode ? `已生成案件任务 ${res.nodeCode}` : "已加入今日待办",
                            res.title,
                            "gold"
                          );
                        } catch (err) {
                          onTriggerSeal("生成英文翻译任务失败", String(err), "oxblood");
                        }
                      }}
                    >
                      生成英文翻译/汇报任务
                    </button>
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 11, flex: 1 }}
                      onClick={async () => {
                        try {
                          const res = await api.dossierCreateFollowupTask(selected.id, "firm_share_sync");
                          onMutated?.();
                          onRefreshWorkbench();
                          onTriggerSeal(
                            res.nodeCode ? `已生成归档任务 ${res.nodeCode}` : "已加入今日待办",
                            res.title,
                            "gold"
                          );
                        } catch (err) {
                          onTriggerSeal("生成共享盘同步待办失败", String(err), "oxblood");
                        }
                      }}
                    >
                      生成共享盘同步待办
                    </button>
                  </div>
                </div>

                {/* Dynamic Workflow Node Recommender */}
                <div>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ width: "100%", justifyContent: "space-between", fontSize: 12 }}
                    onClick={() => setShowRecommender((v) => !v)}
                  >
                    <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                      <Scale size={13} style={{ color: "var(--c-primary)" }} /> 关联节点建议
                    </span>
                    <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                      {showRecommender ? "收起" : "展开"}
                    </span>
                  </button>
                  {showRecommender && (
                    <div style={{ marginTop: 8 }}>
                      <NodeRecommendationPanel
                        compact
                        title="附件节点推演提案"
                        request={{
                          mode: "dossier_entry",
                          dossierEntryId: selected.id,
                          filePath: selected.fullPath,
                          matterCode: editMatter || selected.matterCode || undefined,
                        }}
                        matters={allMatters}
                        onMatterCreated={(m) => {
                          setLocalCreatedMatters((prev) => [m, ...prev]);
                          setEditMatter(m.matterCode);
                          onMutated?.();
                          onRefreshWorkbench();
                        }}
                        onAdopted={async (res) => {
                          onMutated?.();
                          onRefreshWorkbench();
                          if (res.assignedDossierMatter && !editMatter) {
                            setEditMatter(res.assignedDossierMatter);
                          }
                          await loadList();
                          onTriggerSeal(
                            `已采纳 ${res.createdNodes.length} 个排期节点`,
                            selected.originalName,
                            "oxblood"
                          );
                        }}
                      />
                    </div>
                  )}
                </div>

                {/* Metadata Form */}
                <div style={{ display: "flex", flexDirection: "column", gap: 8, fontSize: 12 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
                    <div>
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 4, marginBottom: 3 }}>
                        <span style={{ color: "var(--c-text-secondary)" }}>归属案件</span>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 10.5, padding: "0 5px", color: "var(--c-primary)", fontWeight: 600 }}
                          onClick={() =>
                            setQuickCaseTarget((prev) => (prev === "inspector" ? null : "inspector"))
                          }
                        >
                          <FolderPlus size={10.5} /> {quickCaseTarget === "inspector" ? "收起" : "＋ 新建"}
                        </button>
                      </div>
                      <CustomSelect
                        compact
                        width="100%"
                        value={editMatter}
                        onChange={(val) => {
                          if (val === "__CREATE_NEW_MATTER__") {
                            setQuickCaseTarget("inspector");
                            return;
                          }
                          setEditMatter(val);
                        }}
                        options={[
                          { value: "", label: "未归案" },
                          { value: "__CREATE_NEW_MATTER__", label: "＋ 自动新建案件…" },
                          ...allMatters.map((m) => ({ value: m.matterCode, label: m.matterCode })),
                        ]}
                      />
                    </div>
                    <div>
                      <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>阶段目录</div>
                      <CustomSelect
                        compact
                        width="100%"
                        value={editStage}
                        onChange={setEditStage}
                        options={CANONICAL_FOLDERS.map((f) => ({ value: f, label: f }))}
                      />
                    </div>
                  </div>
                  {quickCaseTarget === "inspector" && (
                    <InlineQuickCaseCreator
                      compact
                      seedText={selected.originalName}
                      seedFilePaths={selected.fullPath ? [selected.fullPath] : undefined}
                      defaultCreateStarterNodes={false}
                      onCancel={() => setQuickCaseTarget(null)}
                      onCreated={(res) => {
                        setLocalCreatedMatters((prev) => [res.matter, ...prev]);
                        setEditMatter(res.matter.matterCode);
                        setQuickCaseTarget(null);
                        onMutated?.();
                        onRefreshWorkbench();
                        void api
                          .dossierUpdate(selected.id, { matterCode: res.matter.matterCode })
                          .then(() => loadList())
                          .catch(() => {});
                      }}
                    />
                  )}

                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
                    <div>
                      <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>提交方 / 角色</div>
                      <input className="input-token" style={{ width: "100%", padding: "5px 8px", fontSize: 12 }} value={editParty} onChange={(e) => setEditParty(e.target.value)} placeholder="如：被告" />
                    </div>
                    <div>
                      <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>证据 / 附件号</div>
                      <input className="input-token" style={{ width: "100%", padding: "5px 8px", fontSize: 12 }} value={editEvidenceNo} onChange={(e) => setEditEvidenceNo(e.target.value)} placeholder="如：证据23" />
                    </div>
                  </div>

                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
                    <div>
                      <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>形态标签</div>
                      <input className="input-token" style={{ width: "100%", padding: "5px 8px", fontSize: 12 }} value={editFormTags} onChange={(e) => setEditFormTags(e.target.value)} placeholder="公证, 已签署" />
                    </div>
                    <div>
                      <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>版本标识</div>
                      <input className="input-token" style={{ width: "100%", padding: "5px 8px", fontSize: 12 }} value={editVersionLabel} onChange={(e) => setEditVersionLabel(e.target.value)} placeholder="V1.2/定稿" />
                    </div>
                    <div>
                      <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>文书日期</div>
                      <input className="input-token" style={{ width: "100%", padding: "5px 8px", fontSize: 12 }} value={editDocDate} onChange={(e) => setEditDocDate(e.target.value)} placeholder="YYYY-MM-DD" />
                    </div>
                  </div>

                  <div>
                    <div style={{ color: "var(--c-text-secondary)", marginBottom: 3 }}>阅卷批注</div>
                    <textarea className="input-token" rows={2} style={{ width: "100%", padding: "6px 8px", fontSize: 12 }} value={editNotes} onChange={(e) => setEditNotes(e.target.value)} />
                  </div>

                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                      SHA: {selected.sha256 ? `${selected.sha256.slice(0, 12)}…` : "未计算"}
                    </span>
                    <button type="button" className="btn-primary" onClick={() => void handleSaveMeta()}>
                      保存编目
                    </button>
                  </div>
                </div>
              </div>
              )}
            </>
          )}
        </div>
      )}

      {/* Modal: Relink Root */}
      {relinkModalRoot && (
        <div
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 90,
            background: "var(--c-overlay)",
            display: "flex",
            justifyContent: "center",
            alignItems: "center",
            padding: 20,
          }}
          onClick={() => setRelinkModalRoot(null)}
        >
          <form
            onClick={(e) => e.stopPropagation()}
            onSubmit={handleSubmitRelink}
            className="ui-card"
            style={{
              width: "min(520px, 94vw)",
              padding: 18,
              display: "flex",
              flexDirection: "column",
              gap: 12,
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong style={{ fontSize: 14 }}>重定位卷宗根目录 · {relinkModalRoot.label}</strong>
              <button type="button" className="btn-ghost" onClick={() => setRelinkModalRoot(null)}>
                <X size={14} />
              </button>
            </div>
            <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
              适用于 NAS 挂载盘符变化、目录迁移或连接恢复。系统将原地更新索引路径与在线状态，不复制也不改名原始文件。
            </div>
            <div style={{ display: "flex", gap: 8 }}>
              <input
                className="input-token font-mono-code"
                style={{ flex: 1, fontSize: 12 }}
                value={relinkPathInput}
                onChange={(e) => setRelinkPathInput(e.target.value)}
                placeholder="/Volumes/New-NAS/2026_IP_Dossiers"
              />
              <button
                type="button"
                className="btn-secondary"
                onClick={async () => {
                  const picked = await api.pickLocalPaths(true, false).catch(() => []);
                  if (picked.length) setRelinkPathInput(picked[0]);
                }}
              >
                浏览目录…
              </button>
            </div>
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
              <button type="button" className="btn-secondary" onClick={() => setRelinkModalRoot(null)}>
                取消
              </button>
              <button type="submit" className="btn-primary">
                确认重定位
              </button>
            </div>
          </form>
        </div>
      )}

      {/* Modal: Import Manifest JSONL */}
      {manifestModalOpen && (
        <div
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 90,
            background: "var(--c-overlay)",
            display: "flex",
            justifyContent: "center",
            alignItems: "center",
            padding: 20,
          }}
          onClick={() => setManifestModalOpen(false)}
        >
          <form
            onClick={(e) => e.stopPropagation()}
            onSubmit={handleSubmitManifest}
            className="ui-card"
            style={{
              width: "min(540px, 94vw)",
              padding: 18,
              display: "flex",
              flexDirection: "column",
              gap: 10,
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong style={{ fontSize: 14 }}>导入只读 manifest.jsonl 索引</strong>
              <button type="button" className="btn-ghost" onClick={() => setManifestModalOpen(false)}>
                <X size={14} />
              </button>
            </div>
            <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
              用于导入万份级历史归档清册或当前不在线的 NAS 编目清单，完全只读且支持事后目录重定位。
            </div>
            <div style={{ display: "flex", gap: 8 }}>
              <input
                className="input-token font-mono-code"
                style={{ flex: 1, fontSize: 12 }}
                value={manifestPathInput}
                onChange={(e) => setManifestPathInput(e.target.value)}
                placeholder="manifest.jsonl 绝对路径..."
              />
              <button
                type="button"
                className="btn-secondary"
                onClick={async () => {
                  const picked = await api.pickLocalPaths(false, false).catch(() => []);
                  if (picked.length) setManifestPathInput(picked[0]);
                }}
              >
                浏览文件…
              </button>
            </div>
            <input
              className="input-token font-mono-code"
              style={{ fontSize: 12 }}
              value={virtualRootInput}
              onChange={(e) => setVirtualRootInput(e.target.value)}
              placeholder="卷宗虚拟或实际根路径（如 /Volumes/NAS/CaseArchive）"
            />
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
              <input
                className="input-token"
                style={{ fontSize: 12 }}
                value={manifestLabelInput}
                onChange={(e) => setManifestLabelInput(e.target.value)}
                placeholder="挂载标签（如：2026历史NAS卷宗）"
              />
              <input
                className="input-token"
                style={{ fontSize: 12 }}
                value={manifestMatterInput}
                onChange={(e) => setManifestMatterInput(e.target.value)}
                placeholder="默认归属案号（可选，如 XL-101）"
              />
            </div>
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 4 }}>
              <button type="button" className="btn-secondary" onClick={() => setManifestModalOpen(false)}>
                取消
              </button>
              <button type="submit" className="btn-primary">
                导入索引
              </button>
            </div>
          </form>
        </div>
      )}

      {/* Modal: Create Frozen Submission Batch */}
      {collectionModalOpen && (
        <div
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 90,
            background: "var(--c-overlay)",
            display: "flex",
            justifyContent: "center",
            alignItems: "center",
            padding: 20,
          }}
          onClick={() => setCollectionModalOpen(false)}
        >
          <form
            onClick={(e) => e.stopPropagation()}
            onSubmit={handleCreateCollection}
            className="ui-card"
            style={{
              width: "min(480px, 94vw)",
              padding: 18,
              display: "flex",
              flexDirection: "column",
              gap: 10,
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong style={{ fontSize: 14 }}>新建冻存提交批次快照</strong>
              <button type="button" className="btn-ghost" onClick={() => setCollectionModalOpen(false)}>
                <X size={14} />
              </button>
            </div>
            <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
              {checkedIds.size > 0
                ? `将固定当前已勾选的 ${checkedIds.size} 份材料原貌及证据序号快照。`
                : `未勾选具体条目，将冻存当前列表前 ${Math.min(100, entries.length)} 份材料。`}
            </div>
            <input
              className="input-token"
              style={{ fontSize: 12.5 }}
              value={newCollectionName}
              onChange={(e) => setNewCollectionName(e.target.value)}
              placeholder="如：XL-101 第一次庭前证据交换批次"
            />
            <div style={{ display: "flex", gap: 8 }}>
              <CustomSelect
                compact
                width="100%"
                value={newCollectionKind}
                onChange={(v) => setNewCollectionKind(v as "submission" | "hearing_pack")}
                options={[
                  { value: "submission", label: "正式提交批次" },
                  { value: "hearing_pack", label: "庭审/口审随身包" },
                ]}
              />
            </div>
            <input
              className="input-token"
              style={{ fontSize: 12 }}
              value={newCollectionNote}
              onChange={(e) => setNewCollectionNote(e.target.value)}
              placeholder="批次备注（如法院提交回执号/合议庭要求）..."
            />
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 4 }}>
              <button type="button" className="btn-secondary" onClick={() => setCollectionModalOpen(false)}>
                取消
              </button>
              <button type="submit" className="btn-primary">
                确认冻存
              </button>
            </div>
          </form>
        </div>
      )}

      {/* Fullscreen Reading Overlay (Double-Click / Spacebar) */}
      {qlShouldRender && selected && (
        <div
          className="casy-backdrop dossier-fullscreen-overlay"
          data-state={qlState}
          onClick={() => setQuickLookOpen(false)}
        >
          <div
            className="casy-dialog"
            data-state={qlState}
            onClick={(e) => e.stopPropagation()}
            style={{
              width: "min(1120px, 95vw)",
              height: "90vh",
              background: "var(--c-bg-elevated)",
              border: "1px solid var(--c-border-strong)",
              borderRadius: 14,
              overflow: "hidden",
              display: "flex",
              flexDirection: "column",
            }}
          >
            <div
              style={{
                padding: "12px 18px",
                borderBottom: "1px solid var(--c-border-light)",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 10,
              }}
            >
              <div style={{ minWidth: 0, display: "flex", alignItems: "center", gap: 8 }}>
                <strong style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                  {selected.originalName}
                </strong>
                {quickLookRowIndex >= 0 && (
                  <span className="font-mono-code tabular-nums" style={{ fontSize: 11.5, color: "var(--c-text-secondary)", flexShrink: 0 }}>
                    {quickLookRowIndex + 1} / {displayRows.length}
                  </span>
                )}
              </div>
              <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 12, padding: "4px 8px" }}
                  disabled={!selected.pathOnline}
                  onClick={() => openDefaultLocalPath(selected.fullPath)}
                  title="用本机默认程序打开原件"
                >
                  <ExternalLink size={13} /> 打开原件
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 12, padding: "4px 8px" }}
                  disabled={getQuickLookAdjacentIndex(displayRows.length, quickLookRowIndex, -1) === null}
                  onClick={() => stepQuickLook(-1)}
                  title="上一份 (←)"
                >
                  <ChevronLeft size={14} /> 上一份
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 12, padding: "4px 8px" }}
                  disabled={getQuickLookAdjacentIndex(displayRows.length, quickLookRowIndex, 1) === null}
                  onClick={() => stepQuickLook(1)}
                  title="下一份 (→)"
                >
                  下一份 <ChevronRight size={14} />
                </button>
                <button type="button" className="btn-secondary" onClick={() => setQuickLookOpen(false)}>
                  <X size={14} /> 关闭 (Esc)
                </button>
              </div>
            </div>
            <div style={{ flex: 1, overflow: "auto", background: "var(--c-bg-page)" }}>
              {!selected.pathOnline || inspect?.previewKind === "missing" ? (
                <div style={{ padding: 40, textAlign: "center", color: "var(--c-text-secondary)" }}>
                  原件当前离线或尚未重定位
                </div>
              ) : inspect?.previewKind === "pdf" ? (
                <iframe src={`${toAssetUrl(selected.fullPath)}#view=FitH`} title={selected.originalName} style={{ width: "100%", height: "100%", border: 0 }} />
              ) : inspect?.previewKind === "image" ? (
                <img src={toAssetUrl(selected.fullPath)} alt={selected.originalName} style={{ maxWidth: "100%", maxHeight: "100%", margin: "0 auto", display: "block" }} />
              ) : inspect?.previewKind === "text" ? (
                <pre className="font-mono-code" style={{ padding: 20, margin: 0, fontSize: 13, lineHeight: 1.6, whiteSpace: "pre-wrap", wordBreak: "break-word" }}>{inspect.textPreview}</pre>
              ) : inspect?.previewKind === "zip" ? (
                <div style={{ padding: 20 }}>
                  <div style={{ fontWeight: 700, marginBottom: 8, fontSize: 13 }}>
                    压缩包内含文件（共 {inspect.zipEntries.length} 项）
                  </div>
                  <div className="ui-hairline-list">
                    {inspect.zipEntries.map((ze, idx) => (
                      <div key={idx} className="ui-hairline-row" style={{ fontSize: 12 }}>
                        <span className="font-mono-code">{ze.name}</span>
                        <span className="font-mono-code" style={{ color: "var(--c-text-secondary)" }}>{formatBytes(ze.sizeBytes)}</span>
                      </div>
                    ))}
                  </div>
                </div>
              ) : (
                <div style={{ padding: 40, textAlign: "center" }}>请点击右上角用系统应用打开原件</div>
              )}
            </div>
          </div>
        </div>
      )}
      <DossierOrganizerModal
        open={organizerOpen}
        matters={matters}
        sandboxMode={sandboxMode}
        initialMatterCode={matterFilter}
        initialTab={organizerTab}
        onClose={() => setOrganizerOpen(false)}
        onDone={() => {
          void loadList();
          onMutated?.();
          onRefreshWorkbench();
        }}
        onTriggerSeal={onTriggerSeal}
      />
      <EvidenceDirectoryModal
        open={Boolean(evidenceModalCollection)}
        collection={evidenceModalCollection}
        onClose={() => setEvidenceModalCollection(null)}
        onMutated={() => {
          void loadList();
          onMutated?.();
        }}
        onTriggerSeal={onTriggerSeal}
      />

      {syncDrawerOpen && (
        <div
          className="casy-backdrop"
          data-state="entered"
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 82,
            background: "var(--c-overlay)",
            display: "grid",
            placeItems: "center",
            padding: 20,
          }}
          onClick={() => setSyncDrawerOpen(false)}
        >
          <div
            className="ui-card casy-dialog"
            data-state="entered"
            style={{
              width: "min(760px, 94vw)",
              maxHeight: "82vh",
              display: "flex",
              flexDirection: "column",
              overflow: "hidden",
            }}
            onClick={(e) => e.stopPropagation()}
          >
            <div
              style={{
                padding: "12px 16px",
                borderBottom: "1px solid var(--c-border-light)",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 8,
              }}
            >
              <strong style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 14 }}>
                <Cloud size={15} style={{ color: "var(--c-primary)" }} /> 网盘同步变更与云端占位审计（{syncChanges.length} 条待确认）
              </strong>
              <div style={{ display: "flex", gap: 6 }}>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5 }}
                  disabled={auditingCloud}
                  onClick={() => void handleAuditCloudSync()}
                >
                  <RefreshCw size={12} /> {auditingCloud ? "巡检中…" : "重新巡检"}
                </button>
                {syncChanges.length > 0 && (
                  <button
                    type="button"
                    className="btn-primary"
                    style={{ fontSize: 11.5 }}
                    onClick={() => void handleAckAllSyncChanges()}
                  >
                    全部标为已知晓
                  </button>
                )}
                <button type="button" className="btn-ghost" onClick={() => setSyncDrawerOpen(false)}>
                  <X size={15} />
                </button>
              </div>
            </div>
            <div
              className="scroll-stack"
              style={{
                flex: 1,
                overflowY: "auto",
                padding: 14,
                display: "flex",
                flexDirection: "column",
                gap: 8,
              }}
            >
              {syncChanges.length === 0 ? (
                <div style={{ padding: 36, textAlign: "center", color: "var(--c-text-secondary)", fontSize: 12.5 }}>
                  当前无未确认的网盘新增、修改或云端占位文件。
                </div>
              ) : (
                syncChanges.map((ch) => {
                  const badge =
                    ch.changeKind === "added"
                      ? { label: "新增入库", color: "var(--c-success)" }
                      : ch.changeKind === "modified"
                      ? { label: "内容更新", color: "var(--c-primary)" }
                      : ch.changeKind === "pending_cloud"
                      ? { label: "云端占位待下载", color: "var(--c-warning)" }
                      : { label: "本地缺失", color: "var(--c-danger)" };
                  return (
                    <div
                      key={ch.id}
                      style={{
                        flexShrink: 0,
                        border: "1px solid var(--c-border-light)",
                        borderRadius: 8,
                        padding: "9px 11px",
                        background: "var(--c-bg-page)",
                        display: "flex",
                        justifyContent: "space-between",
                        alignItems: "flex-start",
                        gap: 10,
                      }}
                    >
                      <div style={{ minWidth: 0 }}>
                        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                          <span
                            className="dl-chip"
                            style={{ fontSize: 10.5, color: badge.color, borderColor: badge.color }}
                          >
                            {badge.label}
                          </span>
                          <strong style={{ fontSize: 12.5 }}>{ch.fileName}</strong>
                          {ch.matterCode && (
                            <span className="dl-chip font-mono-code" style={{ fontSize: 10.5 }}>
                              {ch.matterCode}
                            </span>
                          )}
                        </div>
                        <div className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)", marginTop: 3, wordBreak: "break-all" }}>
                          {ch.rootLabel || "同步目录"} · {ch.relPath}
                        </div>
                        <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 2 }}>
                          {ch.detail} · {ch.detectedAt.slice(0, 19).replace("T", " ")}
                        </div>
                      </div>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 11, flexShrink: 0 }}
                        onClick={() => void handleAckAllSyncChanges([ch.id])}
                      >
                        已知晓
                      </button>
                    </div>
                  );
                })
              )}
            </div>
          </div>
        </div>
      )}
      {unfiledDrag && (
        <div
          className="ui-card"
          style={{
            position: "fixed",
            left: unfiledDrag.x + 12,
            top: unfiledDrag.y + 12,
            zIndex: 140,
            padding: "5px 10px",
            fontSize: 11.5,
            fontWeight: 600,
            pointerEvents: "none",
            borderColor: "var(--c-primary)",
          }}
        >
          归档：{unfiledDrag.entry.originalName}
          {unfiledDrag.hoverTarget
            ? ` → ${unfiledDrag.hoverTarget.value}`
            : "（拖至左侧案件或 01~06 阶段）"}
        </div>
      )}
    </div>
  );
};
