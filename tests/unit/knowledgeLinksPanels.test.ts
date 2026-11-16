// @vitest-environment jsdom
/**
 * 双链面板（KnowledgeRelationsPanel）的失败与竞态。
 *
 * 原来的 load()：
 *   `outgoing.value = result.ok && Array.isArray(result.data) ? ... : []`
 * 失败时静默变成空列表，模板随后渲染"在正文输入 [[笔记标题]]，或手动添加关联。"
 * ——一次读取失败和"这条笔记没有双链"在界面上完全同形，用户会以为自己的
 * wiki 链接没生效。同时没有请求序号守卫，快速切换笔记时旧响应会后落地。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const linksFor = vi.fn(async () => ({ ok: true, data: [] as Array<Record<string, unknown>> }))
const backlinks = vi.fn(async () => ({ ok: true, data: [] as Array<Record<string, unknown>> }))

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCallSafe: vi.fn(async (command: string, args: Record<string, unknown>) =>
    command === 'list_links_for' ? linksFor(args) : backlinks(args),
  ),
  tauriCall: vi.fn(async (command: string) => (command === 'get_backlinks' ? [] : [])),
}))

// BacklinksPanel 自己走 tauriCall（失败返回 null），这里单独打桩
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: { on: () => () => {} },
}))

import KnowledgeRelationsPanel from '../../src/modules/knowledge/components/KnowledgeRelationsPanel.vue'
import BacklinksPanel from '../../src/modules/knowledge/components/BacklinksPanel.vue'

let wrapper: ReturnType<typeof mount> | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
})

beforeEach(() => {
  linksFor.mockImplementation(async () => ({ ok: true, data: [] }))
  backlinks.mockImplementation(async () => ({ ok: true, data: [] }))
})

// el-button 不能桩成 true——stub:true 不渲染默认插槽，重试按钮就点不到
const buttonStub = { template: '<button class="btn-stub" @click="$emit(\'click\')"><slot/></button>', emits: ['click'] }

const stub = {
  'el-select': true,
  'el-option': true,
  'el-button': buttonStub,
  'el-icon': true,
  'el-alert': { template: '<div class="alert-stub">{{ title }}<slot/></div>', props: ['title', 'type', 'closable'] },
  'el-tag': true,
}
const globalOpts = { stubs: stub, directives: { loading: () => {} } }

const note = { id: 'k1', title: '甲', blockType: 'page' }

describe('KnowledgeRelationsPanel · 读取失败', () => {
  it('失败时给出错误与重试，而不是渲染成"没有关联"', async () => {
    linksFor.mockImplementation(async () => ({ ok: false, error: 'CAS-2001|双链服务不可用' }))
    wrapper = mount(KnowledgeRelationsPanel, { props: { note, notes: [note] }, global: globalOpts })
    await flushPromises()

    expect(wrapper.find('.alert-stub').exists()).toBe(true)
    expect(wrapper.text()).toContain('双链服务不可用')
    // 关键：不能再显示那句"没有关联"的引导语
    expect(wrapper.text()).not.toContain('在正文输入')
  })

  it('重试成功后错误消失并列出关联', async () => {
    linksFor.mockImplementation(async () => ({ ok: false, error: 'CAS-2001|临时故障' }))
    wrapper = mount(KnowledgeRelationsPanel, { props: { note, notes: [note] }, global: globalOpts })
    await flushPromises()
    expect(wrapper.find('.alert-stub').exists()).toBe(true)

    linksFor.mockImplementation(async () => ({
      ok: true,
      data: [{ id: 'l1', sourceType: 'knowledge', sourceId: 'k1', targetType: 'knowledge', targetId: 'k2', anchor: 'wiki:乙', label: '乙', createdAt: null, targetTitle: '乙' }],
    }))
    await wrapper.find('.alert-stub .btn-stub').trigger('click')
    await flushPromises()

    expect(wrapper.find('.alert-stub').exists()).toBe(false)
    expect(wrapper.findAll('.relation-item')).toHaveLength(1)
    expect(wrapper.text()).toContain('乙')
  })

  it('切换笔记时丢弃旧响应（快速切换不串数据）', async () => {
    let resolveFirst: (v: unknown) => void = () => {}
    linksFor.mockImplementationOnce(() => new Promise((r) => { resolveFirst = r as never }))
    wrapper = mount(KnowledgeRelationsPanel, { props: { note, notes: [note] }, global: globalOpts })
    await flushPromises()

    // 第一条还在飞，就切到第二篇笔记
    linksFor.mockImplementation(async () => ({ ok: true, data: [] }))
    await wrapper.setProps({ note: { id: 'k2', title: '乙', blockType: 'page' } })
    await flushPromises()

    // 迟到的第一条响应不得覆盖
    resolveFirst({ ok: true, data: [{ id: 'stale', sourceType: 'knowledge', sourceId: 'k1', targetType: 'knowledge', targetId: 'kX', anchor: null, label: '旧响应', createdAt: null, targetTitle: '旧响应' }] })
    await flushPromises()

    expect(wrapper.text()).not.toContain('旧响应')
  })
})

describe('BacklinksPanel · targetId 变为空', () => {
  it('targetId 清空时立即清空反链并解除 loading，迟到的响应也不得回填', async () => {
    let resolveInFlight: (v: unknown) => void = () => {}
    const { tauriCall } = await import('../../src/core/tauriBridge')
    vi.mocked(tauriCall).mockImplementationOnce(() => new Promise((r) => { resolveInFlight = r as never }) as never)

    wrapper = mount(BacklinksPanel, {
      props: { targetType: 'knowledge', targetId: 'k1' },
      global: {
        stubs: {
          'el-icon': true,
          'el-tag': true,
          'el-button': buttonStub,
          EmptyState: { template: '<div class="empty-stub"><slot/></div>' },
        },
        directives: { loading: () => {} },
      },
    })
    await flushPromises()

    // 删掉当前笔记 / 案件筛选把它排除 → targetId 变 null
    await wrapper.setProps({ targetId: null })
    await flushPromises()

    const vm = wrapper.vm as unknown as { loading: boolean; backlinks: unknown[] }
    expect(vm.loading).toBe(false)
    expect(vm.backlinks).toEqual([])

    // 迟到的响应不得把已删笔记的反链又填回来
    resolveInFlight([{ id: 'late', sourceType: 'knowledge', sourceId: 'other', targetType: 'knowledge', targetId: 'k1', anchor: null, label: '迟到的反链', createdAt: null, targetTitle: '迟到的反链' }])
    await flushPromises()
    expect(vm.backlinks).toEqual([])
    expect(wrapper.text()).not.toContain('迟到的反链')
  })

  it('读取失败（tauriCall 返回 null）时报错并可重试，不渲染成"暂无引用"', async () => {
    const { tauriCall } = await import('../../src/core/tauriBridge')
    vi.mocked(tauriCall).mockImplementation(async () => null as never)

    wrapper = mount(BacklinksPanel, {
      props: { targetType: 'knowledge', targetId: 'k1' },
      global: {
        stubs: {
          'el-icon': true,
          'el-tag': true,
          'el-button': buttonStub,
          EmptyState: { template: '<div class="empty-stub"><slot/></div>' },
          'el-alert': { template: '<div class="alert-stub">{{ title }}<slot/></div>', props: ['title', 'type', 'closable'] },
        },
        directives: { loading: () => {} },
      },
    })
    await flushPromises()

    expect(wrapper.find('.alert-stub').exists()).toBe(true)
    expect(wrapper.text()).toContain('反链读取失败')
    expect(wrapper.find('.empty-stub').exists()).toBe(false)

    vi.mocked(tauriCall).mockImplementation(async () => [{ id: 'b1', sourceType: 'knowledge', sourceId: 'k9', targetType: 'knowledge', targetId: 'k1', anchor: null, label: '笔记玖', createdAt: null, targetTitle: '笔记玖' }] as never)
    await wrapper.find('.alert-stub .btn-stub').trigger('click')
    await flushPromises()

    expect(wrapper.find('.alert-stub').exists()).toBe(false)
    expect(wrapper.text()).toContain('笔记玖')
  })
})
