import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  areSavedViewQueriesEqual,
  DEFAULT_DOSSIER_FILTERS,
  deserializeDossierSavedView,
  filterAndScorePaletteItems,
  getQuickLookAdjacentIndex,
  isDossierFiltered,
  isOmniPreviewStale,
  resetDossierFilters,
  scoreMultiTokenMatch,
  serializeDossierViewQuery,
  tokenizeSearchQuery,
} from "../src/views/dossier/dossierHelpers.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

test("serializeDossierViewQuery and deserializeDossierSavedView preserve langFilter and all filter fields", () => {
  const filters = {
    ...DEFAULT_DOSSIER_FILTERS,
    matterFilter: "P-101",
    stageFolder: "03 证据材料",
    partyRole: "原告",
    pinFilter: "庭审必带",
    extFilter: "pdf",
    langFilter: "EN",
    smartView: "starred",
    sortBy: "recent",
    groupByFamily: false,
    search: "公证书 翻译",
  };
  const json = JSON.stringify(serializeDossierViewQuery(filters, "local"));
  const restored = deserializeDossierSavedView(json);

  assert.equal(restored.matterFilter, "P-101");
  assert.equal(restored.stageFolder, "03 证据材料");
  assert.equal(restored.partyRole, "原告");
  assert.equal(restored.pinFilter, "庭审必带");
  assert.equal(restored.extFilter, "pdf");
  assert.equal(restored.langFilter, "EN");
  assert.equal(restored.smartView, "starred");
  assert.equal(restored.sortBy, "recent");
  assert.equal(restored.groupByFamily, false);
  assert.equal(restored.search, "公证书 翻译");
});

test("resetDossierFilters clears langFilter and all query filters while preserving display prefs if requested", () => {
  const reset = resetDossierFilters({ sortBy: "name", groupByFamily: false });
  assert.equal(reset.langFilter, "");
  assert.equal(reset.matterFilter, "");
  assert.equal(reset.extFilter, "");
  assert.equal(reset.smartView, "all");
  assert.equal(reset.search, "");
  assert.equal(reset.sortBy, "name");
  assert.equal(reset.groupByFamily, false);
  assert.equal(isDossierFiltered(reset), false);
});

test("isDossierFiltered detects langFilter alone and areSavedViewQueriesEqual compares langFilter", () => {
  assert.equal(isDossierFiltered(DEFAULT_DOSSIER_FILTERS), false);
  assert.equal(
    isDossierFiltered({ ...DEFAULT_DOSSIER_FILTERS, langFilter: "EN" }),
    true
  );
  assert.equal(
    isDossierFiltered({ ...DEFAULT_DOSSIER_FILTERS, langFilter: "BI" }),
    true
  );

  const qZh = JSON.stringify(
    serializeDossierViewQuery({ ...DEFAULT_DOSSIER_FILTERS, langFilter: "ZH" })
  );
  const qEn = JSON.stringify(
    serializeDossierViewQuery({ ...DEFAULT_DOSSIER_FILTERS, langFilter: "EN" })
  );
  assert.equal(areSavedViewQueriesEqual(qZh, qZh), true);
  assert.equal(areSavedViewQueriesEqual(qZh, qEn), false);
});

test("getQuickLookAdjacentIndex handles empty lists, boundaries, and middle navigation", () => {
  assert.equal(getQuickLookAdjacentIndex(0, 0, 1), null);
  assert.equal(getQuickLookAdjacentIndex(0, 0, -1), null);
  assert.equal(getQuickLookAdjacentIndex(5, 0, -1), null);
  assert.equal(getQuickLookAdjacentIndex(5, 0, 1), 1);
  assert.equal(getQuickLookAdjacentIndex(5, 4, 1), null);
  assert.equal(getQuickLookAdjacentIndex(5, 4, -1), 3);
  assert.equal(getQuickLookAdjacentIndex(5, 2, -1), 1);
  assert.equal(getQuickLookAdjacentIndex(5, 2, 1), 3);
  assert.equal(getQuickLookAdjacentIndex(5, -1, 1), 0);
  assert.equal(getQuickLookAdjacentIndex(5, -1, -1), 4);
});

test("CommandPalette multi-token search matches out-of-order space-separated terms and prioritizes open nodes", () => {
  assert.deepEqual(tokenizeSearchQuery("  P-101   听证  "), ["p-101", "听证"]);
  assert.ok(scoreMultiTokenMatch("P-101 国知局口头审理听证", ["听证", "p-101"]) > 0);
  assert.equal(scoreMultiTokenMatch("P-101 起诉状", ["听证", "p-101"]), 0);

  const items = [
    { id: 1, text: "P-101 口审听证通知", closed: true },
    { id: 2, text: "P-101 准备口审听证材料", closed: false },
    { id: 3, text: "P-202 口审听证", closed: false },
  ];
  const matched = filterAndScorePaletteItems(
    items,
    (x) => x.text,
    "听证 p-101",
    5,
    (x) => (x.closed ? 0 : 20)
  );
  assert.equal(matched.length, 2);
  assert.equal(matched[0].id, 2); // Open node beats closed node
  assert.equal(matched[1].id, 1);
});

