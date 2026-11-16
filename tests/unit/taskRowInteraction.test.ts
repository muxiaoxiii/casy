// @vitest-environment jsdom
/**
 * TaskRow 的三条硬边界。
 *
 * 1. **行主体的回车/空格必须带 `isComposing` 守卫。** 合成期间这两个键是输入法
 *    在确认候选字，不是"打开这一行"。今天行内没有可编辑节点所以是潜伏缺陷，
 *    但 `.task-content` 一旦加进行内编辑就会立刻变成"选完字行被打开了"。
 * 2. **展开钮必须是真 button。** 原来是裸 `<span>` + @click：键盘到不了，
 *    全局 focus-visible 环（workspace.css 那条选择器只覆盖 button/a/input/[tabindex]）也不吃它。
 * 3. **完成对勾不许写死 #ffffff。** 它画在 `--c-success` 的填充上，而暗色主题的
 *    success 是亮色（docket-dark #83d3ae / solarized-dark #A2B62D / dark #5E9E80），
 *    白对勾只有 1.8~3.2:1——整行唯一的"已完成"记号几乎看不见。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import TaskRow from '../../src/modules/tasks/components/TaskRow.vue'

const calls = vi.hoisted(() => ({ recurrenceSkips: vi.fn() }))
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: { tasks: { recurrenceSkips: calls.recurrenceSkips } },
}))

const TASK = {
  id: 't1',
  taskName: '核对公证书原件',
  completed: 0,
  taskType: 'action',
  startBucket: 'today',
  caseId: 'c1',
  dueDate: '2026-09-30',
}

let wrapper: VueWrapper | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
})

async function setup(task: Record<string, unknown> = TASK, props: Record<string, unknown> = {}) {
  calls.recurrenceSkips.mockResolvedValue({ ok: true, data: [] })
  wrapper = mount(TaskRow, {
    props: { task: task as never, resolveCaseName: () => '合成侵权案', resolveAreaName: () => '诉讼', ...props },
    global: { plugins: [ElementPlus], stubs: { DeadlineChip: true } },
  })
  await flushPromises()
  return wrapper
}

describe('TaskRow 交互边界', () => {
  it('does not open the row when Enter is confirming an IME candidate', async () => {
    const w = await setup()
    await w.get('.task-content').trigger('keydown.enter', { isComposing: true })
    expect(w.emitted('open')).toBeUndefined()
    // 非合成期照旧打开
    await w.get('.task-content').trigger('keydown.enter', { isComposing: false })
    expect(w.emitted('open')).toHaveLength(1)
  })

  it('does not open the row when Space is confirming an IME candidate', async () => {
    const w = await setup()
    await w.get('.task-content').trigger('keydown.space', { isComposing: true })
    expect(w.emitted('open')).toBeUndefined()
  })

  it('exposes the subtask toggle as a real button with aria-expanded', async () => {
    const w = await setup(TASK, { hasChildren: true, expanded: false })
    const twistie = w.get('.twistie')
    expect(twistie.element.tagName).toBe('BUTTON')
    expect(twistie.attributes('aria-expanded')).toBe('false')
    await twistie.trigger('click')
    expect(w.emitted('toggle-expand')).toHaveLength(1)
  })

  it('draws the completion check with a theme-aware contrast token, not #ffffff', async () => {
    const w = await setup({ ...TASK, completed: 1 })
    const color = w.get('.task-check .el-icon').attributes('style') || ''
    // 模板没写死 color 时样式来自 <style>，这里只断言**没有**把 #ffffff 写进行内
    expect(color).not.toContain('#ffffff')
    expect(color).not.toContain('white')
  })
})
