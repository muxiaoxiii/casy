// @vitest-environment jsdom
/**
 * 知识图谱的空图谱处理。
 *
 * graphLayout.worker.js 在节点数为 0 时直接 return、不发消息，
 * 而 loading 的清掉只委托给 worker 的 onmessage。
 * 于是 `{nodes: [], edges: []}` 会让 loading 永远停在 true，
 * "暂无图谱数据"空态（v-else-if="!loading"）在任何路径下都渲染不出来——
 * 新装用户看到的是一个永久的加载遮罩。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const graphMock = vi.fn(async () => ({ ok: true, data: { nodes: [], edges: [] } }))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    knowledge: { graph: (...args: unknown[]) => graphMock(...(args as [number])) },
  },
}))

// Worker 在 jsdom 里不存在；用一个可控的假 worker 复现"空节点不发消息"这个行为
class FakeWorker {
  static instances: FakeWorker[] = []
  onmessage: ((event: { data: unknown }) => void) | null = null
  onerror: (() => void) | null = null
  terminated = false
  posted: unknown = null
  constructor(_url: URL, _opts?: { type?: string }) { FakeWorker.instances.push(this) }
  postMessage(payload: unknown) {
    this.posted = payload
    const nodes = (payload as { nodes: unknown[] }).nodes
    // 与真实 worker 一致：没有节点就静默返回，不 postMessage
    if (!nodes.length) return
    this.onmessage?.({ data: nodes })
  }
  terminate() { this.terminated = true }
}

let wrapper: ReturnType<typeof mount> | undefined

beforeEach(() => {
  FakeWorker.instances = []
  vi.stubGlobal('Worker', FakeWorker)
  // getElementById 在挂载时用来量宽度
  vi.spyOn(document, 'getElementById').mockReturnValue({ clientWidth: 800 } as HTMLElement)
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  document.body.innerHTML = ''
})

async function render() {
  const mod = await import('../../src/modules/knowledge/views/KnowledgeGraphView.vue')
  wrapper = mount(mod.default, {
    global: {
      stubs: { 'el-button': true, EmptyState: false },
      directives: { loading: () => {} },
    },
  })
  await flushPromises()
  return wrapper
}

describe('KnowledgeGraphView · 空图谱', () => {
  it('没有节点时不会卡在加载遮罩上，并渲染空态', async () => {
    graphMock.mockImplementation(async () => ({ ok: true, data: { nodes: [], edges: [] } }))
    const w = await render()
    await flushPromises()

    const vm = w.vm as unknown as { loading: boolean }
    expect(vm.loading).toBe(false)
    expect(w.find('.graph-empty').exists()).toBe(true)
    expect(w.text()).toContain('暂无图谱数据')
  })

  it('不给空图谱起 worker（起了也不会有消息回来）', async () => {
    graphMock.mockImplementation(async () => ({ ok: true, data: { nodes: [], edges: [] } }))
    await render()
    await flushPromises()
    expect(FakeWorker.instances).toHaveLength(0)
  })

  it('读取失败时给降级横幅而不是空态', async () => {
    graphMock.mockImplementation(async () => ({ ok: false, error: 'CAS-2001|图谱读取失败' }))
    const w = await render()
    await flushPromises()
    expect(w.find('.degrade-banner').exists()).toBe(true)
    expect(w.find('.graph-empty').exists()).toBe(false)
  })

  it('有节点时仍然走 worker 布局并渲染 SVG', async () => {
    graphMock.mockImplementation(async () => ({
      ok: true,
      data: {
        nodes: [{ id: 'k-1', name: '笔记甲', type: 'knowledge', category: 'method' }],
        edges: [],
      },
    }))
    const w = await render()
    await flushPromises()

    expect(FakeWorker.instances).toHaveLength(1)
    expect(FakeWorker.instances[0].terminated).toBe(true)
    expect(w.find('#graph-svg').exists()).toBe(true)
    const vm = w.vm as unknown as { loading: boolean }
    expect(vm.loading).toBe(false)
  })

  it('worker 报错时清空节点并给横幅，不留下 translate(undefined,undefined) 的空 SVG', async () => {
    graphMock.mockImplementation(async () => ({
      ok: true,
      data: {
        nodes: [{ id: 'k-1', name: '笔记甲', type: 'knowledge', category: 'method' }],
        edges: [],
      },
    }))
    const w = await render()
    await flushPromises()
    expect(w.find('#graph-svg').exists()).toBe(true)

    // 模拟布局失败
    FakeWorker.instances[0].onerror?.()
    await flushPromises()

    expect(w.find('#graph-svg').exists()).toBe(false)
    expect(w.find('.degrade-banner').exists()).toBe(true)
  })
})
