import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  buildFallbackEventDraftPreview,
  buildFallbackEvidencePreview,
  buildFallbackJournalDraftPreview,
  buildFallbackStageSummaryPreview,
} from "../src/lib/aiPreviewFallback.ts";
import {
  formatCompanionSummaryLabel,
  shouldAutoCollapseCompanionPool,
} from "../src/lib/companionPool.ts";
import type { Matter, NodeItem, ProcessEvent } from "../src/lib/types.ts";
import {
  accumulateZoomDelta,
  clampContinuousZoom,
  computeAnchoredScrollLeft,
  stepZoomLevel,
} from "../src/lib/useWheelZoom.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

// ============================================================================
// Milestone 0 — Shared Motif Primitives & Offline AI Preview Fallbacks
// ============================================================================

test("useWheelZoom pure helpers step discrete levels, accumulate pinch deltas, clamp continuous zoom, and anchor scrollLeft", () => {
  const levels = ["year", "month", "week", "day"] as const;

  assert.equal(stepZoomLevel(levels, "year", "in"), "month");
  assert.equal(stepZoomLevel(levels, "day", "in"), "day");
  assert.equal(stepZoomLevel(levels, "day", "out"), "week");
  assert.equal(stepZoomLevel(levels, "year", "out"), "year");
  assert.equal(stepZoomLevel([], "month", "in"), "month");
  assert.equal(stepZoomLevel(levels, "unknown" as (typeof levels)[number], "in"), "month");

  // Negative deltaY zooms in; positive deltaY zooms out; sign flip resets cleanly
  const r1 = accumulateZoomDelta(0, -25, 42);
  assert.deepEqual(r1, { nextAcc: -25, step: null });
  const r2 = accumulateZoomDelta(r1.nextAcc, -20, 42);
  assert.deepEqual(r2, { nextAcc: 0, step: "in" });

  const flip = accumulateZoomDelta(-30, 18, 42);
  assert.deepEqual(flip, { nextAcc: 18, step: null });
  const out = accumulateZoomDelta(flip.nextAcc, 25, 42);
  assert.deepEqual(out, { nextAcc: 0, step: "out" });

  assert.deepEqual(accumulateZoomDelta(12, 0, 42), { nextAcc: 12, step: null });
  assert.deepEqual(accumulateZoomDelta(12, Number.NaN, 42), { nextAcc: 12, step: null });

  assert.equal(clampContinuousZoom(2, 4, 48), 4);
  assert.equal(clampContinuousZoom(64, 4, 48), 48);
  assert.equal(clampContinuousZoom(24, 4, 48), 24);
  assert.equal(clampContinuousZoom(Number.POSITIVE_INFINITY, 4, 48), 4);

  // Cursor-anchored scrollLeft keeps pointer coordinate pinned when pxPerDay doubles
  const nextScroll = computeAnchoredScrollLeft({
    prevScrollLeft: 200,
    containerLeft: 50,
    clientX: 450,
    stickyLeftWidth: 160,
    prevValue: 16,
    nextValue: 32,
  });
  // pointerOffset = 450 - 50 - 160 = 240; contentX = 200 + 240 = 440; nextContentX = 880 -> 880 - 240 = 640
  assert.equal(nextScroll, 640);

  // No-op when prevValue === nextValue or non-positive
  assert.equal(
    computeAnchoredScrollLeft({
      prevScrollLeft: 120,
      containerLeft: 0,
      clientX: 300,
      prevValue: 16,
      nextValue: 16,
    }),
    120
  );
  assert.equal(
    computeAnchoredScrollLeft({
      prevScrollLeft: -10,
      containerLeft: 0,
      clientX: 300,
      prevValue: 0,
      nextValue: 16,
    }),
    0
  );
});

