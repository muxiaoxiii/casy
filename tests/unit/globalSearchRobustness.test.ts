// @vitest-environment jsdom
/**
 * ⌘K 全局搜索面板 —— 本模块修的三处。
 *
 * 1. **Enter 不能在输入法组合期触发 choose()**（P2）。修前 onKeydown 的 Enter 分支
 *    没有 isComposing 守卫，整个文件也没有 compositionstart/end。这是一个中文应用、
 *    这个输入框的主要用途就是中文检索：按 Enter 上词时 e.preventDefault() + choose()
 *    同时执行——面板关掉，用户被带到 activeIndex 指向的那条结果上，而他们还在打字。
 *
 * 2. **searchError 永不复位**（P2）。修前 scheduleSearch 清了 loading / semanticLoading /
 *    semanticWarning / semanticStatus / results，唯独不清 searchError；runSearch 的
 *    `if (!text) return` 又发生在 `searchError.value = ''` 之前。于是一次检索失败后，
 *    把输入清空、或关掉面板再打开，红色"检索失败"横幅都还挂在空态上方，
 *    用户没有任何办法消除它。
 *
 * 3. **服务解析失败时面板永久停在"搜索中…"**（P1）。修前 runSearch 没有 try/catch，
 *    而 `loading.value = true` 设在那个 Promise.all 数组字面量之前——数组字面量是
 *    **立即求值**的，casyContext.tasks 等任一服务属性是 undefined 时（插件 Proxy 的
 *    get 落到底层 Reflect.get → undefined，不是抛错），读 .searchTasks 就是一次同步
 *    TypeError。runSearch 是 async，于是它变成一个 rejected promise，而两个调用点都
 *    把它丢掉（`void runSearch(...)` 和重试按钮的 @click）。loading 刚被置 true、
 *    没有任何东西会清掉它：面板永远转圈，只有关掉再打开才恢复。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const { globalSearch, searchTasks, searchCases, searchIndex, listProjects, push } = vi.hoisted(() => ({
  globalSearch: vi.fn(),
  searchTasks: vi.fn(),
  searchCases: vi.fn(),
  searchIndex: vi.fn(),
  listProjects: vi.fn(),
  push: vi.fn(),
}))

/** 服务解析失败的形状：属性存在但一读就抛（模拟 casyContext.<svc> 为 undefined） */
const broken = { get searchTasks(): never { throw new TypeError("Cannot read properties of undefined (reading 'searchTasks')") } }

let brokenTasks = false

vi.mock('vue-router', () => ({
  useRouter: () => ({ push }),
  useRoute: () => ({ query: {} }),
}))

// 真 vue-router 的 push 返回 Promise，GlobalSearch 的 choose() 上面挂着 .catch。
// 裸 vi.fn() 返回 undefined，.catch 会炸成一个与本测试无关的 unhandled error。
beforeEach(() => { push.mockImplementation(async () => undefined) })

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCallSafe: vi.fn(async (command: string) => {
    if (command === 'global_search') return globalSearch()
    return { ok: true, data: [] }
  }),
  tauriCall: vi.fn(async () => []),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    get tasks(): unknown { return brokenTasks ? broken : { searchTasks } },
    cases: { search: searchCases },
    knowledge: { searchIndex },
    projects: { list: listProjects },
  },
}))

import GlobalSearch from '../../src/components/GlobalSearch.vue'

let wrapper: ReturnType<typeof mount> | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  brokenTasks = false
  vi.clearAllMocks()
})

beforeEach(() => {
  globalSearch.mockImplementation(async () => ({ ok: true, data: [] }))
  searchTasks.mockImplementation(async () => ({ ok: true, data: [] }))
  searchCases.mockImplementation(async () => ({ ok: true, data: [] }))
  searchIndex.mockImplementation(async () => ({
    ok: true,
    data: { results: [], semanticStatus: 'disabled', warning: null },
  }))
  listProjects.mockImplementation(async () => ({ ok: true, data: [] }))
})

const stubs = {
  teleport: true,
  transition: true,
  'el-icon': true,
  'el-radio-group': true,
  'el-radio-button': true,
  'el-button': true,
  EmptyState: { template: '<div class="empty-stub"><slot/></div>' },
}

function mountPanel() {
  return mount(GlobalSearch, {
    props: { modelValue: true },
    global: { stubs },
  })
}

async function runQuery(text: string) {
  const input = wrapper!.find('input.cmdk-input')
  await input.setValue(text)
  await new Promise(r => setTimeout(r, 260))
  await flushPromises()
}

describe('GlobalSearch · 输入法组合期不许抢 Enter', () => {
  it('does not navigate while an IME composition is in progress', async () => {
    globalSearch.mockImplementation(async () => ({
      ok: true,
      data: [{ id: 't-1', title: '提交答辩状', itemType: 'file', snippet: '', caseId: 'c-1' }],
    }))
    searchTasks.mockImplementation(async () => ({
      ok: true,
      data: [{ id: 't-1', taskName: '提交答辩状', dueDate: null, completed: false }],
    }))
    const w = mountPanel()
    wrapper = w
    await runQuery('提交')

    const input = w.find('input.cmdk-input')
    // 组合期：isComposing=true。修前这里直接 choose() —— 面板关掉 + 跳转。
    await input.trigger('keydown', { key: 'Enter', isComposing: true })
    await flushPromises()

    expect(push, 'IME 上词时不许跳转').not.toHaveBeenCalled()
    expect(w.vm.visible, 'IME 上词时面板不许被关掉').toBe(true)

    // 组合结束后同一个键要照常生效
    await input.trigger('keydown', { key: 'Enter', isComposing: false })
    await flushPromises()
    expect(push).toHaveBeenCalledTimes(1)
  })
})

describe('GlobalSearch · searchError 必须能消失', () => {
  it('clears the error banner when the query is emptied and when the panel reopens', async () => {
    searchTasks.mockImplementation(async () => ({ ok: false, error: '任务检索服务异常' }))
    const w = mountPanel()
    wrapper = w
    await runQuery('侵权')
    await flushPromises()
    expect(w.text()).toContain('检索失败')

    // 修前：清空输入后横幅还挂在空态上方
    await w.find('input.cmdk-input').setValue('')
    await flushPromises()
    expect(w.text(), '清空输入后错误横幅必须消失').not.toContain('检索失败')

    // 修前：关掉面板再打开，横幅还在
    await runQuery('侵权')
    await flushPromises()
    expect(w.text()).toContain('检索失败')
    await w.setProps({ modelValue: false })
    await flushPromises()
    await w.setProps({ modelValue: true })
    await flushPromises()
    expect(w.text(), '重新打开面板后错误横幅必须消失').not.toContain('检索失败')
  })
})

describe('GlobalSearch · 服务解析失败不许让面板永久转圈', () => {
  it('surfaces the failure and clears the spinner', async () => {
    brokenTasks = true
    const w = mountPanel()
    wrapper = w
    // 修前：loading 在 Promise.all 之前被置 true，数组字面量同步抛 TypeError，
    // rejected promise 被两个调用点都丢掉 → 面板永远停在"搜索中…"
    await runQuery('侵权')
    await flushPromises()

    expect(w.vm.loading, '加载态必须被释放').toBe(false)
    expect(w.text(), '失败原因必须说出来').toContain('检索失败')
    expect(w.text()).not.toContain('搜索中…')
  })
})
