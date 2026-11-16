// @vitest-environment jsdom
/**
 * ⌘K 全局搜索面板的两处缺陷。
 *
 * 1. 分组标题查表越界：模板用 `['项目','任务','案件','案卷','知识'][gi]` 取标题，
 *    而 gi 是 7 元素列表的下标。于是 gi=3（开庭）显示"案卷"、gi=4（期限）显示"知识"、
 *    gi=5/6（案卷/知识）显示 `undefined`——S1 新加的三个分组有两个标题是错的、
 *    两个干脆没有标题。七个分组全都有结果时这一整行标签都是乱的。
 *
 * 2. localStorage 里的检索方式不做校验：存进垃圾值（旧版本残留、手动改过）时
 *    el-radio-group 匹配不上任何一个 el-radio-button，两个按钮都不显示选中态，
 *    而 mode==='hybrid' 恒为 false——用户手动切到"混合检索"之前语义检索一直静默不工作。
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

vi.mock('vue-router', () => ({
  useRouter: () => ({ push }),
  useRoute: () => ({ query: {} }),
}))

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCallSafe: vi.fn(async (command: string) => {
    if (command === 'global_search') return globalSearch()
    return { ok: true, data: [] }
  }),
  tauriCall: vi.fn(async () => []),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    tasks: { searchTasks },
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
  vi.clearAllMocks()
  localStorage.clear()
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

// teleport / transition 必须按内置桩处理：VTU 对这两个内置组件有特殊桩，
// 写成 true 时会把默认插槽原地渲染出来，否则 Teleport 的内容被搬到 document.body，
// wrapper.text() 根本读不到。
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

/** 七个分组各给一条结果，驱动真实链路 */
function seedEveryGroup() {
  globalSearch.mockImplementation(async () => ({
    ok: true,
    data: [
      { id: 'h-1', title: '侵权庭审', itemType: 'hearing', category: '2026-11-14', snippet: '市中院', caseId: 'c-1' },
      { id: 'd-1', title: '答辩期', itemType: 'deadline', category: '2026-11-20', snippet: '民诉法', caseId: 'c-1' },
      { id: 'f-1', title: '扫描卷宗.pdf', itemType: 'file', category: 'evidence', snippet: '第 3 页', caseId: 'c-1' },
    ],
  }))
  searchTasks.mockImplementation(async () => ({
    ok: true,
    data: [{ id: 't-1', taskName: '提交答辩状', dueDate: '2026-11-15', completed: false }],
  }))
  searchCases.mockImplementation(async () => ({
    ok: true,
    data: [{ id: 'c-1', caseName: '侵权案件', clientName: '委托人甲', status: 'active' }],
  }))
  searchIndex.mockImplementation(async () => ({
    ok: true,
    data: {
      results: [{ id: 'k-1', title: '侵权要件笔记', content: '全面覆盖原则的适用', source: 'fts' }],
      semanticStatus: 'disabled',
      warning: null,
    },
  }))
  listProjects.mockImplementation(async () => ({
    ok: true,
    data: [{ id: 'p-1', name: '年度合规巡检', kind: 'personal', description: null }],
  }))
}

async function runQuery(text: string) {
  const input = wrapper!.find('input.cmdk-input')
  await input.setValue(text)
  await new Promise(r => setTimeout(r, 260))
  await flushPromises()
}

describe('GlobalSearch · 分组标题', () => {
  it('七个分组的标题逐个正确，不越界也不出现 undefined', async () => {
    seedEveryGroup()
    wrapper = mountPanel()
    await flushPromises()
    await runQuery('侵权')

    const labels = wrapper!.findAll('.cmdk-group-label > span:first-child').map(el => el.text())
    expect(labels).toEqual(['项目', '任务', '案件', '开庭', '期限', '案卷', '知识'])
    // 旧代码：开庭显示"案卷"、期限显示"知识"、案卷与知识显示 undefined
    expect(wrapper!.text()).not.toContain('undefined')
    expect(wrapper!.findAll('.cmdk-item').length).toBeGreaterThanOrEqual(7)
  })
})

describe('GlobalSearch · 检索方式', () => {
  it('localStorage 里是垃圾值时回落到关键词检索', async () => {
    localStorage.setItem('casy_global_search_mode', 'hybrid-plus-turbo')
    wrapper = mountPanel()
    await flushPromises()
    const vm = wrapper!.vm as unknown as { mode: string }
    expect(vm.mode).toBe('keyword')
  })

  it('localStorage 里是合法值时照旧采用', async () => {
    localStorage.setItem('casy_global_search_mode', 'hybrid')
    wrapper = mountPanel()
    await flushPromises()
    const vm = wrapper!.vm as unknown as { mode: string }
    expect(vm.mode).toBe('hybrid')
  })
})