test("companionPool shouldAutoCollapseCompanionPool honors mainCount and manualOpen override", () => {
  // Auto mode (manualOpen === null): collapse when main canvas has items, expand when empty
  assert.equal(shouldAutoCollapseCompanionPool(0, null), false);
  assert.equal(shouldAutoCollapseCompanionPool(1, null), true);
  assert.equal(shouldAutoCollapseCompanionPool(8, null), true);

  // Explicit user toggle overrides mainCount
  assert.equal(shouldAutoCollapseCompanionPool(5, true), false);
  assert.equal(shouldAutoCollapseCompanionPool(0, true), false);
  assert.equal(shouldAutoCollapseCompanionPool(0, false), true);
  assert.equal(shouldAutoCollapseCompanionPool(5, false), true);

  assert.equal(formatCompanionSummaryLabel("待归档素材", 0, false, "全部已归位"), "待归档素材 (0) · 全部已归位");
  assert.equal(formatCompanionSummaryLabel("待归档素材", 3, true), "待归档素材 (3) · 点击展开或拖拽归位");
  assert.equal(formatCompanionSummaryLabel("待归档素材", 3, false), "待归档素材 (3)");
});

test("aiPreviewFallback deterministic offline previews for evidence, stage summary, journal draft, and event draft", () => {
  // 1. Evidence preview
  const notarized = buildFallbackEvidencePreview({
    filePath: "/tmp/证据01_侵权商品公证书.pdf",
    matterCode: "P-101",
    hint: "附封存实物照片",
  });
  assert.equal(notarized.aiUsed, false);
  assert.equal(notarized.stageFolder, "03 证据材料");
  assert.equal(notarized.sourceLabel, "公证取证原件");
  assert.equal(notarized.partyRole, "第三方");
  assert.equal(notarized.proofPurpose.includes("附封存实物照片"), true);
  assert.equal(notarized.abstractText.includes(notarized.evidenceContent), true);

  const official = buildFallbackEvidencePreview({
    filePath: "/tmp/法院传票及举证通知书.pdf",
    matterCode: "P-101",
  });
  assert.equal(official.stageFolder, "01 官方文书");
  assert.equal(official.partyRole, "官方");
  assert.equal(official.sourceLabel, "官方送达文书");

  // 2. Stage summary preview
  const matter: Matter = {
    id: 1,
    code: "P-101",
    title: "示例专利侵权案",
    clientGroup: "示例客户",
    matterType: "专利诉讼",
    caseStatus: "进行中",
    healthStatus: "正常推进",
    stageSummary: "一审准备中",
    courtName: "广州知识产权法院",
    caseNumber: "(2026)粤73民初101号",
    filingDate: "2026-10-01",
    judgeName: "",
    opposingParty: "示例被告",
    patentTitle: "",
    patentNumber: "",
    clientRole: "原告",
    remarks: "",
    archived: false,
    updatedAt: "2026-12-01",
  };
  const openNodes: NodeItem[] = [
    {
      id: 1,
      code: "P-101-02",
      matterId: 1,
      matterCode: "P-101",
      clientGroup: "示例客户",
      matterTitle: "示例专利侵权案",
      title: "提交举证清单",
      nodeKind: "法定期限",
      dateCertainty: "正式日期",
      startDate: "2026-12-01",
      dueDate: "2026-12-20",
      dueTime: "",
      windowLabel: "",
      status: "进行中",
      reviewStatus: "已核对",
      assignee: "",
      progressPct: 30,
      progressNote: "",
      nextAction: "",
      sourceRef: "",
      clientVisible: true,
      internalDraftStart: "",
      internalReviewDate: "",
      sendClientDate: "",
    },
    {
      id: 2,
      code: "P-101-01",
      matterId: 1,
      matterCode: "P-101",
      clientGroup: "示例客户",
      matterTitle: "示例专利侵权案",
      title: "完成立案",
      nodeKind: "内部任务",
      dateCertainty: "正式日期",
      startDate: "2026-11-01",
      dueDate: "2026-11-10",
      dueTime: "",
      windowLabel: "",
      status: "已完成",
      reviewStatus: "已核对",
      assignee: "",
      progressPct: 100,
      progressNote: "",
      nextAction: "",
      sourceRef: "",
      clientVisible: true,
      internalDraftStart: "",
      internalReviewDate: "",
      sendClientDate: "",
    },
    {
      id: 3,
      code: "P-202-01",
      matterId: 2,
      matterCode: "P-202",
      clientGroup: "其他客户",
      matterTitle: "其他案件",
      title: "无关节点",
      nodeKind: "内部任务",
      dateCertainty: "内部目标",
      startDate: "",
      dueDate: "2026-12-09",
      dueTime: "",
      windowLabel: "",
      status: "进行中",
      reviewStatus: "待核对",
      assignee: "",
      progressPct: 0,
      progressNote: "",
      nextAction: "",
      sourceRef: "",
      clientVisible: false,
      internalDraftStart: "",
      internalReviewDate: "",
      sendClientDate: "",
    },
  ];
  const recentEvents: ProcessEvent[] = [
    {
      id: 10,
      matterId: 1,
      matterCode: "P-101",
      eventDate: "2026-12-05",
      category: "沟通记录",
      title: "与合议庭确认举证期限",
      detail: "",
      importance: "normal",
      source: "manual",
      relatedNodeCode: "",
      localFilePath: "",
      createdAt: "2026-12-05T10:00:00Z",
    },
  ];
  const stagePreview = buildFallbackStageSummaryPreview({
    matterCode: "P-101",
    shortNote: "已完成证据目录初稿。",
    currentStage: "一审举证阶段",
    matter,
    openNodes,
    recentEvents,
  });
  assert.equal(stagePreview.aiUsed, false);
  assert.equal(stagePreview.referencedCount, 2); // 1 open node for P-101 + 1 event for P-101
  assert.equal(stagePreview.suggestedNextStep, "提交举证清单（2026-12-20）");
  assert.equal(stagePreview.stageSummary.includes("已完成证据目录初稿"), true);
  assert.equal(stagePreview.stageSummary.includes("与合议庭确认举证期限"), true);
  assert.equal(stagePreview.stageSummary.includes("提交举证清单"), true);

  // 3. Journal draft preview
  const morningDraft = buildFallbackJournalDraftPreview({
    kind: "morning",
    date: "2026-12-07",
    completedTitles: ["归档立案回执"],
    eventTitles: ["收到传票"],
    pendingTitles: ["提交举证清单"],
    shortNote: "重点推进取证",
  });
  assert.equal(morningDraft.aiUsed, false);
  assert.equal(morningDraft.title, "2026-12-07 晨间计划");
  assert.equal(morningDraft.draftMarkdown.includes("**今日重点关注**："), true);
  assert.deepEqual(morningDraft.highlights, ["完成：归档立案回执", "记录：收到传票"]);
  assert.deepEqual(morningDraft.nextFocus, ["提交举证清单"]);

  const emptyWeekly = buildFallbackJournalDraftPreview({
    kind: "weekly",
    date: "2026-12-07",
    completedTitles: [],
    eventTitles: [],
    pendingTitles: [],
  });
  assert.equal(emptyWeekly.title, "2026-12-07 本周工作汇总");
  assert.equal(emptyWeekly.draftMarkdown.includes("暂无已登记节点或过程记录"), true);

  // 4. Event draft preview
  const eventDraft = buildFallbackEventDraftPreview({
    matterCode: "P-101",
    matterTitle: "示例专利侵权案",
    rawText: "今日收到法院送达的开庭传票，请跟进核实排期。",
    eventDate: "2026-12-07",
    filePaths: ["/tmp/传票.pdf"],
  });
  assert.equal(eventDraft.aiUsed, false);
  assert.equal(eventDraft.category, "送达/官文");
  assert.equal(eventDraft.importance, "key");
  assert.equal(eventDraft.localFilePath, "/tmp/传票.pdf");
  assert.equal(eventDraft.suggestedTodoTitle?.startsWith("跟进："), true);
  assert.equal(eventDraft.suggestedNodeTitle?.startsWith("跟进："), true);
  assert.equal(eventDraft.detail.includes("【所属案件】P-101 示例专利侵权案"), true);
});

