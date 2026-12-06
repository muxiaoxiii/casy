import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  validatePositiveCustomAmount,
  wrapPopoverIndex,
} from "../src/components/agent/copilotHelpers.ts";
import type { PersonalBriefPayload } from "../src/lib/types.ts";
import {
  getOverflowItemCount,
  serializeKeepsakeMarkdown,
  splitVisibleBriefSections,
} from "../src/views/reports/reportHelpers.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

function makeSampleBrief(overrides: Partial<PersonalBriefPayload> = {}): PersonalBriefPayload {
  return {
    kind: "morning",
    date: "2026-12-07",
    weekStart: "2026-12-07",
    weekEnd: "2026-12-13",
    headline: "今日聚焦晨报（已编辑）",
    subtitle: "Morning Brief",
    stats: [
      { label: "硬截点", value: "2", note: "14日内" },
      { label: "在途待办", value: "5", note: "含随手待办" },
    ],
    journalNote: "先完成答辩意见定稿。",
    mood: "从容",
    achievements: [],
    sections: [
      {
        key: "hard",
        title: "硬期限与开庭",
        subtitle: "HARD DEADLINES",
        items: [
          {
            code: "P-101-01",
            matterCode: "P-101",
            clientGroup: "示例客户",
            matterTitle: "专利侵权案",
            title: "提交证据交换清单",
            status: "进行中",
            nodeKind: "法定期限",
            dateCertainty: "正式日期",
            dueDate: "2026-12-10",
            windowLabel: "",
            nextAction: "复核原件目录",
            daysRemaining: 3,
          },
        ],
      },
      {
        key: "near",
        title: "近7日重点推进",
        subtitle: "NEAR TERM",
        items: [],
      },
    ],
    todosOpen: [
      {
        id: 1,
        title: "电话确认公证书快递",
        matterCode: "P-101",
        clientGroup: "示例客户",
        dueDate: "2026-12-07",
        done: false,
        completedAt: "",
      },
    ],
    todosDoneToday: [
      {
        id: 2,
        title: "归档立案回执",
        matterCode: "P-101",
        clientGroup: "示例客户",
        dueDate: "2026-12-07",
        done: true,
        completedAt: "2026-12-07T09:00:00Z",
      },
    ],
    tomorrowPreview: [],
    completedToday: [],
    reflectionQuote: "稳扎稳打，步步留痕。",
    markdown: "# 原始旧版 Markdown（不应直接返回）",
    ...overrides,
  };
}

test("serializeKeepsakeMarkdown synthesizes live edited sections, hidden blocks, custom blocks, and polished note", () => {
  const payload = makeSampleBrief();
  const md = serializeKeepsakeMarkdown(payload, {
    hiddenBlocks: ["stats", "section:near", "custom:hidden-note"],
    customBlocks: [
      { id: "vis-note", title: "保密与对外口径声明", body: "仅限内部项目组审阅。" },
      { id: "hidden-note", title: "隐藏板块", body: "不应出现。" },
    ],
    polishedNarrative: "今日节奏聚焦两大核心节点，优先确保证据目录与客户确认。",
  });

  assert.equal(md.includes("原始旧版 Markdown"), false);
  assert.equal(md.includes("# 今日聚焦晨报（已编辑）"), true);
  assert.equal(md.includes("## 核心指标"), false);
  assert.equal(md.includes("## 案头手记与润色"), true);
  assert.equal(md.includes("先完成答辩意见定稿。"), true);
  assert.equal(md.includes("### AI 润色手记"), true);
  assert.equal(md.includes("- [x] 归档立案回执 (示例客户)"), true);
  assert.equal(md.includes("- [ ] 电话确认公证书快递 (示例客户) · 2026-12-07"), true);
  assert.equal(md.includes("## 硬期限与开庭"), true);
  assert.equal(md.includes("## 近7日重点推进"), false);
  assert.equal(md.includes("## 保密与对外口径声明"), true);
  assert.equal(md.includes("隐藏板块"), false);
  assert.equal(md.includes("> 稳扎稳打，步步留痕。"), true);
});

test("serializeKeepsakeMarkdown formats weekly date range", () => {
  const payload = makeSampleBrief({ kind: "weekly", weekStart: "2026-12-07", weekEnd: "2026-12-13" });
  const md = serializeKeepsakeMarkdown(payload);
  assert.equal(md.includes("2026-12-07 ~ 2026-12-13"), true);
});

test("splitVisibleBriefSections and getOverflowItemCount work accurately across 0/1/2/3+ sections", () => {
  const s1 = { key: "a", title: "A", subtitle: "", items: [] };
  const s2 = { key: "b", title: "B", subtitle: "", items: [] };
  const s3 = { key: "c", title: "C", subtitle: "", items: [] };

  assert.deepEqual(splitVisibleBriefSections([]), {
    leftSection: undefined,
    rightSection: undefined,
    extraSections: [],
  });
  assert.deepEqual(splitVisibleBriefSections([s1]), {
    leftSection: s1,
    rightSection: undefined,
    extraSections: [],
  });
  assert.deepEqual(splitVisibleBriefSections([s1, s2, s3]), {
    leftSection: s1,
    rightSection: s2,
    extraSections: [s3],
  });

  assert.equal(getOverflowItemCount(10, 10), 0);
  assert.equal(getOverflowItemCount(14, 10), 4);
  assert.equal(getOverflowItemCount(9, 8), 1);
  assert.equal(getOverflowItemCount(3, 8), 0);
});

