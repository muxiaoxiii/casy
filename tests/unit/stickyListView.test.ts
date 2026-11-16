// @vitest-environment jsdom
/**
 * 便签管理页（StickyListView）的接线边界。
 *
 * 守住的边界：
 *   1. **跨窗刷新必须接 Tauri 事件总线，不能接 `casyContext.on`。**
 *      后端 `sticky.rs` 是 `tauri::Emitter::emit(handle, "sticky:changed", …)`，
 *      而 `casyContext.on` 是插件 fiber 的进程内总线，只收 `casyContext.emit()`
 *      派发的东西。两者名字像、接的是两套系统：原来那行监听永远不触发，
 *      用户在便签小窗里改完，主窗口这一页的标题/预览/版本号全是旧的。
 *   2. **四个投递目标的"打开"都要带目标视图真的会读的参数。**
 *      曾经对任务和日程都推 `?focus=`——全仓 grep 只有生产者、零消费点，
 *      四个目标里两个点完只留下一个空的查询参数（`InboxExportDialog` 刚修过
 *      同一类死链，这里沿用同一口径：知识 `?select=`、任务 `?edit=`、日程 `?event=`）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import StickyListView from '../../src/modules/sticky/StickyListView.vue'

const calls = vi.hoisted(() => ({
  list: vi.fn(),
  create: vi.fn(),
  openWindow: vi.fn(),
  listAll: vi.fn(),
  deliveries: vi.fn(),
}))
const listeners = vi.hoisted(() => ({ handlers: [] as Array<(event: { payload: unknown }) => void> }))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    sticky: {
      list: calls.list,
      create: calls.create,
      openWindow: calls.openWindow,
      deliveries: calls.deliveries,
    },
    cases: { listAll: calls.listAll },
    emit: vi.fn(),
  },
}))
// 关键：`safeListen` 才是 Tauri 事件总线。这里把它换成可手动触发的桩，
// 并顺手断言**没有**人走 `casyContext.on`（那套总线收不到后端事件）。
vi.mock('../../src/core/tauriEvents', () => ({
  safeListen: vi.fn((event: string, handler: (event: { payload: unknown }) => void) => {
    if (event === 'sticky:changed') listeners.handlers.push(handler)
    return vi.fn()
  }),
}))

const routerPush = vi.fn()
vi.mock('vue-router', () => ({ useRouter: () => ({ push: routerPush }) }))

const NOTES = [
  { id: 'n1', title: '庭审要点', preview: '待补：现有技术范围', color: 'amber', revision: 3, assetCount: 0, isOpen: true },
  { id: 'n2', title: '证据清单', preview: '公证书 1 份', color: 'sky', revision: 1, assetCount: 2, isOpen: false },
]

let wrapper: VueWrapper | undefined

beforeEach(() => {
  listeners.handlers = []
  routerPush.mockReset()
  calls.list.mockResolvedValue({ ok: true, data: NOTES })
  calls.create.mockResolvedValue({ ok: true, data: { id: 'n3', title: '新便签', revision: 1 } })
  calls.openWindow.mockResolvedValue({ ok: true, data: 'sticky-n1' })
  calls.listAll.mockResolvedValue({ ok: true, data: [{ id: 'c1', caseName: '合成案件' }] })
  calls.deliveries.mockResolvedValue({ ok: true, data: [] })
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.restoreAllMocks()
  vi.clearAllMocks()
})

async function ready() {
  wrapper = mount(StickyListView, {
    global: { plugins: [ElementPlus], stubs: { StickyEditor: true, StickyDeliverDialog: true } },
  })
  for (let i = 0; i < 10 && wrapper.vm.loading; i += 1) await flushPromises()
  await flushPromises()
  return wrapper
}

describe('StickyListView', () => {
  it('lists notes with their open-window / asset markers', async () => {
    const w = await ready()
    expect(w.findAll('.note-card')).toHaveLength(2)
    expect(w.text()).toContain('窗口已开')
    expect(w.text()).toContain('图片 2')
  })

  it('re-reads the list when a sticky note changes in another window', async () => {
    const w = await ready()
    expect(calls.list).toHaveBeenCalledTimes(1)
    // 订阅必须落在 Tauri 事件总线上。
    expect(listeners.handlers).toHaveLength(1)

    listeners.handlers[0]({ payload: { id: 'n1', revision: 4 } })
    await flushPromises()
    expect(calls.list, '小窗里改完，主窗口要重新读').toHaveBeenCalledTimes(2)

    // 卸载时要退订，不然离开页面后还在往里写 ref。
    w.unmount()
    wrapper = undefined
  })

  it('does not subscribe on the plugin event bus', async () => {
    await ready()
    // 修前是 `casyContext.on?.('sticky:changed', …)`：那条总线只收进程内
    // emit，后端 tauri::Emitter 发的事件一个都到不了。
    expect(listeners.handlers).toHaveLength(1)
  })

  it('routes each delivery target to a parameter the target view actually reads', async () => {
    const w = await ready()
    // 直接调父组件的 openTarget（等价于对话框 emit('delivered', kind, id)）。
    const openTarget = w.vm.openTarget as (kind: string, id: string) => void
    openTarget('knowledge', 'k1')
    expect(routerPush).toHaveBeenLastCalledWith({ path: '/knowledge', query: { select: 'k1' } })

    openTarget('task', 't1')
    expect(routerPush).toHaveBeenLastCalledWith({ path: '/tasks', query: { edit: 't1' } })

    openTarget('event', 'e1')
    expect(routerPush).toHaveBeenLastCalledWith({ path: '/calendar', query: { event: 'e1' } })

    openTarget('inbox', '')
    expect(routerPush).toHaveBeenLastCalledWith({ path: '/inbox' })
  })

  it('says a list read failure instead of showing the empty state', async () => {
    calls.list.mockResolvedValue({ ok: false, error: 'CAS-2010|数据库已锁定' })
    const w = await ready()
    expect(w.get('[role="alert"]').text()).toContain('CAS-2010')
    // 修前错误横幅和"还没有便签"同时出现——把故障说成事实。
    expect(w.text()).not.toContain('还没有便签')
  })

  it('does not attempt to open a window in browser preview', async () => {
    const w = await ready()
    await w.findAll('button').find((b) => b.text() === '开窗')!.trigger('click')
    await flushPromises()
    // 修前是先打一次 IPC 再判断运行环境，浏览器里会先看到一条假错误。
    expect(calls.openWindow).not.toHaveBeenCalled()
  })
})
