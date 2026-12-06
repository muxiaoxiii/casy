import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { isStatutoryLocked } from "../src/lib/nodeSemantics.ts";
import { parseMarkdownBlocks, tokenizeInlineSegments } from "../src/lib/richMarkdownCore.ts";
import { loadViewMemory, saveViewMemory } from "../src/lib/viewMemory.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

test("isStatutoryLocked locks statutory deadlines, hearings, and official dates", () => {
  assert.equal(isStatutoryLocked({ nodeKind: "法定期限", dateCertainty: "内部目标" }), true);
  assert.equal(isStatutoryLocked({ nodeKind: "开庭/口审", dateCertainty: "预计窗口" }), true);
  assert.equal(isStatutoryLocked({ nodeKind: "内部任务", dateCertainty: "正式日期" }), true);
  assert.equal(isStatutoryLocked({ nodeKind: "内部任务", dateCertainty: "内部目标" }), false);
  assert.equal(isStatutoryLocked({ nodeKind: "内部任务", dateCertainty: "客户约定" }), false);
});

test("parseMarkdownBlocks parses headings, code fences, GFM pipe tables, blockquotes, and lists", () => {
  const md = [
    "## 排期汇总",
    "> 法定绝限不可任意拖移",
    "",
    "| 案件 | 节点 | 截止日 |",
    "| :--- | :--- | ---: |",
    "| P-101 | P-101-01 | 2026-12-20 |",
    "",
    "- 第一项准备证据",
    "1. 提交书面意见",
    "",
    "```rust",
    "let ok = true;",
    "```",
  ].join("\n");

  const blocks = parseMarkdownBlocks(md);
  const kinds = blocks.filter((b) => b.kind !== "spacer").map((b) => b.kind);
  assert.deepEqual(kinds, ["heading", "blockquote", "table", "ul", "ol", "code"]);

  const tableBlock = blocks.find((b) => b.kind === "table");
  assert.ok(tableBlock && tableBlock.kind === "table");
  assert.deepEqual(tableBlock.headers, ["案件", "节点", "截止日"]);
  assert.deepEqual(tableBlock.rows, [["P-101", "P-101-01", "2026-12-20"]]);

  const codeBlock = blocks.find((b) => b.kind === "code");
  assert.ok(codeBlock && codeBlock.kind === "code");
  assert.equal(codeBlock.lang, "rust");
  assert.equal(codeBlock.code, "let ok = true;");
});

test("tokenizeInlineSegments classifies matter pills, node pills, bold, code, and safe links", () => {
  const matters = new Set(["P-101", "L-2"]);
  const nodes = new Set(["P-101-01", "L-2-03"]);
  const segs = tokenizeInlineSegments(
    "**重点** 请跟进 P-101 的节点 `P-101-01` 与 [官网](https://example.com)",
    matters,
    nodes
  );

  assert.equal(segs.some((s) => s.kind === "bold" && s.text === "重点"), true);
  assert.equal(segs.some((s) => s.kind === "matter" && s.code === "P-101"), true);
  assert.equal(segs.some((s) => s.kind === "node" && s.code === "P-101-01"), true);
  assert.equal(
    segs.some((s) => s.kind === "link" && s.label === "官网" && s.href === "https://example.com"),
    true
  );

  // Rejects javascript: pseudo-links
  const unsafe = tokenizeInlineSegments("[xss](javascript:alert(1))", matters, nodes);
  assert.equal(unsafe.some((s) => s.kind === "link"), false);
});

test("viewMemory serializes, merges partial object defaults, and degrades safely on malformed JSON", () => {
  const store = new Map<string, string>();
  const prevWindow = (globalThis as { window?: unknown }).window;
  (globalThis as { window?: unknown }).window = {
    localStorage: {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => {
        store.set(k, v);
      },
    },
  };

  try {
    saveViewMemory("schedule.subTab", "gantt");
    assert.equal(loadViewMemory("schedule.subTab", "board"), "gantt");

    saveViewMemory("schedule.prefs", { zoom: 1.5 });
    assert.deepEqual(loadViewMemory("schedule.prefs", { zoom: 1, showClosed: false }), {
      zoom: 1.5,
      showClosed: false,
    });

    store.set("casy-vm:v1:broken", "{bad-json");
    assert.equal(loadViewMemory("broken", "fallback"), "fallback");
  } finally {
    (globalThis as { window?: unknown }).window = prevWindow;
  }
});

