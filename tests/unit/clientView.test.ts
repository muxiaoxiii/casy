// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ClientView from '../../src/modules/clients/views/ClientView.vue'
const mocks = vi.hoisted(() => ({ stats: vi.fn(), list: vi.fn() }))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: { cases: mocks } }))
vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
let view: ReturnType<typeof mount>
function render() {
  view = mount(ClientView, { global: { directives: { loading: () => {} }, stubs: {
    'el-button': { template: '<button><slot/></button>' },
    'el-alert': { props: ['title'], template: '<aside role="alert">{{ title }}<slot/></aside>' },
    'el-input': true, 'el-icon': true, 'el-pagination': true,
  } } })
  return view
}
beforeEach(() => {
  vi.resetAllMocks()
  mocks.stats.mockResolvedValue({ ok: true, data: { byClient: [{ client: '甲公司', count: 1 }, { client: '乙公司', count: 1 }] } })
  mocks.list.mockResolvedValue({ ok: true, data: { items: [], total: 0 } })
})
afterEach(() => view?.unmount())
describe('client load recovery', () => {
  it('does not display empty customers on a failed summary and retries', async () => {
    mocks.stats.mockRejectedValueOnce(new Error('网络中断'))
    render(); await flushPromises()
    expect(view.find('[role="alert"]').text()).toContain('网络中断')
    expect(view.text()).not.toContain('暂无关联客户')
    expect(view.text()).not.toContain('暂无客户案件')
    await view.find('[role="alert"] button').trigger('click'); await flushPromises()
    expect(view.findAll('.client-item')).toHaveLength(2)
    expect(view.find('[role="alert"]').exists()).toBe(false)
  })
  it('recovers from rejected detail reads without bogus counts', async () => {
    mocks.list.mockRejectedValueOnce(new Error('读取失败'))
    render(); await flushPromises()
    expect(view.find('.detail-header').text()).toContain('暂不可用')
    await view.find('[role="alert"] button').trigger('click'); await flushPromises()
    expect(view.find('.detail-header').text()).toContain('0 件案件')
    expect(view.text()).toContain('该客户暂无关联案件')
  })
  it('ignores older responses after selecting another customer', async () => {
    let first!: (value: unknown) => void
    mocks.list.mockImplementationOnce(() => new Promise(resolve => { first = resolve }))
    render(); await flushPromises()
    mocks.list.mockResolvedValueOnce({ ok: true, data: { items: [{ id: 'b', caseName: '乙案' }], total: 1 } })
    await view.findAll('.client-item')[1].trigger('click'); await flushPromises()
    first({ ok: true, data: { items: [{ id: 'a', caseName: '甲案' }], total: 1 } }); await flushPromises()
    expect(view.find('.case-list').text()).toContain('乙案')
    expect(view.find('.case-list').text()).not.toContain('甲案')
  })
})

type ClientVm = { page: number; loadCases(): Promise<void>; selectClient(name: string): Promise<void> }

/**
 * 修前 loadCases 一进来就 `clientCases = []; total = 0`。el-pagination 的
 * current-change 走的也是这个函数，于是每次翻页：列表整块消失、分页器因为
 * `v-if="total > 20"` 一起卸载、数据回来再闪回来；请求失败则原来那一页也丢了。
 */
describe('client pagination', () => {
  it('翻页在途时列表不清空，请求失败也保得住原来那一页', async () => {
    mocks.list.mockResolvedValueOnce({ ok: true, data: { items: [{ id: 'a', caseName: '甲案' }], total: 45 } })
    render(); await flushPromises()
    expect(view.find('.case-list').text()).toContain('甲案')

    let release!: (value: unknown) => void
    mocks.list.mockImplementationOnce(() => new Promise(resolve => { release = resolve }))
    const vm = view.vm as unknown as ClientVm
    vm.page = 2
    void vm.loadCases()
    await flushPromises()
    expect(view.find('.case-list').text()).toContain('甲案', '翻页在途时列表不许整块消失')

    release({ ok: false, error: '读取失败' })
    await flushPromises()
    expect(view.find('.case-list').text()).toContain('甲案', '翻页失败也不能把原来那一页吞掉')
    expect(view.find('[role="alert"]').text()).toContain('读取失败')
  })

  it('换客户时才清空：新客户名底下不能挂着上一个客户的案件', async () => {
    mocks.list.mockResolvedValue({ ok: true, data: { items: [{ id: 'a', caseName: '甲案' }], total: 1 } })
    render(); await flushPromises()
    expect(view.find('.case-list').text()).toContain('甲案')

    let release!: (value: unknown) => void
    mocks.list.mockImplementationOnce(() => new Promise(resolve => { release = resolve }))
    await view.findAll('.client-item')[1].trigger('click')
    await flushPromises()

    expect(view.find('.detail-header').text()).toContain('乙公司')
    expect(view.find('.case-list').text()).not.toContain('甲案', '换客户的在途期间不能显示上一个客户的案件')

    release({ ok: true, data: { items: [], total: 0 } })
    await flushPromises()
    expect(view.find('.case-list').text()).not.toContain('甲案')
  })

  it('读取失败时不显示"该客户暂无关联案件"——那是把故障说成事实', async () => {
    mocks.list.mockResolvedValue({ ok: false, error: '读取失败' })
    render(); await flushPromises()
    expect(view.text()).toContain('读取失败')
    expect(view.text()).not.toContain('该客户暂无关联案件')
  })
})

describe('client error copy', () => {
  it('汇总失败时错误标题不带 "Error: " 前缀', async () => {
    mocks.stats.mockRejectedValueOnce(new Error('网络中断'))
    render(); await flushPromises()
    const alert = view.find('[role="alert"]').text()
    expect(alert.startsWith('网络中断'), alert).toBe(true)
    expect(alert).not.toContain('Error:')
  })

  it('详情失败时错误标题不带 "Error: " 前缀', async () => {
    mocks.list.mockRejectedValueOnce(new Error('读取失败'))
    render(); await flushPromises()
    const alert = view.find('[role="alert"]').text()
    expect(alert.startsWith('读取失败'), alert).toBe(true)
    expect(alert).not.toContain('Error:')
  })
})