test("M0 new AI preview commands achieve full parity across lib.rs, commands.rs, dev_bridge.rs, and src/lib/ipc.ts", () => {
  const libRs = fs.readFileSync(path.join(ROOT, "src-tauri/src/lib.rs"), "utf8");
  const commandsRs = fs.readFileSync(path.join(ROOT, "src-tauri/src/commands.rs"), "utf8");
  const devBridgeRs = fs.readFileSync(path.join(ROOT, "src-tauri/src/bin/dev_bridge.rs"), "utf8");
  const ipcTs = fs.readFileSync(path.join(ROOT, "src/lib/ipc.ts"), "utf8");

  const handlerMatch = libRs.match(/generate_handler!\[([\s\S]*?)\]/);
  assert.ok(handlerMatch, "Could not locate generate_handler![] in lib.rs");
  const handlerBody = handlerMatch[1];

  for (const cmd of [
    "dossier_enrich_evidence_ai",
    "enrich_stage_summary_ai",
    "enrich_journal_draft_ai",
  ]) {
    assert.equal(
      handlerBody.includes(`commands::${cmd}`),
      true,
      `lib.rs generate_handler![] missing commands::${cmd}`
    );
    assert.equal(
      commandsRs.includes(`pub async fn ${cmd}(`),
      true,
      `commands.rs missing pub async fn ${cmd}`
    );
    assert.equal(
      devBridgeRs.includes(`"${cmd}"`),
      true,
      `dev_bridge.rs missing route for ${cmd}`
    );
    assert.equal(
      ipcTs.includes(`"${cmd}"`),
      true,
      `src/lib/ipc.ts missing invoke wrapper for ${cmd}`
    );
  }

  const aiCardSrc = fs.readFileSync(path.join(ROOT, "src/components/AiPreviewFillCard.tsx"), "utf8");
  assert.equal(aiCardSrc.includes("export const AiPreviewFillCard"), true);
  assert.equal(aiCardSrc.includes("<select"), false);
});

