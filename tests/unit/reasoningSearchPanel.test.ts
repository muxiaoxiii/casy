// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest'
import { mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import { nextTick } from 'vue'
import ReasoningSearchPanel from '../../src/modules/files/components/ReasoningSearchPanel.vue'

/**
 * ReasoningSearchPanel 的检索范围初始化与 AI 问答解析。
 *
 * 修前两个缺陷：
 *  1. `watch(() => [props.modelValue, props.caseId], ...)` 不是 immediate，
 *     抽屉在**已经打开**的状态下被挂载时，`selectedFileIds` 停在 []——
 *     检索范围一个都没选上，一按检索就是"请选择需要检索的卷宗文件"，
 *     而选择框看起来是全选的。
 *  2. AI 网关回的不一定是 JSON。裸 `JSON.parse` 抛出的
 *     `SyntaxError: Unexpected token '答' ...` 会原样显示在错误条上。
 */
const h = vi.hoisted(() => {
  const tauriCallSafe = vi.fn(async () => ({ ok: true, data: '[]' }))
  return { tauriCallSafe }
})

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCallSafe: h.tauriCallSafe,
  tauriCall: vi.fn(async () => null),
}))

const FILES = [
  { id: 'f1', fileName: '起诉状.pdf' },
  { id: 'f2', fileName: '证据三.pdf' },
]

function panel(props: Record<string, unknown> = {}) {
  return mount(ReasoningSearchPanel, {
    attachTo: document.body,
    global: { plugins: [ElementPlus] },
    props: { modelValue: true, caseId: 'c1', files: FILES, ...props },
  })
}

type Vm = {
  mode: string
  query: string
  error: string
  answer: { answer: string } | null
  passages: unknown[]
  searched: boolean
  selectedFileIds: string[]
  search: () => Promise<void>
}

/**
 * 写 ref 之后必须 `await nextTick()` 再调 search()。
 *
 * 组件里有两个 watch（一个 immediate、一个 watch([mode, selectedFileIds])），
 * 它们都是 flush:'pre'——往 vm.mode / vm.selectedFileIds 里写值会把 watcher
 * 排进调度队列，在随后第一个 await 处刷新，把 search() 刚写进去的
 * error/answer/searched 全清回初值。测试里先让它们刷完，才不会拿到被擦掉的
 * 结果——这也是组件真实的行为顺序，不是测试在迁就实现。
 */
async function runSearch(view: { vm: unknown }, mode: string, query: string) {
  const vm = view.vm as unknown as Vm
  vm.mode = mode
  vm.query = query
  await nextTick()
  await vm.search()
  return vm
}

afterEach(() => {
  document.body.innerHTML = ''
  vi.clearAllMocks()
})

describe('ReasoningSearchPanel · 检索范围初始化', () => {
  beforeEach(() => {
    h.tauriCallSafe.mockImplementation(async () => ({ ok: true, data: '[]' }))
  })

  it('以"已打开"状态挂载时检索范围就是全部文件', () => {
    const view = panel()
    const vm = view.vm as unknown as { selectedFileIds: string[] }
    expect(vm.selectedFileIds).toEqual(['f1', 'f2'])
    view.unmount()
  })

  it('关闭状态挂载不丢范围，打开后仍然是全部文件', async () => {
    const view = panel({ modelValue: false })
    const vm = view.vm as unknown as { selectedFileIds: string[] }
    // immediate watcher 在关闭状态下也把范围初始化好了。这是有意的：
    // 范围的口径是"这个案件的全部文件"，与抽屉开合无关；而关闭时 el-drawer
    // 根本不渲染，用户看不到这个中间态。真正要防的是打开之后范围是空的。
    expect(vm.selectedFileIds).toEqual(['f1', 'f2'])

    await view.setProps({ modelValue: true })
    expect(vm.selectedFileIds).toEqual(['f1', 'f2'])
    expect(vm.selectedFileIds).not.toEqual([])
    view.unmount()
  })

  it('切换案件时重新预选新案件的文件', async () => {
    const view = panel()
    await view.setProps({
      caseId: 'c2',
      files: [{ id: 'f9', fileName: '答辩状.pdf' }],
    })
    const vm = view.vm as unknown as { selectedFileIds: string[] }
    expect(vm.selectedFileIds).toEqual(['f9'])
    view.unmount()
  })

  it('范围为空时给出可操作的提示，而不是一句空检索', async () => {
    const view = panel({ files: [] })
    const vm = view.vm as unknown as { selectedFileIds: string[] }
    vm.selectedFileIds = []
    const searched = await runSearch(view, 'source', '专利权')
    expect(searched.error).toBe('请选择需要检索的卷宗文件')
    // 不该发出任何 IPC
    expect(h.tauriCallSafe).not.toHaveBeenCalled()
    view.unmount()
  })

  it('超过 200 份时提前拒绝，不要把超限请求发给后端', async () => {
    const many = Array.from({ length: 201 }, (_, i) => ({ id: `f${i}`, fileName: `文件${i}.pdf` }))
    const view = panel({ files: many })
    const searched = await runSearch(view, 'source', '专利权')
    expect(searched.error).toBe('单次最多选择 200 份文档，请缩小范围')
    expect(h.tauriCallSafe).not.toHaveBeenCalled()
    view.unmount()
  })
})

