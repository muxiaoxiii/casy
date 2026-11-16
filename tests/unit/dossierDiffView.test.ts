// @vitest-environment jsdom
/**
 * 变更摘要界面（M2.6）
 *
 * 守住的边界（与 Rust 侧 `dossier/diffing.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **comparable = false 必须是显眼的横幅**，不是角落里的一行小字。
 *      空的差异列表会被人读成"两份相同"——这句话要出现在界面上。
 *   2. **两份文件都不动**。界面只有两个只读路径输入，没有保存按钮。
 *   3. **可签文档原样展示**。rendered 由后端随数据一起算，
 *      界面不重新拼一遍——否则数据和文档会各说各话。
 *   4. **两种模式的差别要说清**。composite 逐行改痕；summary 适合签字。
 *   5. **读取失败不等于没有差异**。错误要单独一条，不混进结果区。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierDiffView from '../../src/modules/dossier/views/DossierDiffView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

function result(overrides: Record<string, unknown> = {}) {
  return {
    mode: 'summary',
    baselineLabel: '权利要求书-v1.0.md',
    targetLabel: '权利要求书-v2.0.md',
    comparable: true,
    degradations: [],
    baseline: { source: 'plain', text: '', degradation: null, lineCount: 10, charCount: 200 },
    target: { source: 'plain', text: '', degradation: null, lineCount: 12, charCount: 240 },
    totals: { equalLines: 8, insertedLines: 3, deletedLines: 1, changeBlocks: 2 },
    ops: [
      { kind: 'equal', oldLine: 1, newLine: 1, text: '一、技术领域' },
      { kind: 'delete', oldLine: 2, newLine: null, text: '旧句子' },
      { kind: 'insert', oldLine: null, newLine: 2, text: '新句子' },
    ],
    byClass: [
      { class: 'heading', total: 4, changed: 1 },
      { class: 'listItem', total: 6, changed: 2 },
      { class: 'other', total: 2, changed: 0 },
    ],
    algorithmNote: 'LCS 逐行对比',
    rendered: '变更摘要\n基线：a\n目标：b\n新增 3 行，删除 1 行。',
    ...overrides,
  }
}

function stubService(handler?: (mode: string, a: string, b: string) => unknown) {
  const calls: Record<string, unknown[][]> = { diffFiles: [] }
  const stubs = {
    diffFiles: vi.fn(async (mode: string, baselinePath: string, targetPath: string) => {
      ;(calls.diffFiles ||= []).push([mode, baselinePath, targetPath])
      if (handler) return handler(mode, baselinePath, targetPath) as never
      return { ok: true, data: result() } as never
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(handler?: (mode: string, a: string, b: string) => unknown) {
  const { stubs, calls } = stubService(handler)
  wrapper = mount(DossierDiffView, {
    global: {
      plugins: [
        ElementPlus,
        createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
      ],
    },
  })
  await flushPromises()
  return { view: wrapper, stubs, calls }
}

const BASELINE = '/nas/甲案/权利要求书-v1.0.md'
const TARGET = '/nas/甲案/权利要求书-v2.0.md'

async function fill(view: VueWrapper) {
  const inputs = view.findAll('input[placeholder*="绝对路径"]')
  await inputs.at(0)!.setValue(BASELINE)
  await inputs.at(1)!.setValue(TARGET)
  await flushPromises()
}

describe('dossier diff view', () => {
  it('defaults to the summary mode, the signable one', async () => {
    const { view } = await setup()
    expect(view.text()).toContain('summary 汇总')
    // 默认值由后端的数据决定：模式选项两个都在，且 summary 是选中的那个。
    await fill(view)
    await view.findAll('button').find((button) => button.text() === '对比')!.trigger('click')
    await flushPromises()
    expect((context.dossier as any).diffFiles.mock.calls[0][0]).toBe('summary')
  })

  it('renders the signable document verbatim', async () => {
    const { view } = await setup()
    await fill(view)
    await view.findAll('button').find((button) => button.text() === '对比')!.trigger('click')
    await flushPromises()
    const pre = view.find('pre.dossier-rendered')
    expect(pre.exists()).toBe(true)
    // 一个字都不改地展示——界面不重新拼文档。
    expect(pre.text()).toBe('变更摘要\n基线：a\n目标：b\n新增 3 行，删除 1 行。')
    expect(view.text()).toContain('数据和文档不可能各说各话')
  })

  it('shows a loud banner when the comparison is not comparable', async () => {
    const { view } = await setup(() => ({
      ok: true,
      data: result({
        comparable: false,
        ops: [],
        totals: { equalLines: 0, insertedLines: 0, deletedLines: 0, changeBlocks: 0 },
        degradations: ['这是扫描件：pdf 里取不到文本层。'],
      }),
    }))
    await fill(view)
    await view.findAll('button').find((button) => button.text() === '对比')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('这份对比没法比')
    // 关键：空的差异不是"两份相同"的结论。
    expect(text).toContain('不是「两份相同」的结论')
    expect(text).toContain('这是扫描件')
    expect(text).toContain('不可比对')
  })

  it('shows a read failure as its own error, not as an empty diff', async () => {
    const { view } = await setup(() => ({ ok: false, error: '文件不在：/nas/甲案/x.md' }))
    await fill(view)
    await view.findAll('button').find((button) => button.text() === '对比')!.trigger('click')
    await flushPromises()
    expect(view.text()).toContain('文件不在')
    // 结果区不该出现。
    expect(view.find('pre.dossier-rendered').exists()).toBe(false)
  })

  it('refuses to run when either path is missing', async () => {
    const { view, calls } = await setup()
    await view.findAll('input[placeholder*="绝对路径"]').at(0)!.setValue(BASELINE)
    await flushPromises()
    await view.findAll('button').find((button) => button.text() === '对比')!.trigger('click')
    await flushPromises()
    expect(calls.diffFiles.length).toBe(0)
  })

  it('offers both modes and explains the difference', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('composite 改痕')
    expect(text).toContain('summary 汇总')
    expect(text).toContain('适合签字')
    expect(text).toContain('两份文件都不动')
  })

  it('does not call ElMessage.error on the happy path', async () => {
    const spy = vi.spyOn(ElMessage, 'error')
    await setup()
    await fill(wrapper!)
    await wrapper!.findAll('button').find((button) => button.text() === '对比')!.trigger('click')
    await flushPromises()
    expect(spy).not.toHaveBeenCalled()
  })
})