// ============================================================================
// Milestones 1–5 — Per-view Motif Wiring & Copy-Audit Assertions
// ============================================================================

test("M1 ScheduleGantt wires continuous wheel zoom, control segments, event pins, companion unscheduled pool, and AI preview", () => {
  const ganttSrc = fs.readFileSync(
    path.join(ROOT, "src/views/schedule/ScheduleGantt.tsx"),
    "utf8"
  );
  assert.equal(ganttSrc.includes("useContinuousWheelZoom("), true);
  assert.equal(/\bonWheel\s*=/.test(ganttSrc), false);
  for (const token of ["初稿", "复核", "发客户", "法定绝限", "◆"]) {
    assert.equal(ganttSrc.includes(token), true, `ScheduleGantt missing ${token}`);
  }
  assert.equal(ganttSrc.includes("shouldAutoCollapseCompanionPool("), true);
  assert.equal(ganttSrc.includes("onContextMenu="), true);
  assert.equal(ganttSrc.includes("onDoubleClick="), true);
  assert.equal(ganttSrc.includes("<AiPreviewFillCard"), true);
});

test("M1 ScheduleBoard wires wheel zoom, QuickTodo companion pool, drag-promote, focus/restore, and AI preview", () => {
  const boardSrc = fs.readFileSync(
    path.join(ROOT, "src/views/schedule/ScheduleBoard.tsx"),
    "utf8"
  );
  assert.equal(boardSrc.includes("useWheelZoom<BoardDensity>("), true);
  assert.equal(boardSrc.includes("shouldAutoCollapseCompanionPool("), true);
  assert.equal(boardSrc.includes("data-kanban-status="), true);
  assert.equal(boardSrc.includes("onContextMenu="), true);
  assert.equal(boardSrc.includes("setFocusedColumnId("), true);
  assert.equal(boardSrc.includes("onDoubleClick={() => setFocusedColumnId(col.id)}"), true);
  assert.equal(boardSrc.includes("<AiPreviewFillCard"), true);
});

test("M2 DossierView and EvidenceDirectoryModal preserve viewDensity/galleryZoom, wheel zoom, drag-to-file + createEvent, AI preview, and drag-reorder", () => {
  const dossierSrc = fs.readFileSync(path.join(ROOT, "src/views/DossierView.tsx"), "utf8");
  assert.equal(
    dossierSrc.includes('useViewMemory<"table" | "card">("dossier.viewDensity"'),
    true
  );
  assert.equal(dossierSrc.includes('useViewMemory<boolean>("dossier.galleryZoom"'), true);
  assert.equal(dossierSrc.includes("useWheelZoom("), true);
  assert.equal(dossierSrc.includes("setQuickLookOpen(true)"), true);
  assert.equal(dossierSrc.includes("onDoubleClick="), true);
  assert.equal(dossierSrc.includes("onContextMenu="), true);
  assert.equal(dossierSrc.includes("handleClearLocalFilters()"), true);
  assert.equal(dossierSrc.includes("shouldAutoCollapseCompanionPool("), true);
  assert.equal(dossierSrc.includes("api.createEvent("), true);

  const evidenceSrc = fs.readFileSync(
    path.join(ROOT, "src/views/dossier/EvidenceDirectoryModal.tsx"),
    "utf8"
  );
  assert.equal(evidenceSrc.includes("api.dossierEnrichEvidenceAi("), true);
  assert.equal(evidenceSrc.includes("<AiPreviewFillCard"), true);
  assert.equal(evidenceSrc.includes("data-evidence-row-index="), true);
});

