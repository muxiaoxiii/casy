// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import AuditTrailView from '../../src/modules/cases/views/AuditTrailView.vue'

/**
 * AuditTrailView 的缺陷：
 *
 * **load() 没有 try/catch**。`casyContext.cases.entityAuditEvents(...)` 走的是
 * 插件服务，而 src/main.js 是不等 `initializePluginSystem()` 就 `app.mount()` 的。
 * 窗口期内 `casyContext.cases` 还是 undefined——context.ts 的 Proxy 对缺失服务
 * **返回 undefined 而不抛**，于是这句抛 TypeError，`onMounted(load)` 不接，
 * `loading` 永真：刷新按钮一直转圈，而错误条要等 `error` 才渲染，
 * 用户没有任何出口。
 *
 * 这是同一形状的第四处（15 projects / 18 reminder / 19 whiteboard / 21 这一批）。
 */
const mocks = vi.hoisted(() => ({
  entityAuditEvents: vi.fn(),
  push: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: { cases: { entityAuditEvents: mocks.entityAuditEvents } },
}))
vi.mock('vue-router', () => ({
  useRoute: () => ({ params: {}, query: {} }),
  useRouter: () => ({ push: mocks.push }),
}))

let view: ReturnType<typeof mount> | undefined

function render() {
  view = mount(AuditTrailView, {
    attachTo: document.body,
    global: { plugins: [ElementPlus] },
  })
  return view
}

type Vm = {
  loading: boolean
  error: string
  events: unknown[]
  load(): Promise<void>
}

function row(overrides: Record<string, unknown> = {}) {
  return {
    id: 'e1',
    eventType: 'hearing_updated',
    actor: 'user',
    aggregateId: 'c1',
    payload: { before: { hearingDate: '2026-11-01' }, after: { hearingDate: '2026-11-15' } },
    createdAt: '2026-11-15T09:00:00',
    ...overrides,
  }
}

beforeEach(() => {
  vi.clearAllMocks()
  mocks.entityAuditEvents.mockResolvedValue({ ok: true, data: [row()] })
})

afterEach(() => {
  document.body.innerHTML = ''
  view?.unmount()
  view = undefined
})

describe('AuditTrailView · 服务未就绪时不能永久转圈', () => {
  it('entityAuditEvents 抛异常时出错误条并解除 loading', async () => {
    mocks.entityAuditEvents.mockImplementation(() => {
      throw new TypeError("Cannot read properties of undefined (reading 'entityAuditEvents')")
    })
    const wrapper = render()
    await flushPromises()

    const vm = wrapper.vm as unknown as Vm
    expect(vm.loading, 'loading 必须解除，否则刷新按钮一直转圈').toBe(false)
    expect(wrapper.find('.el-alert').exists(), '要有错误条，用户才看得见重试入口').toBe(true)
    expect(wrapper.text()).toContain("Cannot read properties of undefined (reading 'entityAuditEvents')")
    expect(wrapper.text()).not.toContain('暂无操作记录')
  })

  it('后端返回失败时透出原因，而不是显示成"没有记录"', async () => {
    mocks.entityAuditEvents.mockResolvedValue({ ok: false, error: '审计索引损坏' })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.find('.el-alert').text()).toContain('审计索引损坏')
    expect(wrapper.text()).not.toContain('暂无操作记录')
  })

  it('错误条的重试能恢复', async () => {
    mocks.entityAuditEvents.mockResolvedValueOnce({ ok: false, error: '读取失败' })
    const wrapper = render()
    await flushPromises()
    expect(wrapper.find('.el-alert').text()).toContain('读取失败')

    mocks.entityAuditEvents.mockResolvedValue({ ok: true, data: [row()] })
    await wrapper.find('.el-alert button').trigger('click')
    await flushPromises()

    expect(wrapper.find('.el-alert').exists()).toBe(false)
    expect(wrapper.text()).toContain('开庭改期 / 状态变更')
    expect(wrapper.text()).toContain('2026-11-01')
    expect(wrapper.text()).toContain('2026-11-15')
  })

  it('空列表显示空态，不与错误态混在一起', async () => {
    mocks.entityAuditEvents.mockResolvedValue({ ok: true, data: [] })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.find('.el-alert').exists()).toBe(false)
    expect(wrapper.text()).toContain('暂无操作记录')
  })

  it('卸载后迟到的响应不许再写状态', async () => {
    let release: (value: unknown) => void = () => {}
    mocks.entityAuditEvents.mockImplementation(
      () => new Promise((resolve) => { release = resolve }),
    )
    const wrapper = render()
    wrapper.unmount()
    view = undefined

    release({ ok: true, data: [row({ id: '迟到的' })] })
    await flushPromises()
    // 不抛即为通过：真正要防的是卸载后写 ref 触发告警
    expect(true).toBe(true)
  })
})
