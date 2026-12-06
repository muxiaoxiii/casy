import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import type { NodeItem } from "../src/lib/types.ts";
import {
  buildNodeInspectorSnapshot,
  canInlineEditDueDate,
  computeStarterMilestonesPreview,
  formatBoardOverflowLabel,
  isDependencyViolated,
  isJournalNoteDirty,
  isNodeDateProtected,
  isNodeInspectorDirty,
  resolveJournalNoteState,
  resolveTaskCreateInitialState,
  sliceBoardColumnCards,
  sortCalendarAgendaNodes,
} from "../src/views/schedule/scheduleHelpers.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

function makeNode(overrides: Partial<NodeItem> = {}): NodeItem {
  return {
    id: 1,
    matterId: 1,
    matterCode: "P-101",
    clientGroup: "示例客户",
    matterTitle: "专利侵权案",
    nodeCode: "P-101-01",
    title: "测试节点",
    nodeKind: "内部任务",
    dateCertainty: "内部目标",
    startDate: "2026-12-01",
    dueDate: "2026-12-10",
    dueTime: "",
    windowLabel: "",
    status: "进行中",
    reviewStatus: "✅ 已核对",
    assignee: "主办",
    progressPct: 30,
    progressNote: "",
    nextAction: "",
    sourceRef: "",
    sortOrder: 1,
    parentId: null,
    wbsLevel: "独立节点",
    clientVisible: true,
    internalDraftStart: "",
    internalReviewDate: "",
    sendClientDate: "",
    updatedAt: "2026-12-06T00:00:00Z",
    daysRemaining: 4,
    isOverdue: false,
    needsReview: false,
    ...overrides,
  };
}

test("resolveTaskCreateInitialState seeds title when QuickTodo promotes with mode='single'", () => {
  const promoted = resolveTaskCreateInitialState(
    { mode: "single", initialText: "  提交补充证据目录  ", status: "进行中" },
    [{ matterCode: "P-101" }, { matterCode: "L-202" }]
  );
  assert.equal(promoted.mode, "single");
  assert.equal(promoted.title, "提交补充证据目录");
  assert.equal(promoted.rawText, "");
  assert.deepEqual(promoted.selectedMatters, ["P-101"]);
  assert.equal(promoted.dateCertainty, "客户约定");

  const extracted = resolveTaskCreateInitialState(
    { initialText: "I. 整理对比文件\nII. 起草无效理由", matterCodes: ["L-202"], dueDate: "2026-12-20" },
    [{ matterCode: "P-101" }]
  );
  assert.equal(extracted.mode, "extract");
  assert.equal(extracted.title, "");
  assert.equal(extracted.rawText, "I. 整理对比文件\nII. 起草无效理由");
  assert.deepEqual(extracted.selectedMatters, ["L-202"]);
  assert.equal(extracted.dateCertainty, "正式日期");
});

test("isDependencyViolated guards empty/missing dates and flags only genuine inverted due dates", () => {
  assert.equal(isDependencyViolated("", "2026-12-10"), false);
  assert.equal(isDependencyViolated("2026-12-10", ""), false);
  assert.equal(isDependencyViolated("   ", "2026-12-10"), false);
  assert.equal(isDependencyViolated(null, "2026-12-10"), false);
  assert.equal(isDependencyViolated("2026-12-10", undefined), false);
  assert.equal(isDependencyViolated("", ""), false);

  assert.equal(isDependencyViolated("2026-12-10", "2026-12-10"), false);
  assert.equal(isDependencyViolated("2026-12-08", "2026-12-10"), false);
  assert.equal(isDependencyViolated("2026-12-15", "2026-12-10"), true);
});

