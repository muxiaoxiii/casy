import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { BRIEFING_STYLES, resolveBriefingStyle } from "../src/lib/briefingStyles.ts";
import { findSameClientActiveMatters, findSiblingMatters } from "../src/lib/nodeSemantics.ts";
import { groupParallelBriefItems, groupParallelNodes } from "../src/lib/parallelNodes.ts";
import type { Matter, NodeItem, PersonalBriefItem, PersonalBriefPayload } from "../src/lib/types.ts";
import {
  patchKeepsakeFocusItem,
  resolveKeepsakeFocusItem,
  sanitizeAllKeepsakeNotes,
  sanitizeHumanLegalNote,
} from "../src/views/reports/reportHelpers.ts";

function makeMatter(overrides: Partial<Matter> & { matterCode: string }): Matter {
  return {
    id: 1,
    clientGroup: "晨星材料",
    caseType: "民事诉讼",
    title: "5号专利侵权 vs 乙方公司",
    docketNo: "",
    patentNo: "",
    forum: "",
    parties: "",
    healthStatus: "🟢 正常推进",
    stageSummary: "",
    archived: false,
    sortOrder: 0,
    createdAt: "2026-12-01",
    updatedAt: "2026-12-01",
    openNodeCount: 2,
    urgentCount: 1,
    needsReviewCount: 0,
    overdueCount: 0,
    isQuietWaiting: false,
    waitingOfficialCount: 0,
    ...overrides,
  };
}

function makeNode(overrides: Partial<NodeItem> & { nodeCode: string; matterCode: string }): NodeItem {
  return {
    id: 1,
    matterId: 1,
    parentId: null,
    wbsLevel: "L2",
    title: "元素检测方法技术咨询",
    nodeKind: "待客户决策",
    dateCertainty: "内部目标",
    dueDate: "2026-12-08",
    dueTime: "",
    windowLabel: "",
    sourceRef: "",
    priority: "高",
    status: "待客户确认",
    nextAction: "征询专家确认测试方案",
    internalDraftStart: "",
    internalReviewDate: "",
    sendClientDate: "",
    finalSubmitNote: "",
    needsReview: false,
    reviewStatus: "",
    progressPct: 0,
    progressNote: "",
    clientVisible: true,
    clientGroup: "晨星材料",
    matterTitle: "5号专利侵权 vs 乙方公司",
    daysRemaining: 1,
    isOverdue: false,
    childCount: 0,
    childDoneCount: 0,
    ...overrides,
  };
}

test("findSiblingMatters and findSameClientActiveMatters handle numeric & prefix-free codes", () => {
  const m404 = makeMatter({ matterCode: "404", title: "5号专利侵权 vs 乙方公司" });
  const m405 = makeMatter({ id: 2, matterCode: "405", title: "6号专利侵权 vs 乙方公司" });
  const mP404 = makeMatter({ id: 3, matterCode: "P-404", clientGroup: "甲科技", caseType: "行政诉讼", title: "专利行政一案" });
  const mP405 = makeMatter({ id: 4, matterCode: "P-405", clientGroup: "甲科技", caseType: "行政诉讼", title: "专利行政二案" });
  const mAdminOther = makeMatter({
    id: 5,
    matterCode: "C-101",
    clientGroup: "晨星材料",
    caseType: "管辖权异议",
    title: "其他程序纠纷",
  });
  const mArchived = makeMatter({ id: 6, matterCode: "406", archived: true, title: "已归档案件" });
  const all = [m404, m405, mP404, mP405, mAdminOther, mArchived];

  const siblings404 = findSiblingMatters(m404, all);
  assert.deepEqual(siblings404.map((m) => m.matterCode), ["405"]);

  const siblingsP404 = findSiblingMatters(mP404, all);
  assert.deepEqual(siblingsP404.map((m) => m.matterCode), ["P-405"]);

  const sameClient = findSameClientActiveMatters(m404, all, new Set(["405"]));
  assert.deepEqual(sameClient.map((m) => m.matterCode), ["C-101"]);
});