test("wrapPopoverIndex wraps forward and backward safely", () => {
  assert.equal(wrapPopoverIndex(0, 1, 5), 1);
  assert.equal(wrapPopoverIndex(4, 1, 5), 0);
  assert.equal(wrapPopoverIndex(0, -1, 5), 4);
  assert.equal(wrapPopoverIndex(2, -1, 5), 1);
  assert.equal(wrapPopoverIndex(0, 1, 0), 0);
});

test("validatePositiveCustomAmount rejects <= 0 or non-numeric values and accepts empty or positive numbers", () => {
  assert.deepEqual(validatePositiveCustomAmount(""), { valid: true, value: undefined });
  assert.deepEqual(validatePositiveCustomAmount("   "), { valid: true, value: undefined });
  assert.deepEqual(validatePositiveCustomAmount("15"), { valid: true, value: 15 });
  assert.equal(validatePositiveCustomAmount("0").valid, false);
  assert.equal(validatePositiveCustomAmount("-3").valid, false);
  assert.equal(validatePositiveCustomAmount("abc").valid, false);
});

test("M4 craft & integration invariants hold across AgentDrawer, Reports, Settings, and DadaDuck", () => {
  const agentDrawer = fs.readFileSync(path.join(ROOT, "src/components/AgentDrawer.tsx"), "utf8");
  assert.equal(agentDrawer.includes("api.aiGetConfigStatus()"), true);
  assert.equal(agentDrawer.includes("api.agentRenameSession("), true);
  assert.equal(agentDrawer.includes('api.agentManageQueue(id, "list")'), true);
  assert.equal(agentDrawer.includes("wrapPopoverIndex("), true);
  assert.equal(agentDrawer.includes("isImeComposing(e)"), true);
  assert.equal(agentDrawer.includes("复制回复"), true);

  const approvalCard = fs.readFileSync(path.join(ROOT, "src/components/agent/ApprovalDiffCard.tsx"), "utf8");
  assert.equal(approvalCard.includes("pepin_done_nodes"), true);
  assert.equal(approvalCard.includes("pepin_delete_nodes"), true);
  assert.equal(approvalCard.includes("feishu_sync"), true);

  const reportsView = fs.readFileSync(path.join(ROOT, "src/views/ReportsView.tsx"), "utf8");
  assert.equal(reportsView.includes("api.exportHtmlSnapshotToHtml("), true);
  assert.equal(reportsView.includes("api.hydrateKeepsakeHtml("), true);
  assert.equal(reportsView.includes("useViewMemory"), true);
  assert.equal(reportsView.includes("casy-responsive-2col"), true);
  assert.equal(reportsView.includes("serializeKeepsakeMarkdown("), true);

  const settingsModal = fs.readFileSync(path.join(ROOT, "src/components/SettingsModal.tsx"), "utf8");
  assert.equal(/<select\b/.test(settingsModal), false);
  assert.equal(settingsModal.includes("document.getElementById"), false);
  assert.equal(settingsModal.includes("api.maiiaSearch("), true);
  assert.equal(settingsModal.includes("api.maiiaReadEmail("), true);
  assert.equal(settingsModal.includes("QueueItemCard"), true);
  assert.equal(settingsModal.includes("requiresServiceGate"), true);

  const archiveDialog = fs.readFileSync(
    path.join(ROOT, "src/dadaduck/components/ArchiveSettingsDialog.tsx"),
    "utf8"
  );
  assert.equal(/<select\b/.test(archiveDialog), false);

  const verifyDialog = fs.readFileSync(
    path.join(ROOT, "src/dadaduck/components/VerifyIdentityDialog.tsx"),
    "utf8"
  );
  assert.equal(/<select\b/.test(verifyDialog), false);

  const queueItemCard = fs.readFileSync(
    path.join(ROOT, "src/dadaduck/components/QueueItemCard.tsx"),
    "utf8"
  );
  assert.equal(queueItemCard.includes("isImeComposing(e)"), true);

  const duckHost = fs.readFileSync(
    path.join(ROOT, "src/components/DadaDuckBackgroundHost.tsx"),
    "utf8"
  );
  assert.equal(duckHost.includes("invokeCmd"), false);
  assert.equal(duckHost.includes("dadaduckGetSettings()"), true);

  const duckDialog = fs.readFileSync(path.join(ROOT, "src/dadaduck/Dialog.tsx"), "utf8");
  assert.equal(duckDialog.includes("showModal"), false);
  assert.equal(duckDialog.includes("<dialog"), false);
  assert.equal(duckDialog.includes('role="dialog"'), true);
  assert.equal(duckDialog.includes("createPortal("), true);
  assert.equal(duckDialog.includes("useOverlayEscape("), true);

  assert.equal(
    settingsModal.split("已停用飞书远程拉取、推送与覆盖写入，仅保存在本地").length - 1,
    1,
    "Feishu sandbox warning should only appear once in feishu tab"
  );
  assert.equal(settingsModal.includes("useOverlayEscape(open && !duckEditingCaseId, onClose)"), true);
  assert.equal(queueItemCard.includes('data-inline-escape="true"'), true);

  const openLocalPathMatches = [...reportsView.matchAll(/openLocalPath\([^)]+\)/g)];
  assert.equal(openLocalPathMatches.length, 4);
  const openLocalPathWithCatch = [...reportsView.matchAll(/openLocalPath\([^)]+\)\s*\.catch\(/g)];
  assert.equal(openLocalPathWithCatch.length, 4);

  const saveNoteBlock = reportsView.match(/const handleSavePersonalNote = async \(\) => \{[\s\S]*?\n  \};/);
  assert.ok(saveNoteBlock, "handleSavePersonalNote block must exist");
  assert.equal(saveNoteBlock[0].includes("loadPersonalBrief()"), false);
  assert.equal(saveNoteBlock[0].includes("setEditedBriefPayload"), true);
});
