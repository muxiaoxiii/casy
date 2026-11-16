#!/usr/bin/env node
/**
 * IPC 契约三方对账（audit-ipc-contract）
 *
 * 对账的三方：
 *   1. `#[tauri::command]` 声明的 Rust 函数（src-tauri/src/**）
 *   2. `tauri::generate_handler![...]` 里真正注册进 invoke_handler 的命令
 *      （src-tauri/src/commands/mod.rs）
 *   3. 前端 `src/types/commandMap.ts` 的键——tauriBridge 只允许调用表内的命令，
 *      这是前端唯一的 IPC 出口。
 *
 * 为什么值得单独一个脚本：
 *   三方各自演进，没有任何机制保证它们同步。漂移的后果分两档：
 *     · **commandMap 有、Rust 没注册** → 前端类型说能调，运行时 invoke 直接失败。
 *       这类最阴：类型全绿、测试全绿，只有真点到那个按钮才炸。
 *     · Rust 注册了、commandMap 没有 → 前端拿不到契约，只能绕路或干脆不可用。
 *
 * 用法：
 *   node scripts/audit-ipc-contract.mjs            # 全量对账
 *   node scripts/audit-ipc-contract.mjs --json out.json
 *
 * 退出码：0 = 无 commandMap→Rust 方向的漂移；1 = 有；2 = 自身错误。
 */

import { readFileSync, writeFileSync, existsSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const tauriSrc = path.join(repoRoot, 'src-tauri', 'src')
const commandMapPath = path.join(repoRoot, 'src', 'types', 'commandMap.ts')

/** 递归收集目录下的 .rs 文件。 */
function walk(dir, ext, out = []) {
  if (!existsSync(dir)) return out
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) walk(full, ext, out)
    else if (entry.name.endsWith(ext)) out.push(full)
  }
  return out
}

/** 1. 所有 #[tauri::command] 声明的函数名。 */
function collectDeclared() {
  const declared = new Map()
  for (const file of walk(tauriSrc, '.rs')) {
    const src = readFileSync(file, 'utf8')
    // #[tauri::command] 之后（允许夹 attributes）紧跟 fn NAME
    const re = /#\[tauri::command\][\s\S]{0,400}?\bfn\s+([a-zA-Z_][a-zA-Z0-9_]*)/g
    let m
    while ((m = re.exec(src))) {
      declared.set(m[1], path.relative(repoRoot, file))
    }
  }
  return declared
}

/** 2. generate_handler! 里注册的命令（写成 module::fn 或裸 fn）。 */
function collectRegistered() {
  const modRs = path.join(tauriSrc, 'commands', 'mod.rs')
  if (!existsSync(modRs)) return { registered: new Map(), error: 'commands/mod.rs 不存在' }
  const src = readFileSync(modRs, 'utf8')
  const start = src.indexOf('generate_handler!')
  if (start < 0) return { registered: new Map(), error: '找不到 generate_handler!' }
  // 取括号配平的内容
  const open = src.indexOf('[', start)
  let depth = 0
  let end = open
  for (let i = open; i < src.length; i++) {
    if (src[i] === '[') depth++
    else if (src[i] === ']') {
      depth--
      if (depth === 0) {
        end = i
        break
      }
    }
  }
  // 先剥掉行注释再按逗号切：清单里 `// AI 推荐引擎命令（§11.6）` 这类注释和
  // 下一个命令名在同一个逗号分片里，不剥的话 trim 之后注释会粘在名字前面，
  // 正则校验失败被静默跳过——第一版就因此漏掉了 4 个真实未注册的命令。
  const body = src.slice(open + 1, end).replace(/\/\/[^\n]*/g, '')
  const registered = new Map()
  for (const raw of body.split(',')) {
    const token = raw.trim().replace(/\s+/g, '')
    if (!token) continue
    // 形如 tasks::defer_task 或 defer_task
    const fn = token.includes('::') ? token.split('::').pop() : token
    if (!/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(fn)) continue
    registered.set(fn, token)
  }
  return { registered }
}