test("themes.css defines --c-on-solid for all 6 themes and Primitives.tsx uses var(--c-on-solid)", () => {
  const themesCss = fs.readFileSync(path.join(ROOT, "src/styles/themes.css"), "utf8");
  for (const themeId of [
    "rice-paper",
    "judicial-light",
    "chambers-dark",
    "celadon",
    "vellum-sand",
    "obsidian-gold",
  ]) {
    const blockMatch = themesCss.match(new RegExp(`html\\[data-theme="${themeId}"\\]\\s*\\{([\\s\\S]*?)\\}`));
    assert.ok(blockMatch, `Missing theme block for ${themeId}`);
    assert.ok(blockMatch[1].includes("--c-on-solid:"), `Missing --c-on-solid in theme ${themeId}`);
  }

  const primitivesSrc = fs.readFileSync(path.join(ROOT, "src/components/ui/Primitives.tsx"), "utf8");
  assert.equal(primitivesSrc.includes('stroke="#fff"'), false);
  assert.equal(primitivesSrc.includes('stroke="var(--c-on-solid)"'), true);
});

test("CustomSelect uses createPortal, fixed rect flip-up positioning, zIndex >= 130, searchable >= 12, Home/End, and IME guard", () => {
  const src = fs.readFileSync(path.join(ROOT, "src/components/ui/Primitives.tsx"), "utf8");
  assert.equal(src.includes("createPortal("), true);
  assert.equal(src.includes("document.body"), true);
  assert.equal(src.includes('position: "fixed"'), true);
  assert.equal(src.includes("getBoundingClientRect()"), true);
  assert.equal(src.includes("spaceBelow < 280"), true);
  const zMatch = src.match(/zIndex:\s*(\d+)/);
  assert.ok(zMatch && Number(zMatch[1]) >= 130, "CustomSelect portal zIndex must be >= 130");
  assert.equal(src.includes("options.length >= 12"), true);
  assert.equal(src.includes('"Home"') && src.includes('"End"'), true);
  assert.equal(src.includes("isImeComposing(e)"), true);
});

test("dev_bridge.rs and src/lib/ipc.ts achieve 100% command parity with src-tauri/src/lib.rs", () => {
  const libRs = fs.readFileSync(path.join(ROOT, "src-tauri/src/lib.rs"), "utf8");
  const devBridgeRs = fs.readFileSync(path.join(ROOT, "src-tauri/src/bin/dev_bridge.rs"), "utf8");
  const ipcTs = fs.readFileSync(path.join(ROOT, "src/lib/ipc.ts"), "utf8");

  const handlerBlockMatch = libRs.match(/generate_handler!\[([\s\S]*?)\]/);
  assert.ok(handlerBlockMatch, "Could not locate generate_handler![] in lib.rs");
  const registeredCmds = [...handlerBlockMatch[1].matchAll(/(?:commands|dadaduck)::([a-z0-9_]+)/g)].map(
    (m) => m[1]
  );
  assert.ok(registeredCmds.length > 150);

  for (const cmd of registeredCmds) {
    assert.equal(
      devBridgeRs.includes(`"${cmd}"`),
      true,
      `dev_bridge.rs missing handler for ${cmd}`
    );
    assert.equal(
      ipcTs.includes(`"${cmd}"`),
      true,
      `src/lib/ipc.ts missing typed api wrapper for ${cmd}`
    );
  }
});

test("App.tsx guards CaseIntakeModal drag-drop, lazy-loads heavy modals, and re-throws on updateNodeOptimistic failure", () => {
  const appSrc = fs.readFileSync(path.join(ROOT, "src/App.tsx"), "utf8");
  assert.equal(appSrc.includes("caseIntakeOpenRef.current"), true);
  assert.equal(appSrc.includes("throw e;"), true);
  for (const lazyComp of [
    "OmniPocketModal",
    "NodeInspectorDrawer",
    "TaskCreateModal",
    "DadaDuckBackgroundHost",
    "CommandPalette",
  ]) {
    assert.equal(
      appSrc.includes(`const ${lazyComp} = React.lazy(`),
      true,
      `App.tsx should lazy-load ${lazyComp}`
    );
  }
});
