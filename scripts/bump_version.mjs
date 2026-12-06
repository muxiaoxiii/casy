import fs from "node:fs";
import path from "node:path";

const nextVersion = process.argv[2]?.trim();
if (!nextVersion || !/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(nextVersion)) {
  console.error("Usage: node scripts/bump_version.mjs <semver>");
  console.error("Example: node scripts/bump_version.mjs 2.1.1");
  process.exit(1);
}

const ROOT = path.resolve(import.meta.dirname, "..");

// 1. package.json
const pkgPath = path.join(ROOT, "package.json");
const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
pkg.version = nextVersion;
fs.writeFileSync(pkgPath, `${JSON.stringify(pkg, null, 2)}\n`);

// 2. src-tauri/tauri.conf.json
const tauriPath = path.join(ROOT, "src-tauri/tauri.conf.json");
const tauri = JSON.parse(fs.readFileSync(tauriPath, "utf8"));
tauri.version = nextVersion;
fs.writeFileSync(tauriPath, `${JSON.stringify(tauri, null, 2)}\n`);

// 3. src-tauri/Cargo.toml
const cargoPath = path.join(ROOT, "src-tauri/Cargo.toml");
const cargoText = fs.readFileSync(cargoPath, "utf8");
const updatedCargo = cargoText.replace(/^version\s*=\s*"[^"]+"/m, `version = "${nextVersion}"`);
fs.writeFileSync(cargoPath, updatedCargo);

// 4. src/lib/version.ts
const versionTsPath = path.join(ROOT, "src/lib/version.ts");
fs.writeFileSync(
  versionTsPath,
  `export const APP_VERSION = "${nextVersion}";\nexport const APP_IDENTIFIER = "top.muxiaoxi.casy";\n`
);

console.log(`Bumped Casy version to ${nextVersion} across package.json, tauri.conf.json, Cargo.toml, and src/lib/version.ts.`);
