import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { acquireDragSelectionLock } from "../src/lib/dragState.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

test("acquireDragSelectionLock works safely in headless Node environments", () => {
  const lock = acquireDragSelectionLock();
  assert.equal(typeof lock.activateGrabbing, "function");
  assert.equal(typeof lock.release, "function");
  assert.doesNotThrow(() => {
    lock.activateGrabbing();
    lock.release(false);
    lock.release(true);
  });
});

test("InlineQuickCaseCreator follows craft standards and is wired across all task/file/node pickers", () => {
  const quickCaseSrc = fs.readFileSync(
    path.join(ROOT, "src/components/InlineQuickCaseCreator.tsx"),
    "utf8"
  );
  assert.equal(quickCaseSrc.includes("<CustomSelect"), true);
  assert.equal(quickCaseSrc.includes("isImeComposing"), true);
  assert.equal(quickCaseSrc.includes("api.createCaseIntake("), true);
  assert.equal(/<select[\s>]/i.test(quickCaseSrc), false);

  const integratedFiles = [
    "src/components/NodeRecommendationPanel.tsx",
    "src/components/OmniPocketModal.tsx",
    "src/components/OmniComposer.tsx",
    "src/components/TaskCreateModal.tsx",
    "src/components/EventRecordModal.tsx",
    "src/views/DossierView.tsx",
  ];
  for (const rel of integratedFiles) {
    const src = fs.readFileSync(path.join(ROOT, rel), "utf8");
    assert.equal(
      src.includes("InlineQuickCaseCreator"),
      true,
      `${rel} should integrate InlineQuickCaseCreator`
    );
  }
});

test("SettingsModal exposes federation tab and invokes all four federation IPC APIs without native select", () => {
  const settingsSrc = fs.readFileSync(
    path.join(ROOT, "src/components/SettingsModal.tsx"),
    "utf8"
  );
  for (const token of [
    '"federation"',
    "联邦服务与外网",
    "api.federationSaveConfig(",
    "api.federationTestConnection(",
    "api.federationLogin(",
    "federationGetStatus(",
  ]) {
    assert.equal(settingsSrc.includes(token), true, `SettingsModal missing ${token}`);
  }
  assert.equal(/<select[\s>]/i.test(settingsSrc), false);
  for (const url of [
    "https://maiia4.muxiaoxi.top:44",
    "https://myna4.muxiaoxi.top:44",
    "https://whale.muxiaoxi.top:44",
  ]) {
    assert.equal(settingsSrc.includes(url), true, `SettingsModal missing ${url}`);
  }
  assert.equal(settingsSrc.includes("maiia-h.muxiaoxi.top"), false);
  assert.equal(settingsSrc.includes("myna-h.muxiaoxi.top"), false);

  const configRs = fs.readFileSync(path.join(ROOT, "src-tauri/src/config.rs"), "utf8");
  assert.equal(configRs.includes("https://maiia4.muxiaoxi.top:44"), true);
  assert.equal(configRs.includes("https://myna4.muxiaoxi.top:44"), true);
  assert.equal(configRs.includes("maiia-h.muxiaoxi.top"), false);
  assert.equal(configRs.includes("myna-h.muxiaoxi.top"), false);
});
