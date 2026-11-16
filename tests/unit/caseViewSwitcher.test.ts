// @vitest-environment jsdom
/**
 * CaseViewSwitcher —— 案件三视图（列表 / 看板 / 关系网络）的入口。
 *
 * 守住的边界：
 *   `/cases/kanban` 与 `/cases/network` 在 router 里注册得好好的，但此前全仓库
 *   没有一处链接过去（侧边栏只有"案件 → /cases"，两个子视图页头也只有
 *   "← 返回列表"），于是 KanbanView / CaseNetworkView 对用户完全不可见。
 *   这三个用例钉住"可达"与"不高亮错的那一颗"。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { createRouter, createMemoryHistory } from 'vue-router'
import ElementPlus from 'element-plus'
import i18n from '../../src/locales'
import CaseViewSwitcher from '../../src/modules/cases/components/CaseViewSwitcher.vue'

// CaseListView 的 onMounted 会同时拉案件和任务，缺 casyContext.tasks 会让
// store 里抛 TypeError（unhandled rejection）。
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    on: () => () => {},
    emit: () => {},
    cases: { list: async () => ({ ok: true, data: [] }), get: async () => ({ ok: true, data: null }) },
    tasks: { list: async () => ({ ok: true, data: [] }) },
  },
}))

let wrapper: VueWrapper | undefined
let router: ReturnType<typeof createRouter>

beforeEach(() => {
  router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/cases', name: 'cases', component: { template: '<div />' } },
      { path: '/cases/kanban', name: 'case-kanban', component: { template: '<div />' } },
      { path: '/cases/network', name: 'case-network', component: { template: '<div />' } },
      { path: '/cases/:id', name: 'case-detail', component: { template: '<div />' } },
    ],
  })
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
})

async function setup(startPath = '/cases') {
  // 注意顺序：必须先 push 再 isReady()。createMemoryHistory 的初始位置是 '/'，
  // 没有任何路由匹配它，此时 isReady() 永远不会 resolve（推过之后再调就正常）。
  await router.push(startPath)
  await router.isReady()
  wrapper = mount(CaseViewSwitcher, {
    global: { plugins: [router, createPinia(), ElementPlus, i18n] },
  })
  await flushPromises()
  return wrapper
}

describe('CaseViewSwitcher', () => {
  it('exposes all three case views, which had no entry point anywhere before', async () => {
    const w = await setup()
    const labels = w.findAll('button.switch-btn').map((b) => b.text())
    expect(labels).toEqual(['列表', '看板', '关系'])
  })

  it('navigates to the kanban and network routes', async () => {
    const w = await setup()
    await w.findAll('button.switch-btn')[1].trigger('click')
    await flushPromises()
    expect(router.currentRoute.value.name).toBe('case-kanban')

    await w.findAll('button.switch-btn')[2].trigger('click')
    await flushPromises()
    expect(router.currentRoute.value.name).toBe('case-network')

    await w.findAll('button.switch-btn')[0].trigger('click')
    await flushPromises()
    expect(router.currentRoute.value.name).toBe('cases')
  })

  it('does not re-push the route that is already active', async () => {
    const w = await setup('/cases/kanban')
    const before = router.currentRoute.value.fullPath
    const pushSpy = vi.spyOn(router, 'push')

    await w.findAll('button.switch-btn')[1].trigger('click')
    await flushPromises()
    expect(pushSpy).not.toHaveBeenCalled()
    expect(router.currentRoute.value.fullPath).toBe(before)
  })

  it('marks exactly one option as current, and none outside the three views', async () => {
    const w = await setup('/cases/network')
    expect(w.findAll('button[aria-current="true"]').length).toBe(1)
    expect(w.find('button[aria-current="true"]').text()).toBe('关系')

    // /cases/:id 详情页不属于这三个视图：一颗都不高亮，别给错的"当前视图"信号
    await router.push('/cases/some-id')
    await flushPromises()
    expect(w.findAll('button[aria-current="true"]').length).toBe(0)
  })
})

describe('三个案件视图互相可达（这才是本组件存在的理由）', () => {
  // 修前 /cases/kanban 与 /cases/network 在 router 里注册得好好的，
  // 但三个视图的模板里一个 CaseViewSwitcher 都没有——全仓库也没有别的链接过去。
  // 组件自己有测试还不够：必须在三个宿主页面里各自出现一次。
  const HOSTS = [
    { file: '../../src/modules/cases/views/CaseListView.vue', name: 'CaseListView', start: '/cases' },
    { file: '../../src/modules/cases/views/KanbanView.vue', name: 'KanbanView', start: '/cases/kanban' },
    { file: '../../src/modules/cases/views/CaseNetworkView.vue', name: 'CaseNetworkView', start: '/cases/network' },
  ]

  for (const host of HOSTS) {
    it(`${host.name} 挂着切换器`, async () => {
      const mod = await import(/* @vite-ignore */ host.file)
      await router.push(host.start)
      await router.isReady()
      const mounted = mount(mod.default, {
        global: {
          plugins: [router, createPinia(), ElementPlus, i18n],
          stubs: {
            CaseFilterBar: true, CaseWizard: true, CaseAttributes: true, ProcedureBoard: true,
            WhiteboardEntry: true, CaseImportDialog: true, StateFeedback: true, EmptyState: true,
            SkeletonCard: true, VueDraggable: true, ContextMenu: true,
          },
          directives: { loading: () => {} },
          mocks: { $route: router.currentRoute.value },
        },
      })
      const found = mounted.findAllComponents(CaseViewSwitcher)
      expect(found.length, `${host.name} 必须提供三个案件视图的入口`).toBe(1)
      mounted.unmount()
    })
  }
})