test("M3 CasesView wires 3-scale zoom, matrix overview, right-click step-back, scoped QuickTodo pool, and stage summary AI preview", () => {
  const casesSrc = fs.readFileSync(path.join(ROOT, "src/views/CasesView.tsx"), "utf8");
  for (const mode of ['"matrix"', '"split"', '"fullPage"', "客户×四轨全景"]) {
    assert.equal(casesSrc.includes(mode), true, `CasesView missing ${mode}`);
  }
  assert.equal(casesSrc.includes('useWheelZoom<"matrix" | "split" | "fullPage">('), true);
  assert.equal(casesSrc.includes("onContextMenu={handleWorkspaceContextMenu}"), true);
  assert.equal(casesSrc.includes("shouldAutoCollapseCompanionPool("), true);
  assert.equal(casesSrc.includes("api.enrichStageSummaryAi("), true);
  assert.equal(casesSrc.includes("<AiPreviewFillCard"), true);
});

test("M4 TodayView and ReportsView wire horizon/detail zoom, Top-3 drag/remove, journal AI draft, and App.tsx global chrome", () => {
  const todaySrc = fs.readFileSync(path.join(ROOT, "src/views/TodayView.tsx"), "utf8");
  for (const token of ['"today"', '"3d"', '"7d"', "useWheelZoom<TodayHorizon>(", "data-top3-slot="]) {
    assert.equal(todaySrc.includes(token), true, `TodayView missing ${token}`);
  }
  assert.equal(todaySrc.includes("onContextMenu="), true);
  assert.equal(todaySrc.includes("api.enrichJournalDraftAi("), true);
  assert.equal(todaySrc.includes("<AiPreviewFillCard"), true);

  const reportsSrc = fs.readFileSync(path.join(ROOT, "src/views/ReportsView.tsx"), "utf8");
  for (const level of ['"summary"', '"standard"', '"detailed"', "useWheelZoom<ReportDetailLevel>("]) {
    assert.equal(reportsSrc.includes(level), true, `ReportsView missing ${level}`);
  }
  assert.equal(reportsSrc.includes("<AiPreviewFillCard"), true);

  const appSrc = fs.readFileSync(path.join(ROOT, "src/App.tsx"), "utf8");
  assert.equal(appSrc.split("记录过程事件").length - 1, 1);
  assert.equal(/<TodayView[\s\S]*?events=\{events\}/.test(appSrc), true);
});

test("M5 copy-audit regression: zero flagged jargon or dramatic terms across UI and Rust product sources", () => {
  const flaggedTerms = [
    "零闪烁",
    "防覆盖原子落盘",
    "二轮联邦检索",
    "指令路由器",
    "物理阻断",
    "早安。全景排期与今日待办已就绪",
    "夜色沉静",
    "作战室",
    "编年史",
    "盖章办结",
    "封存手账",
    "战报",
  ];

  const collectFiles = (dir: string): string[] => {
    const out: string[] = [];
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        out.push(...collectFiles(full));
      } else if (entry.isFile() && /\.(ts|tsx|rs|css|html)$/.test(entry.name)) {
        out.push(full);
      }
    }
    return out;
  };

  const targetFiles = [
    ...collectFiles(path.join(ROOT, "src/views")),
    ...collectFiles(path.join(ROOT, "src/components")),
    path.join(ROOT, "src/App.tsx"),
    path.join(ROOT, "src/lib/briefingStyles.ts"),
    path.join(ROOT, "src-tauri/src/pocket.rs"),
    path.join(ROOT, "src-tauri/src/reports.rs"),
    path.join(ROOT, "src-tauri/src/bin/dev_bridge.rs"),
  ];

  const hits: string[] = [];
  for (const file of targetFiles) {
    const content = fs.readFileSync(file, "utf8");
    for (const term of flaggedTerms) {
      if (content.includes(term)) {
        hits.push(`${path.relative(ROOT, file)}: ${term}`);
      }
    }
  }
  assert.deepEqual(hits, [], `Copy-audit flagged terms found:\n${hits.join("\n")}`);
});
