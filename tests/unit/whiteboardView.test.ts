// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import WhiteboardView from '../../src/modules/whiteboard/views/WhiteboardView.vue'

/**
 * WhiteboardView 的两处缺陷：
 *
 * 1. **load() 没有 try/catch**。`Promise.all([cases.loadCase(id), tauriCallSafe(...)])`
 *    里 loadCase 走 casyContext.cases.get，而 main.js 是不等
 *    initializePluginSystem() 就 mount 的——窗口期内 casyContext.cases 还是
 *    undefined（Proxy 对缺失服务返回 undefined，不抛），loadCase 抛 TypeError
 *    → 整个 load() 被拒绝 → onMounted 不接 → loading 永真 →
 *    "正在读取白板…"永远停着，而错误条要等 error 才渲染，用户没有任何出口。
 * 2. **一条坏 payload 干掉整页修订记录**（lib/history.ts 里单测覆盖），
 *    以及 dialog 里把故障显示成事实的问题。
 */
const mocks = vi.hoisted(() => ({
  loadCase: vi.fn(),
  tauriCallSafe: vi.fn(),
  promptBox: vi.fn(),
  confirmBox: vi.fn(),
  messageError: vi.fn(),
  messageWarning: vi.fn(),
  messageSuccess: vi.fn(),
}))

vi.mock('../../src/stores/cases', () => ({ useCasesStore: () => ({ loadCase: mocks.loadCase }) }))
vi.mock('../../src/core/tauriBridge', () => ({
  tauriCall: vi.fn(),
  tauriCallSafe: mocks.tauriCallSafe,
}))
vi.mock('vue-router', () => ({
  useRoute: () => ({ params: { caseId: 'c1' }, query: {} }),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}))
vi.mock('element-plus', async (importOriginal) => {
  const actual = await importOriginal<typeof import('element-plus')>()
  return {
    ...actual,
    ElMessageBox: { confirm: mocks.confirmBox, prompt: mocks.promptBox },
    ElMessage: {
      ...actual.ElMessage,
      error: mocks.messageError,
      warning: mocks.messageWarning,
      success: mocks.messageSuccess,
    },
  }
})

const BOARD = { id: 'b1', caseId: 'c1', name: '争议焦点', nodeCount: 3, createdAt: null, updatedAt: null, preview: null }

/** 路由表：list_whiteboards / list_fact_history 各自分派 */
function route(table: Record<string, unknown>) {
  return async (command: string) => (command in table ? table[command] : { ok: true, data: null })
}

let view: ReturnType<typeof mount> | undefined

function render() {
  view = mount(WhiteboardView, {
    attachTo: document.body,
    global: {
      plugins: [ElementPlus],
      // RichCanvas 是真装 react-dom + excaldraw 的，与本页断言无关。
      // 但父级的 flush() 会调 canvas.value.flush()，stub 必须提供它，
      // 否则 create/remove/showHistory 全部在第一步就 TypeError。
      stubs: {
        RichCanvas: {
          name: 'RichCanvas',
          template: '<div class="rich-canvas-stub" />',
          setup: () => ({ flush: async () => true }),
        },
      },
    },
  })
  return view
}

type Vm = {
  loading: boolean
  error: string
  boards: unknown[]
  currentId: string
  load(preferred?: string): Promise<void>
  showHistory(append?: boolean): Promise<void>
}

beforeEach(() => {
  vi.clearAllMocks()
  mocks.loadCase.mockResolvedValue({ ok: true, data: { caseName: '甲公司专利无效案' } })
  mocks.tauriCallSafe.mockImplementation(route({ list_whiteboards: { ok: true, data: [BOARD] } }))
  mocks.confirmBox.mockResolvedValue(undefined)
  mocks.promptBox.mockResolvedValue({ value: '新白板' })
})

afterEach(() => {
  document.body.innerHTML = ''
  view?.unmount()
  view = undefined
})

describe('WhiteboardView · 读取失败有出口', () => {
  it('loadCase 抛异常（插件未初始化）时出错误条并解除 loading，而不是永久"正在读取"', async () => {
    mocks.loadCase.mockImplementation(() => {
      throw new TypeError("Cannot read properties of undefined (reading 'get')")
    })
    const wrapper = render()
    await flushPromises()

    const vm = wrapper.vm as unknown as Vm
    expect(vm.loading, 'loading 必须解除，否则一直停在"正在读取白板…"').toBe(false)
    expect(wrapper.find('.el-alert').exists(), '要有错误条，用户才看得见重试入口').toBe(true)
    expect(wrapper.text()).toContain("Cannot read properties of undefined (reading 'get')")
    expect(wrapper.text()).not.toContain('正在读取白板…')
  })

  it('白板列表读取失败时透出后端原因', async () => {
    mocks.tauriCallSafe.mockImplementation(
      route({ list_whiteboards: { ok: false, error: '白板索引损坏' } }),
    )
    const wrapper = render()
    await flushPromises()
    expect(wrapper.find('.el-alert').text()).toContain('白板索引损坏')
    expect(wrapper.text()).not.toContain('还没有事实白板')
  })

  it('错误条的重试能恢复', async () => {
    mocks.tauriCallSafe.mockImplementationOnce(
      route({ list_whiteboards: { ok: false, error: '读取失败' } }),
    )
    const wrapper = render()
    await flushPromises()
    expect(wrapper.find('.el-alert').text()).toContain('读取失败')

    mocks.tauriCallSafe.mockImplementation(
      route({ list_whiteboards: { ok: true, data: [BOARD] } }),
    )
    await wrapper.find('.el-alert button').trigger('click')
    await flushPromises()
    expect(wrapper.find('.el-alert').exists()).toBe(false)
    expect(wrapper.text()).toContain('争议焦点')
    expect(wrapper.text()).toContain('甲公司专利无效案')
  })
})

