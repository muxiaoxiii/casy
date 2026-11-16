/**
 * IPC 契约对账回归闸门（scripts/audit-ipc-contract.mjs 的 Vitest 封装）
 *
 * 守住的边界：**`src/types/commandMap.ts` 里的每个键，Rust 侧都必须真的注册了。**
 *
 * 为什么这一条值得一个测试：
 *   `tauriBridge` 是前端唯一的 invoke 出口，而它只放行 commandMap 里的命令。
 *   三方各自演进且没有任何同步机制：
 *     1. Rust 的 `#[tauri::command]` 声明
 *     2. `tauri::generate_handler![...]` 真正注册进 invoke_handler 的清单
 *     3. 前端的 commandMap 键
 *   一旦 commandMap 里有、Rust 没注册，前端类型检查全绿、单测全绿，
 *   因为 mock 数据会把调用接住；只有真在桌面端点到那个按钮才炸
 *   （"command not found"）。这和 src/core/mockData.ts 的 mock 掩盖效应是同一类坑。
 *
 * 另一个方向（Rust 注册了但 commandMap 没有）不设失败，只做报告：
 * 那通常是内部命令（MCP、日志、凭据迁移），前端本来就不该直接调。
 */
import { readFileSync, existsSync, readdirSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const tauriSrc = path.join(repoRoot, 'src-tauri', 'src')

function walk(dir, ext, out = []) {
  if (!existsSync(dir)) return out
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) walk(full, ext, out)
    else if (entry.name.endsWith(ext)) out.push(full)
  }
  return out
}

function collectRegistered() {
  const modRs = path.join(tauriSrc, 'commands', 'mod.rs')
  const src = readFileSync(modRs, 'utf8')
  const start = src.indexOf('generate_handler!')
  expect(start, 'commands/mod.rs 应含 generate_handler!').toBeGreaterThan(-1)
  const open = src.indexOf('[', start)
  let depth = 0
  let end = -1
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
  // 剥行注释：注释和下一个命令名在同一个逗号分片里，不剥会让名字粘连导致漏判
  const body = src.slice(open + 1, end).replace(/\/\/[^\n]*/g, '')
  const set = new Set<string>()
  for (const raw of body.split(',')) {
    const token = raw.trim().replace(/\s+/g, '')
    if (!token) continue
    const fn = token.includes('::') ? token.split('::').pop()! : token
    if (/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(fn)) set.add(fn)
  }
  return set
}

function collectDeclared() {
  const set = new Set<string>()
  for (const file of walk(tauriSrc, '.rs')) {
    const src = readFileSync(file, 'utf8')
    const re = /#\[tauri::command\][\s\S]{0,400}?\bfn\s+([a-zA-Z_][a-zA-Z0-9_]*)/g
    let m
    while ((m = re.exec(src))) set.add(m[1])
  }
  return set
}

function collectCommandMap() {
  const src = readFileSync(path.join(repoRoot, 'src', 'types', 'commandMap.ts'), 'utf8')
  const keys = new Set<string>()
  const re = /^ {2}([a-z][a-zA-Z0-9_]*)\s*:\s*(Cmd<|\{)/gm
  let m
  while ((m = re.exec(src))) keys.add(m[1])
  return keys
}

describe('IPC 契约对账', () => {
  it('commandMap 的每个键都在 Rust 侧注册了（mock 掩盖不了漏注册）', () => {
    const registered = collectRegistered()
    const declared = collectDeclared()
    const contract = collectCommandMap()

    expect(registered.size, '应解析到 generate_handler 清单').toBeGreaterThan(400)
    expect(contract.size, '应解析到 commandMap 键').toBeGreaterThan(300)

    const notRegistered = [...contract].filter((k) => !registered.has(k)).sort()
    const notDeclared = [...contract].filter((k) => !declared.has(k)).sort()

    expect(
      notRegistered,
      [
        '以下命令写进了 commandMap，但没在 generate_handler! 里注册：',
        ...notRegistered.map((k) => `  ${k}`),
        '',
        '前端类型说能调、mock 也能接住，但桌面端 invoke 会直接失败。',
        '修法：在 src-tauri/src/commands/mod.rs 的 generate_handler! 里补上，',
        '或者从 commandMap 删掉这个键。',
      ].join('\n'),
    ).toEqual([])

    expect(
      notDeclared,
      [
        '以下命令写进了 commandMap，但 Rust 侧没有对应的 #[tauri::command]：',
        ...notDeclared.map((k) => `  ${k}`),
      ].join('\n'),
    ).toEqual([])
  })

  it('所有 #[tauri::command] 都注册了，没有注册不进去的死命令', () => {
    const declared = collectDeclared()
    const registered = collectRegistered()
    const orphans = [...declared].filter((k) => !registered.has(k)).sort()
    expect(
      orphans,
      [
        '以下 #[tauri::command] 声明了却没注册，前端永远调不到：',
        ...orphans.map((k) => `  ${k}`),
        '',
        '要么补进 generate_handler!，要么删掉这个死命令。',
      ].join('\n'),
    ).toEqual([])
  })
})