test("groupParallelNodes & groupParallelBriefItems merge sibling cases without folding same-matter nodes", () => {
  const m404 = makeMatter({ matterCode: "404", title: "5号专利侵权 vs 乙方公司" });
  const m405 = makeMatter({ id: 2, matterCode: "405", title: "6号专利侵权 vs 乙方公司" });
  const map = new Map<string, Matter>([
    ["404", m404],
    ["405", m405],
  ]);

  const nodes: NodeItem[] = [
    makeNode({ nodeCode: "404-01", matterCode: "404", matterTitle: m404.title }),
    makeNode({ nodeCode: "405-01", matterCode: "405", matterTitle: m405.title }),
    makeNode({
      nodeCode: "404-02",
      matterCode: "404",
      matterTitle: m404.title,
      nextAction: "同案第二个同标题节点应单独保留",
    }),
  ];

  const grouped = groupParallelNodes(nodes, map);
  assert.equal(grouped.length, 2);
  assert.equal(grouped[0].isMerged, true);
  assert.deepEqual(grouped[0].matterCodes, ["404", "405"]);
  assert.match(grouped[0].mergedCaseLabel, /5号 \/ 6号/);
  assert.match(grouped[0].mergedCaseLabel, /2案/);
  assert.equal(grouped[1].isMerged, false);

  const items: PersonalBriefItem[] = [
    {
      code: "404-01",
      matterCode: "404",
      clientGroup: "晨星材料",
      matterTitle: "晨星 · 5号专利侵权 vs 乙方",
      title: "元素检测方法技术咨询",
      status: "待客户确认",
      nodeKind: "待客户决策",
      dateCertainty: "内部目标",
      dueDate: "2026-12-08",
      windowLabel: "",
      nextAction: "短备注",
      daysRemaining: 1,
    },
    {
      code: "405-01",
      matterCode: "405",
      clientGroup: "晨星材料",
      matterTitle: "晨星 · 6号专利侵权 vs 乙方",
      title: "元素检测方法技术咨询",
      status: "待客户确认",
      nodeKind: "待客户决策",
      dateCertainty: "内部目标",
      dueDate: "2026-12-08",
      windowLabel: "",
      nextAction: "请专家于 12/8 前答复取样与制样比对方案",
      daysRemaining: 1,
    },
  ];
  const mergedBrief = groupParallelBriefItems(items);
  assert.equal(mergedBrief.length, 1);
  assert.equal(mergedBrief[0].matterCode, "404 / 405");
  assert.match(mergedBrief[0].mergedCaseDisplay ?? "", /5号 \/ 6号/);
  assert.equal(mergedBrief[0].nextAction, "请专家于 12/8 前答复取样与制样比对方案");
});

test("sanitizeHumanLegalNote & sanitizeAllKeepsakeNotes strip machine dumps while keeping legal meaning", () => {
  const rawDump =
    "文件：（2026）京0491民初1000号_管辖权异议申请书_20261207_2026-12-07.pdf（4.4MB, SHA256 3ca8e9921a709d, docDate 2026-12-07, official），现存放 00_待归案收件箱/01 官方文书（storageMode=reference, mynaSyncStatus=local_only），建议归入 C-101 卷宗夹；案件阶段为「管辖异议已提出/待法院审查作出裁定」。存疑待人工核实（Maiia 邮件库无记录、Myna OCR 令牌失效，无法交叉核验）。排期处理：经 deadline_calc 复核：12/07 起算 15 日至 12/22（无顺延）。";

  const clean = sanitizeHumanLegalNote(rawDump);
  assert.ok(!clean.includes("SHA256"), "should strip SHA256");
  assert.ok(!clean.includes("storageMode="), "should strip storageMode");
  assert.ok(!clean.includes("mynaSyncStatus="), "should strip mynaSyncStatus");
  assert.ok(!clean.includes("00_待归案收件箱"), "should strip inbox path");
  assert.ok(!clean.includes("Maiia"), "should strip Maiia token noise");
  assert.ok(!clean.includes("Myna OCR"), "should strip Myna OCR noise");
  assert.ok(!clean.includes("deadline_calc"), "should strip deadline_calc tool name");
  assert.ok(!clean.includes("_20261207_2026-12-07"), "should dedupe filename date");
  assert.ok(clean.includes("_2026-12-07.pdf"), "should retain single canonical date");
  assert.ok(clean.includes("建议归入 C-101 卷宗夹"), "should preserve filing guidance");
  assert.ok(clean.includes("期限复核："), "should use human label");

  const payload: PersonalBriefPayload = {
    kind: "evening",
    date: "2026-12-07",
    weekStart: "2026-12-07",
    weekEnd: "2026-12-13",
    headline: "晚间办案总结 · 2026-12-07",
    subtitle: "EVENING REVIEW",
    stats: [],
    journalNote: "工作记录 (storageMode=reference)",
    mood: "从容",
    achievements: [],
    sections: [
      {
        key: "events_today",
        title: "今日沟通动态",
        subtitle: "LOGS",
        items: [
          {
            code: "EV-1",
            matterCode: "C-101",
            clientGroup: "甲公司",
            matterTitle: "网络侵权纠纷",
            title: "[卷宗归档] 入库《管辖权异议申请书》",
            status: "已记录",
            nodeKind: "工作动态",
            dateCertainty: "实际日期",
            dueDate: "2026-12-07",
            windowLabel: "",
            nextAction: rawDump,
            daysRemaining: 0,
          },
        ],
      },
    ],
    todosOpen: [],
    todosDoneToday: [],
    tomorrowPreview: [],
    completedToday: [],
    reflectionQuote: "",
    markdown: "",
  };
  const sanitized = sanitizeAllKeepsakeNotes(payload);
  assert.equal(sanitized.journalNote, "工作记录");
  assert.ok(!sanitized.sections[0].items[0].nextAction.includes("SHA256"));
});