test("sortCalendarAgendaNodes filters open <=14d scheduled items and sorts ascending by dueDate", () => {
  const input: NodeItem[] = [
    makeNode({ id: 1, nodeCode: "N-LATE", dueDate: "2026-12-18", daysRemaining: 12, sortOrder: 1 }),
    makeNode({ id: 2, nodeCode: "N-DONE", status: "已完成", dueDate: "2026-12-07", daysRemaining: 1 }),
    makeNode({ id: 3, nodeCode: "N-WAIT", status: "待通知", dateCertainty: "待通知", dueDate: "2026-12-07", daysRemaining: 1 }),
    makeNode({ id: 4, nodeCode: "N-FAR", dueDate: "2027-01-15", daysRemaining: 40 }),
    makeNode({ id: 5, nodeCode: "N-SOON", dueDate: "2026-12-08", daysRemaining: 2, sortOrder: 2 }),
    makeNode({ id: 6, nodeCode: "N-SAME-B", dueDate: "2026-12-08", daysRemaining: 2, sortOrder: 5 }),
    makeNode({ id: 7, nodeCode: "N-NODATE", dueDate: "", daysRemaining: null }),
  ];

  const sorted = sortCalendarAgendaNodes(input);
  assert.deepEqual(
    sorted.map((n) => n.nodeCode),
    ["N-SOON", "N-SAME-B", "N-LATE"]
  );
});

test("isNodeDateProtected and canInlineEditDueDate enforce statutory lock confirmation", () => {
  const statutory = { nodeKind: "法定期限", dateCertainty: "内部目标" };
  const hearing = { nodeKind: "开庭/口审", dateCertainty: "预计窗口" };
  const official = { nodeKind: "内部任务", dateCertainty: "正式日期" };
  const internal = { nodeKind: "内部任务", dateCertainty: "内部目标" };

  assert.equal(isNodeDateProtected(statutory), true);
  assert.equal(isNodeDateProtected(hearing), true);
  assert.equal(isNodeDateProtected(official), true);
  assert.equal(isNodeDateProtected(internal), false);

  assert.equal(canInlineEditDueDate(statutory, false), false);
  assert.equal(canInlineEditDueDate(statutory, true), true);
  assert.equal(canInlineEditDueDate(official, false), false);
  assert.equal(canInlineEditDueDate(official, true), true);
  assert.equal(canInlineEditDueDate(internal, false), true);
});

test("Journal note helpers reset cleanly on null note and track dirty state", () => {
  const empty = resolveJournalNoteState(null, "从容");
  assert.deepEqual(empty, { text: "", mood: "从容" });
  assert.equal(isJournalNoteDirty(empty, { text: "", mood: "从容" }), false);
  assert.equal(isJournalNoteDirty({ text: "上午核对证据", mood: "从容" }, empty), true);
  assert.equal(isJournalNoteDirty({ text: "", mood: "高压冲刺" }, empty), true);

  const loaded = resolveJournalNoteState({ noteText: "今日完成答辩状初稿", mood: "稳步推进" }, "从容");
  assert.deepEqual(loaded, { text: "今日完成答辩状初稿", mood: "稳步推进" });
});

test("computeStarterMilestonesPreview mirrors track starter deadlines accurately", () => {
  const disabled = computeStarterMilestonesPreview(
    {
      procedureTrack: "civil_litigation",
      subTrack: "patent_infringement",
      ourRole: "被告",
      hasForeignNoDomicile: false,
      anchorDate: "2026-12-01",
      forum: "北京知产法院",
      createStarterNodes: false,
    },
    "2026-12-06"
  );
  assert.equal(disabled.length, 0);

  const civilDefDomestic = computeStarterMilestonesPreview(
    {
      procedureTrack: "civil_litigation",
      subTrack: "patent_infringement",
      ourRole: "被告",
      hasForeignNoDomicile: false,
      anchorDate: "2026-12-01",
      forum: "北京知产法院",
      createStarterNodes: true,
    },
    "2026-12-06"
  );
  assert.equal(civilDefDomestic[0].estimatedDate, "2026-12-16");
  assert.equal(civilDefDomestic[0].nodeKind, "法定期限");

  const civilDefForeign = computeStarterMilestonesPreview(
    {
      procedureTrack: "civil_litigation",
      subTrack: "patent_infringement",
      ourRole: "被告",
      hasForeignNoDomicile: true,
      anchorDate: "2026-12-01",
      forum: "北京知产法院",
      createStarterNodes: true,
    },
    "2026-12-06"
  );
  assert.equal(civilDefForeign[0].estimatedDate, "2026-12-31");

  const invalid = computeStarterMilestonesPreview(
    {
      procedureTrack: "patent_invalidation",
      subTrack: "patent_invalidation",
      ourRole: "专利权人",
      hasForeignNoDomicile: false,
      anchorDate: "2026-11-16",
      forum: "国知局",
      createStarterNodes: true,
    },
    "2026-12-06"
  );
  assert.equal(invalid.length, 2);
  assert.equal(invalid[0].estimatedDate, "2026-12-16");
  assert.equal(invalid[1].status, "待通知");
});