describe('ReasoningSearchPanel · AI 问答解析', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('网关回非 JSON 时给一句人话，不把 SyntaxError 原文摆给用户', async () => {
    h.tauriCallSafe.mockImplementation(async () => ({
      ok: true,
      data: '答：根据本案证据，对方主张不成立。',
    }))
    const view = panel()
    const vm = await runSearch(view, 'answer', '对方的主张是否成立？')

    expect(vm.error).toBe('模型返回的内容无法解析，请重试或改用原文检索')
    // 不能出现原始解析器报错
    expect(vm.error).not.toMatch(/Unexpected token|SyntaxError/)
    view.unmount()
  })

  it('status 不是 success 时提示"没有收到有效回答"', async () => {
    h.tauriCallSafe.mockImplementation(async () => ({
      ok: true,
      data: JSON.stringify({ status: 'error', data: [] }),
    }))
    const view = panel()
    const vm = await runSearch(view, 'answer', '对方的主张是否成立？')
    expect(vm.error).toBe('没有收到有效回答')
    view.unmount()
  })

  it('成功解析出回答与原文依据', async () => {
    h.tauriCallSafe.mockImplementation(async () => ({
      ok: true,
      data: JSON.stringify({
        status: 'success',
        data: [{
          answer: '对方主张不成立。',
          excerpts: [{ source: '起诉状.pdf 第 3 页', quote: '原告请求判令…' }],
        }],
      }),
    }))
    const view = panel()
    const vm = await runSearch(view, 'answer', '对方的主张是否成立？')

    expect(vm.error).toBe('')
    expect(vm.answer?.answer).toBe('对方主张不成立。')
    expect(vm.searched).toBe(true)
    view.unmount()
  })

  it('问答模式下成功检索不显示"没有找到相关原文"空态', async () => {
    h.tauriCallSafe.mockImplementation(async () => ({
      ok: true,
      data: JSON.stringify({
        status: 'success',
        data: [{ answer: '结论如下。', excerpts: [] }],
      }),
    }))
    const view = panel()
    await runSearch(view, 'answer', '对方的主张是否成立？')
    await nextTick()

    expect(document.body.textContent).not.toContain('没有找到相关原文')
    expect(document.body.textContent).toContain('结论如下。')
    view.unmount()
  })
})

describe('ReasoningSearchPanel · 原文检索', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('原文检索失败时错误条可见，而不是显示"0 处命中"', async () => {
    h.tauriCallSafe.mockImplementation(async () => ({ ok: false, error: '索引未建立' }))
    const view = panel()
    const vm = await runSearch(view, 'source', '专利权')

    expect(vm.error).toBe('索引未建立')
    expect(vm.passages).toEqual([])
    view.unmount()
  })

  it('切换模式时清掉上一轮的检索结果与错误', async () => {
    h.tauriCallSafe.mockImplementation(async () => ({ ok: false, error: '索引未建立' }))
    const view = panel()
    const vm = await runSearch(view, 'source', '专利权')
    expect(vm.error).toBe('索引未建立')

    vm.mode = 'answer'
    await nextTick()
    expect(vm.error).toBe('')
    expect(vm.passages).toEqual([])
    expect(vm.answer).toBeNull()
    expect(vm.searched).toBe(false)
    view.unmount()
  })
})