test("BRIEFING_STYLES has 12 distinct Signature Editions, legacy resolution, and zero cliché copy", () => {
  assert.equal(BRIEFING_STYLES.length, 12);
  const gazette = resolveBriefingStyle("gazette");
  assert.equal(gazette.kickerByKind?.evening, "CASY DISPATCH · 法务晚刊");
  assert.equal(gazette.kickerByKind?.morning, "CASY DISPATCH · 法务晨报");
  assert.equal(resolveBriefingStyle("herbarium").id, "botanical");
  assert.equal(resolveBriefingStyle("executive").id, "partner-brief");
  assert.equal(resolveBriefingStyle("wax-sealed-parchment").id, "scroll");
  assert.equal(resolveBriefingStyle("nonexistent-theme").id, "gazette");

  const combinedMeta = JSON.stringify(BRIEFING_STYLES);
  assert.ok(!combinedMeta.includes("平凡日常，也有值得登上头版的魔法"));
  assert.ok(!combinedMeta.includes("不必每一天都开花"));
});

test("resolveKeepsakeFocusItem and patchKeepsakeFocusItem edit Section 01 and sync matching items", () => {
  const payload: PersonalBriefPayload = {
    kind: "evening",
    date: "2026-12-07",
    weekStart: "2026-12-07",
    weekEnd: "2026-12-13",
    headline: "晚间总结",
    subtitle: "EVENING",
    stats: [],
    journalNote: "",
    mood: "从容",
    achievements: [],
    sections: [
      {
        key: "tomorrow_todos",
        title: "明日及近 3 日待办预告",
        subtitle: "TOMORROW AGENDA",
        items: [
          {
            code: "404-01",
            matterCode: "404",
            clientGroup: "晨星材料",
            matterTitle: "5号专利侵权",
            title: "技术专家咨询",
            status: "待客户确认",
            nodeKind: "待客户决策",
            dateCertainty: "内部目标",
            dueDate: "2026-12-08",
            windowLabel: "",
            nextAction: "原始技术备注",
            daysRemaining: 1,
          },
        ],
      },
    ],
    todosOpen: [],
    todosDoneToday: [],
    tomorrowPreview: [
      {
        code: "404-01",
        matterCode: "404",
        clientGroup: "晨星材料",
        matterTitle: "5号专利侵权",
        title: "技术专家咨询",
        status: "待客户确认",
        nodeKind: "待客户决策",
        dateCertainty: "内部目标",
        dueDate: "2026-12-08",
        windowLabel: "",
        nextAction: "原始技术备注",
        daysRemaining: 1,
      },
    ],
    completedToday: [],
    reflectionQuote: "",
    markdown: "",
  };

  const resolved = resolveKeepsakeFocusItem(payload);
  assert.ok(resolved);
  assert.equal(resolved.item.code, "404-01");

  const patched = patchKeepsakeFocusItem(payload, { nextAction: "精简后的律师审定备注" });
  assert.equal(patched.sections[0].items[0].nextAction, "精简后的律师审定备注");
  assert.equal(patched.tomorrowPreview[0].nextAction, "精简后的律师审定备注");
});

test("in-app auto-updater commands and UI controls are wired across App, Sidebar, and SettingsModal", () => {
  const root = path.resolve(import.meta.dirname, "..");
  const appSrc = fs.readFileSync(path.join(root, "src/App.tsx"), "utf8");
  const sidebarSrc = fs.readFileSync(path.join(root, "src/components/Sidebar.tsx"), "utf8");
  const settingsSrc = fs.readFileSync(path.join(root, "src/components/SettingsModal.tsx"), "utf8");
  const ipcSrc = fs.readFileSync(path.join(root, "src/lib/ipc.ts"), "utf8");

  for (const cmd of [
    "app_get_update_config",
    "app_save_update_config",
    "app_check_update",
    "app_install_update",
  ]) {
    assert.ok(ipcSrc.includes(cmd), `ipc.ts should invoke ${cmd}`);
  }
  assert.ok(appSrc.includes("app:update-progress"), "App.tsx should subscribe to update progress");
  assert.ok(appSrc.includes("appInstallUpdate"), "App.tsx should trigger appInstallUpdate");
  assert.ok(sidebarSrc.includes("发现新版本"), "Sidebar.tsx should render update banner badge");
  assert.ok(settingsSrc.includes("版本与自动更新"), "SettingsModal.tsx should expose update tab");
  assert.ok(settingsSrc.includes("appCheckUpdate"), "SettingsModal.tsx should allow manual check");
});