/** 3. commandMap.ts 的键。 */
function collectCommandMap() {
  const src = readFileSync(commandMapPath, 'utf8')
  const keys = new Map()
  // 顶层键形如 `  command_name: Cmd<` / `  command_name: {`
  const re = /^ {2}([a-z][a-zA-Z0-9_]*)\s*:\s*(Cmd<|\{)/gm
  let m
  while ((m = re.exec(src))) keys.set(m[1], m[2] === 'Cmd<' ? 'Cmd' : 'inline')
  return keys
}

function main() {
  const args = process.argv.slice(2)
  const jsonIdx = args.indexOf('--json')
  const jsonPath = jsonIdx >= 0 ? args[jsonIdx + 1] : null

  const declared = collectDeclared()
  const { registered, error } = collectRegistered()
  if (error) {
    console.error(`对账中止：${error}`)
    process.exit(2)
  }
  const contract = collectCommandMap()

  // A. 前端契约里有、Rust 没注册 → 运行时 invoke 必失败（最严重）
  const contractButNotRegistered = [...contract.keys()]
    .filter((k) => !registered.has(k))
    .sort()

  // B. 契约里有、Rust 连 #[tauri::command] 都没声明 → 契约指向不存在的命令
  const contractButNotDeclared = [...contract.keys()]
    .filter((k) => !declared.has(k))
    .sort()

  // C. Rust 注册了、前端契约没有 → 前端拿不到类型，只能绕路或不可用
  const registeredButNotInContract = [...registered.keys()]
    .filter((k) => !contract.has(k))
    .sort()

  // D. 声明了 #[tauri::command] 但没注册 → 死代码（或走别的注册路径）
  const declaredButNotRegistered = [...declared.keys()]
    .filter((k) => !registered.has(k))
    .sort()

  const report = {
    counts: {
      declaredTauriCommand: declared.size,
      registeredInHandler: registered.size,
      commandMapKeys: contract.size,
    },
    contractButNotRegistered,
    contractButNotDeclared,
    registeredButNotInContract,
    declaredButNotRegistered,
  }

  console.log('IPC 契约对账')
  console.log(`  #[tauri::command] 声明：${declared.size}`)
  console.log(`  generate_handler 注册：${registered.size}`)
  console.log(`  commandMap 键：${contract.size}`)
  console.log('')

  const section = (title, list, hint) => {
    if (!list.length) {
      console.log(`✅ ${title}：无`)
      return
    }
    console.log(`❌ ${title}：${list.length} 项`)
    console.log(`   ${hint}`)
    for (const k of list) console.log(`     - ${k}`)
    console.log('')
  }

  section(
    'commandMap 有、Rust 未注册（运行时 invoke 必失败）',
    contractButNotRegistered,
    '前端类型说能调，但没有对应命令——点到就炸，且类型检查与单测都发现不了。',
  )
  section(
    'commandMap 有、Rust 未声明 #[tauri::command]',
    contractButNotDeclared,
    '契约指向一个根本不存在的命令，通常是改名/删除后忘了同步契约。',
  )
  section(
    'Rust 已注册、commandMap 缺失',
    registeredButNotInContract,
    '命令可用但前端拿不到契约；要么补进 commandMap，要么确认它只给内部/事件用。',
  )
  section(
    '已声明 #[tauri::command] 但未注册',
    declaredButNotRegistered,
    '死代码，或走别的注册路径（例如插件命令）；确认后可删。',
  )

  if (jsonPath) {
    writeFileSync(jsonPath, JSON.stringify(report, null, 2))
    console.log(`JSON 报告：${jsonPath}`)
  }

  // 只有 A/B 两档算闸门失败：那是前端真会踩的坑。
  process.exit(contractButNotRegistered.length || contractButNotDeclared.length ? 1 : 0)
}

main()
