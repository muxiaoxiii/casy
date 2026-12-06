import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");

function walk(dir, exts, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) {
      if (ent.name === "node_modules" || ent.name === "target" || ent.name === "dist") continue;
      walk(full, exts, out);
    } else if (exts.some((x) => ent.name.endsWith(x))) {
      out.push(full);
    }
  }
  return out;
}

const failures = [];

// 1. Desensitization & legacy branding check across src/, src-tauri/src/, config files & workflows
const sensitiveRegex = new RegExp(
  [
    "FBEob6" + "tUDaotdjsvbAicANMQnJe",
    "JYWEb4" + "e0BayQrrsw5Tdct0c3n5g",
    "/Users/" + "only",
    "PO" + "SCO",
    "\u6d66" + "\u9879",
    "\u851a" + "\u6765",
    "\\bN" + "IO\\b",
    "\u5b89\u742a" + "\u9175\u6bcd",
    "\u683c\u529b" + "\u7535\u5668",
    "\u767e\u4e8b" + "\u53ef\u4e50",
    "\u5927" + "\u7586",
    "\\bsk-[A-Za-z0-9]{10,}",
    "zhi" + "lin",
    "\u5fd7" + "\u9716",
  ].join("|"),
  "i"
);

const filesToScanForSensitive = [
  ...walk(path.join(ROOT, "src"), [".ts", ".tsx", ".css"]),
  ...walk(path.join(ROOT, "src-tauri/src"), [".rs"]),
  ...walk(path.join(ROOT, ".github"), [".yml", ".yaml"]),
  path.join(ROOT, "package.json"),
  path.join(ROOT, "src-tauri/tauri.conf.json"),
  path.join(ROOT, "src-tauri/Cargo.toml"),
].filter((p) => fs.existsSync(p));

for (const file of filesToScanForSensitive) {
  const rel = path.relative(ROOT, file);
  const lines = fs.readFileSync(file, "utf8").split("\n");
  lines.forEach((line, idx) => {
    if (sensitiveRegex.test(line)) {
      failures.push(`[desensitize] ${rel}:${idx + 1} matched sensitive pattern`);
    }
  });
}

// 2. No hardcoded #fff/#ffffff text color in core UI styles & views/components
const hardcodedWhiteRegex = /color:\s*["']?#fff(?:fff)?\b/i;
const coreUiFiles = [
  path.join(ROOT, "src/App.tsx"),
  path.join(ROOT, "src/styles/themes.css"),
  path.join(ROOT, "src/styles/design-system.css"),
  ...walk(path.join(ROOT, "src/components"), [".ts", ".tsx", ".css"]),
  ...walk(path.join(ROOT, "src/views"), [".ts", ".tsx", ".css"]),
];

for (const file of coreUiFiles) {
  const rel = path.relative(ROOT, file);
  const lines = fs.readFileSync(file, "utf8").split("\n");
  lines.forEach((line, idx) => {
    if (hardcodedWhiteRegex.test(line)) {
      failures.push(`[hardcoded-white] ${rel}:${idx + 1}: ${line.trim()}`);
    }
  });
}

// 3. Every modal / drawer component uses useOverlayEscape
const requiredEscapeFiles = [
  "src/components/ShortcutHelpModal.tsx",
  "src/components/WorkflowStudioModal.tsx",
  "src/views/dossier/EvidenceDirectoryModal.tsx",
  "src/components/NodeInspectorDrawer.tsx",
  "src/components/AgentDrawer.tsx",
  "src/components/CommandPalette.tsx",
  "src/components/SettingsModal.tsx",
  "src/components/TaskCreateModal.tsx",
  "src/components/CaseIntakeModal.tsx",
  "src/components/OmniPocketModal.tsx",
  "src/components/DossierOrganizerModal.tsx",
];

for (const rel of requiredEscapeFiles) {
  const full = path.join(ROOT, rel);
  if (!fs.existsSync(full)) {
    failures.push(`[escape-missing-file] ${rel}`);
    continue;
  }
  const src = fs.readFileSync(full, "utf8");
  if (!src.includes("useOverlayEscape")) {
    failures.push(`[escape-guard] ${rel} does not wire useOverlayEscape`);
  }
}

// 4. Every interactive keyboard file guards IME composition
const requiredImeFiles = [
  "src/App.tsx",
  "src/views/schedule/ScheduleLedger.tsx",
  "src/views/CasesView.tsx",
  "src/views/DossierView.tsx",
  "src/views/dossier/DossierSplitPreview.tsx",
  "src/components/NodeInspectorDrawer.tsx",
  "src/components/AgentDrawer.tsx",
];

for (const rel of requiredImeFiles) {
  const full = path.join(ROOT, rel);
  if (!fs.existsSync(full)) {
    failures.push(`[ime-missing-file] ${rel}`);
    continue;
  }
  const src = fs.readFileSync(full, "utf8");
  if (!src.includes("isImeComposing")) {
    failures.push(`[ime-guard] ${rel} does not call isImeComposing`);
  }
}

if (failures.length > 0) {
  console.error("Craft audit failed:\n" + failures.join("\n"));
  process.exit(1);
}

console.log(
  `[audit_craft] PASS: 0 sensitive hits, 0 hardcoded white text in core UI, ${requiredEscapeFiles.length} overlay Escape guards verified, ${requiredImeFiles.length} IME guards verified.`
);