describe('WhiteboardView · 修订记录', () => {
  const good = JSON.stringify({ after: { excerpt: '新摘录', sourceTitle: '起诉状' } })
  const bad = '{ 坏 payload'

  it('一条坏 payload 只让自己降级，同页其余记录全部渲染', async () => {
    mocks.tauriCallSafe.mockImplementation(
      route({
        list_whiteboards: { ok: true, data: [BOARD] },
        list_fact_history: {
          ok: true,
          data: [
            { id: 'a', sequence: 1, eventType: 'fact_created', payload: good, createdAt: '2026-11-15 09:00' },
            { id: 'b', sequence: 2, eventType: 'fact_updated', payload: bad, createdAt: '2026-11-15 10:00' },
            { id: 'c', sequence: 3, eventType: 'fact_deleted', payload: good, createdAt: '2026-11-15 11:00' },
          ],
        },
      }),
    )
    const wrapper = render()
    await flushPromises()
    await (wrapper.vm as unknown as Vm).showHistory()
    await flushPromises()

    const entries = document.querySelectorAll('.history-entry')
    expect(entries).toHaveLength(3, '修前一条坏 payload 会让整页 100 条全部消失')
    expect(entries[0].textContent).toContain('新增事实')
    expect(entries[0].textContent).toContain('新摘录')
    expect(entries[1].textContent).toContain('该条记录的详情已损坏')
    expect(entries[2].textContent).toContain('移除事实')
  })

  it('满一页（100 条）时仍显示"加载更早记录"', async () => {
    const rows = Array.from({ length: 100 }, (_, i) => ({
      id: `e${i}`,
      sequence: i + 1,
      eventType: 'fact_updated',
      payload: good,
      createdAt: '2026-11-15 09:00',
    }))
    mocks.tauriCallSafe.mockImplementation(
      route({ list_whiteboards: { ok: true, data: [BOARD] }, list_fact_history: { ok: true, data: rows } }),
    )
    const wrapper = render()
    await flushPromises()
    await (wrapper.vm as unknown as Vm).showHistory()
    await flushPromises()

    expect(document.querySelectorAll('.history-entry')).toHaveLength(100)
    const more = Array.from(document.querySelectorAll('button')).find((b) => b.textContent?.includes('加载更早记录'))
    expect(more, 'historyMore 依赖同一句里的 length===100，不能因为解析失败被跳过').toBeTruthy()
  })

  it('读取失败时不显示"暂无修订记录"', async () => {
    mocks.tauriCallSafe.mockImplementation(
      route({ list_whiteboards: { ok: true, data: [BOARD] }, list_fact_history: { ok: false, error: '审计索引损坏' } }),
    )
    const wrapper = render()
    await flushPromises()
    await (wrapper.vm as unknown as Vm).showHistory()
    await flushPromises()

    expect(mocks.messageError).toHaveBeenCalled()
    const hint = String(mocks.messageError.mock.calls[0][0])
    expect(hint).toContain('审计索引损坏')
    expect(hint).not.toContain('Error:')
    expect(wrapper.text()).not.toContain('暂无修订记录')
  })
})

describe('WhiteboardView · 确认框打不开不能静默', () => {
  it('删除白板：用户取消时不发 IPC', async () => {
    const wrapper = render()
    await flushPromises()
    mocks.confirmBox.mockRejectedValue('cancel')
    mocks.tauriCallSafe.mockClear()

    await (wrapper.vm as unknown as { remove(): Promise<void> }).remove()
    await flushPromises()
    expect(mocks.tauriCallSafe).not.toHaveBeenCalledWith('delete_whiteboard', expect.anything())
  })

  it('删除白板：确认框本身失败时给出提示', async () => {
    const wrapper = render()
    await flushPromises()
    mocks.confirmBox.mockRejectedValue(new Error('boom'))

    await (wrapper.vm as unknown as { remove(): Promise<void> }).remove()
    await flushPromises()
    expect(mocks.messageError).toHaveBeenCalledWith('删除确认未能打开，请重试')
    expect(mocks.tauriCallSafe).not.toHaveBeenCalledWith('delete_whiteboard', expect.anything())
  })

  it('新建白板：输入框打不开时给出提示，而不是什么都不发生', async () => {
    const wrapper = render()
    await flushPromises()
    mocks.promptBox.mockRejectedValue(new Error('boom'))
    mocks.tauriCallSafe.mockClear()

    await (wrapper.vm as unknown as { create(): Promise<void> }).create()
    await flushPromises()
    expect(mocks.messageError).toHaveBeenCalledWith('新建输入框未能打开，请重试')
    expect(mocks.tauriCallSafe).not.toHaveBeenCalledWith('create_whiteboard', expect.anything())
  })

  it('新建白板：用户取消时不发 IPC', async () => {
    const wrapper = render()
    await flushPromises()
    mocks.promptBox.mockRejectedValue('cancel')
    mocks.tauriCallSafe.mockClear()

    await (wrapper.vm as unknown as { create(): Promise<void> }).create()
    await flushPromises()
    expect(mocks.tauriCallSafe).not.toHaveBeenCalledWith('create_whiteboard', expect.anything())
    expect(mocks.messageError).not.toHaveBeenCalled()
  })
})