test("NodeInspector dirty snapshot and ScheduleBoard column truncation helpers work accurately", () => {
  const node = makeNode({ title: "初版标题", progressPct: 20 });
  const base = buildNodeInspectorSnapshot(node);
  assert.equal(isNodeInspectorDirty(base, base), false);
  assert.equal(isNodeInspectorDirty({ ...base, title: "修改后标题" }, base), true);
  assert.equal(isNodeInspectorDirty({ ...base, clientVisible: false }, base), true);

  const doneItems = Array.from({ length: 32 }, (_, i) => i + 1);
  const slicedDone = sliceBoardColumnCards(doneItems, "done");
  assert.equal(slicedDone.visible.length, 25);
  assert.equal(slicedDone.total, 32);
  assert.equal(slicedDone.truncated, true);
  assert.equal(formatBoardOverflowLabel(slicedDone.total, slicedDone.limit), "仅展示前 25 项，共 32 项");
});

test("Module 3 components satisfy optimistic error safety, IME/lock guards, and interaction contracts", () => {
  const taskModal = fs.readFileSync(path.join(ROOT, "src/components/TaskCreateModal.tsx"), "utf8");
  const board = fs.readFileSync(path.join(ROOT, "src/views/schedule/ScheduleBoard.tsx"), "utf8");
  const gantt = fs.readFileSync(path.join(ROOT, "src/views/schedule/ScheduleGantt.tsx"), "utf8");
  const calendar = fs.readFileSync(path.join(ROOT, "src/views/schedule/ScheduleCalendar.tsx"), "utf8");
  const ledger = fs.readFileSync(path.join(ROOT, "src/views/schedule/ScheduleLedger.tsx"), "utf8");
  const inspector = fs.readFileSync(path.join(ROOT, "src/components/NodeInspectorDrawer.tsx"), "utf8");

  assert.equal(taskModal.includes("resolveTaskCreateInitialState"), true);
  assert.equal(taskModal.includes("isImeComposing"), true);

  // No fire-and-forget void onUpdateNodeOptimistic before onTriggerSeal
  for (const [name, src] of [
    ["ScheduleBoard", board],
    ["ScheduleGantt", gantt],
    ["ScheduleCalendar", calendar],
  ] as const) {
    assert.equal(
      src.includes("await onUpdateNodeOptimistic("),
      true,
      `${name} must await onUpdateNodeOptimistic inside try/catch`
    );
    assert.equal(
      src.includes("void onUpdateNodeOptimistic("),
      false,
      `${name} should await onUpdateNodeOptimistic inside try/catch rather than void`
    );
  }

  assert.equal(board.includes("formatBoardOverflowLabel"), true);
  assert.equal(board.includes('dateCertainty: "内部目标"'), true);

  assert.equal(gantt.includes("isDependencyViolated("), true);
  assert.equal(gantt.includes("<title>"), true);
  assert.equal(gantt.includes("}, [nodes]);"), true);

  assert.equal(calendar.includes("sortCalendarAgendaNodes(nodes)"), true);
  assert.equal(calendar.includes("setSelectedCalDate(cell.ymd!)"), true);

  assert.equal(ledger.includes('scrollIntoView({ block: "nearest" })'), true);
  assert.equal(ledger.includes("isImeComposing"), true);
  assert.equal(ledger.includes("canInlineEditDueDate"), true);

  assert.equal(inspector.includes("isNodeInspectorDirty"), true);
  assert.equal(inspector.includes("pendingDiscardAction"), true);
});