test("isOmniPreviewStale detects 85ms fast-typing stale preview race", () => {
  assert.equal(isOmniPreviewStale(null, "明天交答辩意见"), true);
  assert.equal(isOmniPreviewStale("明天交", "明天交答辩意见"), true);
  assert.equal(isOmniPreviewStale("明天交答辩意见", "  明天交答辩意见 "), false);
  assert.equal(isOmniPreviewStale(null, "   "), false);
});

test("M3 files have zero native <select>, proper Escape guards, lazy recommender, AI label, and collection removal", () => {
  const dossierView = fs.readFileSync(path.join(ROOT, "src/views/DossierView.tsx"), "utf8");
  const organizer = fs.readFileSync(path.join(ROOT, "src/components/DossierOrganizerModal.tsx"), "utf8");
  const evidenceModal = fs.readFileSync(path.join(ROOT, "src/views/dossier/EvidenceDirectoryModal.tsx"), "utf8");
  const omniComposer = fs.readFileSync(path.join(ROOT, "src/components/OmniComposer.tsx"), "utf8");
  const omniPocket = fs.readFileSync(path.join(ROOT, "src/components/OmniPocketModal.tsx"), "utf8");
  const cmdPalette = fs.readFileSync(path.join(ROOT, "src/components/CommandPalette.tsx"), "utf8");

  assert.equal(/<select\b/.test(dossierView), false, "DossierView must have zero native <select>");
  assert.equal(/<select\b/.test(organizer), false, "DossierOrganizerModal must have zero native <select>");

  assert.equal(dossierView.includes("useOverlayEscape(savingViewOpen"), true);
  assert.equal(dossierView.includes("useOverlayEscape(syncDrawerOpen"), true);
  assert.equal(dossierView.includes("useState(false); // showRecommender") || dossierView.includes("[showRecommender, setShowRecommender] = useState(false)"), true);
  assert.equal(dossierView.includes('useViewMemory<string>("dossier.sortBy"'), true);
  assert.equal(dossierView.includes('useViewMemory<boolean>("dossier.groupByFamily"'), true);
  assert.equal(dossierView.includes('useViewMemory<"table" | "card">("dossier.viewDensity"'), true);
  assert.equal(dossierView.includes('useViewMemory<"tree" | "stages">("dossier.leftNavMode"'), true);

  assert.equal(evidenceModal.includes("dossierRemoveFromCollection"), true);
  assert.equal(omniComposer.includes("(MiMo 综合)"), false);
  assert.equal(omniComposer.includes("(AI 综合)"), true);
  assert.equal(omniComposer.includes("api.deleteEvent"), true);
  assert.equal(omniPocket.includes("批量统调栏"), true);

  assert.equal(cmdPalette.includes('onOpenScheduleTab("calendar")'), true);
  assert.equal(cmdPalette.includes('onOpenScheduleTab("ledger")'), true);
  assert.equal(cmdPalette.includes("onFeishuPush"), true);
  assert.equal(cmdPalette.includes("onToggleSandbox"), true);
});

test("DossierView preserves pending initialEntryId across familyMembers in loadList, catches openLocalPath rejections, and OmniPocketModal forwards onOpenMatter", () => {
  const dossierView = fs.readFileSync(path.join(ROOT, "src/views/DossierView.tsx"), "utf8");
  const omniPocket = fs.readFileSync(path.join(ROOT, "src/components/OmniPocketModal.tsx"), "utf8");

  assert.equal(dossierView.includes("pendingScrollEntryIdRef.current"), true);
  assert.equal(dossierView.includes("familyMembers?.some((m) => m.id === target)"), true);

  const openPathMatches = [...dossierView.matchAll(/\.openLocalPath\(/g)];
  assert.equal(openPathMatches.length, 2);
  // Both openLocalPath calls must have a .catch(...) rejection handler
  const catchMatches = [...dossierView.matchAll(/\.openLocalPath\([\s\S]{0,120}?\.catch\(/g)];
  assert.equal(catchMatches.length, 2);

  assert.equal(omniPocket.includes("onOpenMatter?:"), true);
  assert.equal(omniPocket.includes("onOpenMatter={"), true);
});
