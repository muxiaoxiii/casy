// @vitest-environment jsdom
/**
 * TasksView 的深链接线。
 *
 * 守住的边界：**生产者必须用目标视图真的会读的参数。**
 *   · `CaseDetailView.addNewTask()` 推 `?capture=task&caseId=<id>`
 *   · `CaseDetailView` 的任务统计四个格子推 `?caseId=<id>`
 * 而这里修前一个参数都不读——点完落到任务页，左侧案件筛选还是上一次留下的
 * （`useViewMemory` 甚至会把它恢复成"全部案件"），快速捕获框也没有焦点。
 * 全仓 grep 只能找到生产者、找不到消费点，正是死链的定义。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { createRouter, createMemoryHistory } from 'vue-router'
import ElementPlus from 'element-plus'
import TasksView from '../../src/modules/tasks/views/TasksView.vue'

const calls = vi.hoisted(() => ({
  list: vi.fn(),
  casesList: vi.fn(),
  areas: vi.fn(),
  create: vi.fn(),
  savedFilters: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    tasks: { list: calls.list, areas: calls.areas, create: calls.create },
    cases: { list: calls.casesList },
    settings: { savedFilters: calls.savedFilters },
    // observeChanges 走插件 fiber 总线订阅领域变更；这里给空实现即可
    on: () => () => {},
    emit: () => {},
  },
}))

const CASES = [
  { id: 'c1', caseName: '合成侵权案', caseNo: '（2026）沪01民初1号' },
  { id: 'c2', caseName: '劳动争议' },
]

let wrapper: VueWrapper | undefined
let router: ReturnType<typeof createRouter>

beforeEach(() => {
  calls.list.mockResolvedValue({ ok: true, data: [] })
  calls.casesList.mockResolvedValue({ ok: true, data: CASES })
  calls.areas.mockResolvedValue({ ok: true, data: [] })
  calls.create.mockResolvedValue({ ok: true, data: { id: 't9' } })
  calls.savedFilters.mockResolvedValue({ ok: true, data: [] })
  router = createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/tasks', component: { template: '<div />' } }],
  })
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
})

async function setup(query = '') {
  // `useViewMemory` 的 memory Map 是**模块级**的，跨 mount 不清。不清模块缓存的话，
  // 上一个用例把 selectedCaseFilter 设成 'c1'，下一个用例一挂载就被恢复成 'c1'，
  // 于是"案件不存在"的断言永远绿不了——那是测试隔离问题，不是产品行为。
  vi.resetModules()
  const TasksView = (await import('../../src/modules/tasks/views/TasksView.vue')).default
  await router.push(`/tasks${query}`)
  await router.isReady()
  wrapper = mount(TasksView, {
    global: {
      plugins: [router, createPinia(), ElementPlus],
      stubs: {
        ContextMenu: true,
        TaskRow: true,
        TaskQuickEditor: true,
        AreasDialog: true,
        PerspectiveManager: true,
        StateFeedback: true,
        EmptyState: true,
        ListToolbar: true,
        ViewSchemePicker: true,
        SkeletonCard: true,
        VueDraggable: true,
      },
    },
  })
  for (let i = 0; i < 20; i += 1) await flushPromises()
  return wrapper
}

describe('TasksView 深链接收', () => {
  it('applies the case filter that CaseDetailView sends', async () => {
    const w = await setup('?caseId=c1')
    // 走的是 selectCase 那条路（与在侧栏点这个案件完全一致），所以筛选值必须落下来
    expect(w.vm.selectedCaseFilter).toBe('c1')
  })

  it('says so when the case in the link no longer exists', async () => {
    const w = await setup('?caseId=gone')
    expect(w.vm.selectedCaseFilter).toBe('all')
    // ElMessage 是 teleport 到 body 的，不在 wrapper 里
    expect(document.body.textContent).toContain('未找到对应案件')
  })

  it('says so when the case list itself failed to load', async () => {
    calls.casesList.mockResolvedValue({ ok: false, error: 'CAS-2010|数据库已锁定' })
    const w = await setup('?caseId=c1')
    // 不能静默停在"全部案件"——那会让用户以为这个案件下真的没有任务
    expect(w.vm.selectedCaseFilter).toBe('all')
    expect(w.text()).toContain('CAS-2010')
  })

  it('strips the consumed params so a refresh does not re-fire them', async () => {
    await setup('?capture=task&caseId=c1')
    expect(router.currentRoute.value.query).toEqual({})
  })

  it('leaves the query alone when it carries no task intent', async () => {
    await setup('?metric=dueToday')
    expect(router.currentRoute.value.query).toEqual({ metric: 'dueToday' })
  })
})
