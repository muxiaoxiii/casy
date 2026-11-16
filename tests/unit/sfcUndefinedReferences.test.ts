/**
 * SFC 未定义引用回归闸门（scripts/audit-sfc-undef.mjs 的 Vitest 封装）
 *
 * 为什么值得占一个测试文件：
 *   `npx vue-tsc --noEmit` 对本仓库不检查任何 `<script setup>` 函数体
 *   （src/env.d.ts 的 `declare module '*.vue'` 让 TS 把 .vue 解析到 any 形状的
 *   全局声明上，vue-tsc 不再为 SFC 生成虚拟 TS 文件）。实测全项目打开
 *   `lang="ts"` 会报 3629 个错，成本不可接受，所以闸门暂时维持原样。
 *
 *   于是"引用了没 import 的标识符"这一类**必然运行时 ReferenceError** 的缺陷
 *   长期完全隐形。本仓库已经因此中过三次招，全部是打开页面就白屏：
 *     · InboxView.vue      用了没 import 的 QuestionFilled（收件箱白屏）
 *     · IntakeProposalPanel.vue 用了图标库里根本不存在的 WarningFilled
 *     · TemplateBrowser.vue 模板用了没 import 的 ArrowRight / ArrowDown
 *
 *   这个测试把扫描器接进 `npx vitest run`，让这一类缺陷以后进不了主干。
 *
 * 扫描器原理见 scripts/audit-sfc-undef.mjs 顶部注释：compileScript 拿真实绑定表
 * （含宏产物）+ babel 出 ESTree + @vue/compiler-core 的 walkIdentifiers 找悬空引用；
 * 模板侧额外查 `_resolveComponent("X")` 的字符串参数。
 */
import { readdirSync, existsSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const srcRoot = path.join(repoRoot, 'src')

/** 与脚本保持一致的目录遍历规则（跳过 node_modules / dist / .git）。 */
function collectVueFiles(dir: string): string[] {
  const out: string[] = []
  const stack = [dir]
  while (stack.length) {
    const current = stack.pop()!
    for (const entry of readdirSync(current, { withFileTypes: true })) {
      const full = path.join(current, entry.name)
      if (entry.isDirectory()) {
        if (['node_modules', 'dist', '.git'].includes(entry.name)) continue
        stack.push(full)
      } else if (entry.name.endsWith('.vue')) {
        out.push(full)
      }
    }
  }
  return out.sort()
}

describe('SFC 未定义引用闸门', () => {
  // 这个测试要 compileScript + babel 解析 src 下全部 162 个 .vue。
  // 单独跑约 1 秒，但整套 108 个文件并行时偶尔会顶到 Vitest 默认的 5000ms
  // 而报 "Test timed out in 5000ms"——那是机器负载，不是闸门本身失败，
  // 而一个随机变红的回归闸门比没有闸门更糟（下次就会有人把它 skip 掉）。
  // 给到 60 秒：仍然远小于任何真实缺陷的排查成本，又足够扛住并行负载。
  it('src 下每个 .vue 都不存在悬空的标识符/组件引用', async () => {
    expect(existsSync(srcRoot), 'src 目录应存在').toBe(true)
    const { scanFile } = await import('../../scripts/audit-sfc-undef.mjs')
    const files = collectVueFiles(srcRoot)

    expect(files.length, '应扫描到全部 .vue 文件').toBeGreaterThan(100)

    const failures: string[] = []
    let scanned = 0
    for (const file of files) {
      const result = scanFile(file)
      if (result.skipped) continue
      scanned++
      for (const issue of result.issues) {
        const at = issue.line == null ? '模板' : `${issue.line}:${issue.col}`
        failures.push(`${path.relative(repoRoot, file)} ${at} '${issue.name}'`)
      }
    }

    expect(scanned, '应有大量文件被真正扫描到').toBeGreaterThan(100)
    expect(
      failures,
      [
        '以下 .vue 存在"引用了但从未定义"的标识符/组件，运行时会 ReferenceError：',
        ...failures.map((f) => `  ${f}`),
        '',
        '修法：把名字补进 import；若名字本身不存在（如 WarningFilled），',
        '改用 src/shared/icons/index.ts 里真实导出的名字（这里是 Warning）。',
      ].join('\n'),
    ).toEqual([])
  }, 60_000)
})