test("Gate 2 regressions: NodeInspectorDrawer dependency refresh, openLocalPath catch, dossier jump close, TodayView pin sync, CasesView dirty guard", () => {
  const inspector = fs.readFileSync(path.join(ROOT, "src/components/NodeInspectorDrawer.tsx"), "utf8");
  const todayView = fs.readFileSync(path.join(ROOT, "src/views/TodayView.tsx"), "utf8");
  const casesView = fs.readFileSync(path.join(ROOT, "src/views/CasesView.tsx"), "utf8");

  // 1. NodeInspectorDrawer calls onSaved() after both nodeDepRemove and nodeDepAdd
  const depRemoveMatch = inspector.match(/api\.nodeDepRemove\([\s\S]{0,300}/);
  assert.ok(depRemoveMatch, "Expected api.nodeDepRemove block");
  assert.equal(
    depRemoveMatch[0].includes("setNodeDeps(fresh);") && depRemoveMatch[0].includes("onSaved();"),
    true,
    "nodeDepRemove must call onSaved() after setNodeDeps(fresh) so ScheduleGantt refreshes"
  );

  const depAddMatch = inspector.match(/api\.nodeDepAdd\([\s\S]{0,300}/);
  assert.ok(depAddMatch, "Expected api.nodeDepAdd block");
  assert.equal(
    depAddMatch[0].includes("setNodeDeps(fresh);") && depAddMatch[0].includes("onSaved();"),
    true,
    "nodeDepAdd must call onSaved() after setNodeDeps(fresh) so ScheduleGantt refreshes"
  );

  // 2. NodeInspectorDrawer guards openLocalPath with .catch and routes onJumpToDossier through dirty guard + onClose
  assert.equal(inspector.includes("handleOpenLocalPath"), true);
  const rawOpenCalls = [...inspector.matchAll(/api\.openLocalPath\([^)]+\)/g)].length;
  assert.equal(rawOpenCalls, 1, "All openLocalPath invocations should go through guarded handleOpenLocalPath");
  assert.equal(inspector.includes(".openLocalPath(fullPath, false).catch("), true);

  const jumpMatch = inspector.match(/onJumpToDossier\([\s\S]{0,260}/);
  assert.ok(jumpMatch, "Expected onJumpToDossier handler");
  assert.equal(inspector.includes("requestGuardAction(\"跳转到案卷库\""), true);
  assert.equal(jumpMatch[0].includes("onClose()"), true);

  // 3. TodayView calls onMutated() in handleTogglePin and handleAutoRecommendTop3
  const togglePinBlock = todayView.match(/const handleTogglePin = async[\s\S]{0,900}/);
  assert.ok(togglePinBlock, "Expected handleTogglePin");
  assert.equal(
    togglePinBlock[0].includes("onMutated()"),
    true,
    "TodayView.handleTogglePin must call onMutated() to sync App rhythm state"
  );

  const autoTop3Block = todayView.match(/const handleAutoRecommendTop3 = async[\s\S]{0,700}/);
  assert.ok(autoTop3Block, "Expected handleAutoRecommendTop3");
  assert.equal(
    autoTop3Block[0].includes("onMutated()"),
    true,
    "TodayView.handleAutoRecommendTop3 must call onMutated() to sync App rhythm state"
  );

  // 4. CasesView guards dirty drafts against background matters refresh
  const loadEffect = casesView.match(/loadedMatterCodeRef\.current !== selectedCode[\s\S]{0,300}\[selectedCode, matters\]/);
  assert.ok(loadEffect, "Expected [selectedCode, matters] effect with loadedMatterCodeRef guard");
  assert.equal(
    loadEffect[0].includes("!hasUnsavedRef.current"),
    true,
    "CasesView must check !hasUnsavedRef.current before reloading detail on matters refresh"
  );
});
