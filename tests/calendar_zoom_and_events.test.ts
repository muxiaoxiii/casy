import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  accumulateWheelZoom,
  computeCalendarViewportRange,
  shouldAutoCollapseUnscheduled,
  stepCalendarScale,
} from "../src/views/schedule/scheduleHelpers.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

test("stepCalendarScale transitions seamlessly across year <-> month <-> two_week <-> week <-> day", () => {
  assert.equal(stepCalendarScale("year", "in"), "month");
  assert.equal(stepCalendarScale("month", "in"), "two_week");
  assert.equal(stepCalendarScale("two_week", "in"), "week");
  assert.equal(stepCalendarScale("week", "in"), "day");
  assert.equal(stepCalendarScale("day", "in"), "day");

  assert.equal(stepCalendarScale("day", "out"), "week");
  assert.equal(stepCalendarScale("week", "out"), "two_week");
  assert.equal(stepCalendarScale("two_week", "out"), "month");
  assert.equal(stepCalendarScale("month", "out"), "year");
  assert.equal(stepCalendarScale("year", "out"), "year");
});

test("accumulateWheelZoom triggers scale step once threshold crossed and resets cleanly on sign flip", () => {
  // Pinch open (negative deltaY -> zoom in)
  const a1 = accumulateWheelZoom(0, -40, 75);
  assert.equal(a1.step, null);
  assert.equal(a1.nextAcc, -40);

  const a2 = accumulateWheelZoom(a1.nextAcc, -40, 75);
  assert.equal(a2.step, "in");
  assert.equal(a2.nextAcc, 0);

  // Flip sign resets accumulator
  const flip = accumulateWheelZoom(-60, 30, 75);
  assert.equal(flip.step, null);
  assert.equal(flip.nextAcc, 30);

  const out = accumulateWheelZoom(flip.nextAcc, 50, 75);
  assert.equal(out.step, "out");
  assert.equal(out.nextAcc, 0);
});

test("computeCalendarViewportRange computes inclusive bounds for all 5 calendar scales", () => {
  const yearRange = computeCalendarViewportRange("year", { year: 2026, month: 11 }, "2026-12-07");
  assert.deepEqual(yearRange, {
    startYmd: "2026-01-01",
    endYmd: "2026-12-31",
    label: "2026 年全景",
  });

  const febLeap = computeCalendarViewportRange("month", { year: 2024, month: 1 }, "2024-02-10");
  assert.equal(febLeap.startYmd, "2024-02-01");
  assert.equal(febLeap.endYmd, "2024-02-29");

  // 2026-12-09 is Wednesday -> Monday is 2026-12-07
  const weekRange = computeCalendarViewportRange("week", { year: 2026, month: 11 }, "2026-12-09");
  assert.equal(weekRange.startYmd, "2026-12-07");
  assert.equal(weekRange.endYmd, "2026-12-13");

  const twoWeekRange = computeCalendarViewportRange("two_week", { year: 2026, month: 11 }, "2026-12-09");
  assert.equal(twoWeekRange.startYmd, "2026-12-07");
  assert.equal(twoWeekRange.endYmd, "2026-12-20");

  const dayRange = computeCalendarViewportRange("day", { year: 2026, month: 11 }, "2026-12-09");
  assert.equal(dayRange.startYmd, "2026-12-09");
  assert.equal(dayRange.endYmd, "2026-12-09");
});

test("shouldAutoCollapseUnscheduled hides pool when scheduled items exist and auto-shows when empty", () => {
  assert.equal(shouldAutoCollapseUnscheduled(3, null), true);
  assert.equal(shouldAutoCollapseUnscheduled(0, null), false);
  // Manual overrides
  assert.equal(shouldAutoCollapseUnscheduled(5, true), false);
  assert.equal(shouldAutoCollapseUnscheduled(0, false), true);
});

test("Calendar zoom, Day Workbench, Event AI Preview, Pocket auto-event, and CI workflow invariants hold", () => {
  const calSrc = fs.readFileSync(
    path.join(ROOT, "src/views/schedule/ScheduleCalendar.tsx"),
    "utf8"
  );
  assert.equal(calSrc.includes("onContextMenu="), true);
  assert.equal(calSrc.includes("setSelectedCalDate(null)"), true);
  assert.equal(calSrc.includes("onDoubleClick="), true);
  assert.equal(calSrc.includes("setExpandedDayYmd("), true);
  assert.equal(calSrc.includes('el.addEventListener("wheel", onWheel, { passive: false })'), true);
  assert.equal(calSrc.includes("useOverlayEscape(Boolean(expandedDayYmd)"), true);
  assert.equal(calSrc.includes("await onUpdateNodeOptimistic("), true);
  assert.equal(calSrc.includes("void onUpdateNodeOptimistic("), false);
  assert.equal(calSrc.includes("sortCalendarAgendaNodes(nodes)"), true);

  const eventModalSrc = fs.readFileSync(
    path.join(ROOT, "src/components/EventRecordModal.tsx"),
    "utf8"
  );
  assert.equal(eventModalSrc.includes("api.enrichEventDraftAi("), true);
  assert.equal(eventModalSrc.includes("applyPreviewToForm("), true);
  assert.equal(eventModalSrc.includes("CustomSelect"), true);
  assert.equal(eventModalSrc.includes("<select"), false);
  assert.equal(eventModalSrc.includes("useOverlayEscape("), true);

  const pocketSrc = fs.readFileSync(
    path.join(ROOT, "src/components/OmniPocketModal.tsx"),
    "utf8"
  );
  assert.equal(pocketSrc.includes("autoRecordEvent"), true);
  assert.equal(pocketSrc.includes("recordEvent: autoRecordEvent"), true);

  const ciYml = fs.readFileSync(path.join(ROOT, ".github/workflows/ci.yml"), "utf8");
  assert.equal(ciYml.includes("node-version: 24"), true);
  assert.equal(ciYml.includes("node-version: 20"), false);
  assert.equal(ciYml.includes("node --test tests/*.test.ts"), true);
});
