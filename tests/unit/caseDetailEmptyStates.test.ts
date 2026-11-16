// @vitest-environment jsdom
/**
 * CaseDetailView 的 V3 体验打磨回归。
 *
 * 守住的边界（全部是先复现红、再修、再恢复逐字节一致的）：
 *   1. **开庭筛选出 0 条时，卡片正文必须有一句话。** 修前"没有符合当前筛选的
 *      开庭"的 v-if 是 `filteredHearings.length && hearings.length` ——和表格
 *      的 v-if 一模一样：筛出结果时表格和空态上下摞着渲染，筛出 0 条时两个
 *      v-if 都不成立、v-else-if 也不成立 → 卡片正文全空。
 *   2. **读不到案件时不许渲染一整套 0。** 修前 tab 栏和所有面板没有门闩，
 *      caseData 为 null 时照样渲染"任务统计 0/0/0/0 / 关联案件 (0)"。
 *   3. **进度环必须跟着数据走。** 修前 conic-gradient 的停止点写死 65%。
 *   4. **空态里的主按钮必须真的有动作。** EmptyState 的预设自带 actionText，
 *      没接 @action 就是一颗死按钮。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { reactive } from 'vue'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import CaseDetailView from '../../src/modules/cases/views/CaseDetailView.vue'

const state = vi.hoisted(() => ({
  route: null as any,
  get: vi.fn(),
  listHearings: vi.fn(),
  timeline: vi.fn(),
  relations: vi.fn(),
  push: vi.fn(),
  replace: vi.fn(),
  listTasks: vi.fn(),
}))

vi.mock('vue-router', () => ({
  useRoute: () => state.route,
  useRouter: () => ({ push: state.push, replace: state.replace }),
}))
vi.mock('element-plus', () => ({
  ElMessage: { error: vi.fn(), success: vi.fn(), warning: vi.fn(), info: vi.fn() },
}))
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    on: () => () => {},
    emit: () => {},
    cases: {
      get: state.get,
      listHearings: state.listHearings,
      timeline: state.timeline,
      relations: state.relations,
      caseTypeMetrics: async () => ({ ok: true, data: null }),
    },
    tasks: { list: state.listTasks },
    files: { list: async () => ({ ok: true, data: [] }) },
    knowledge: { search: async () => ({ ok: true, data: [] }) },
  },
}))

let view: VueWrapper | undefined

afterEach(() => {
  view?.unmount()
  view = undefined
  vi.clearAllMocks()
})

const CASE = {
  id: 'a',
  caseName: '某实用新型专利侵权纠纷',
  caseNo: '（2026）京01民初1234号',
  track: 'civil_tort',
  caseRoute: '民事诉讼',
}

function stubComponents() {
  return {
    // 子组件一律 stubbed：这里测的是 CaseDetailView 自己的门闩与绑定
    ProcedureBoard: true,
    CaseFilesPanel: true,
    CaseAttributes: true,
    CaseSourceRecords: true,
    CasePersonsPanel: true,
    WhiteboardEntry: true,
    EmptyState: {
      name: 'EmptyState',
      props: ['type', 'title', 'description', 'actionText', 'hideAction', 'compact', 'icon'],
      emits: ['action'],
      template: '<div class="es" :data-type="type" :data-title="title"><button class="es-action" @click="$emit(\'action\')">{{ actionText }}</button></div>',
    },
  }
}

async function setup(overrides: { hearings?: any[]; tasks?: any[]; caseOk?: boolean } = {}) {
  state.get.mockResolvedValue(overrides.caseOk === false
    ? { ok: false, error: '案件不存在: a' }
    : { ok: true, data: CASE })
  state.listHearings.mockResolvedValue({ ok: true, data: overrides.hearings ?? [] })
  state.timeline.mockResolvedValue({ ok: true, data: [] })
  state.relations.mockResolvedValue({ ok: true, data: [] })
  state.listTasks.mockResolvedValue({ ok: true, data: overrides.tasks ?? [] })
  state.route = reactive({ params: { id: 'a' }, query: { tab: 'overview' } })

  view = mount(CaseDetailView, {
    global: {
      plugins: [createPinia()],
      stubs: stubComponents(),
      directives: { loading: () => {} },
    },
  })
  for (let i = 0; i < 25; i += 1) await flushPromises()
  return view
}

describe('CaseDetailView 开庭筛选空态', () => {
  it('shows a message instead of a blank card when the filter matches nothing', async () => {
    const w = await setup({
      hearings: [
        { id: 'h1', hearingName: '一审第一次开庭', hearingDate: '2026-11-01', status: 'held' },
        { id: 'h2', hearingName: '一审第二次开庭', hearingDate: '2026-12-01', status: 'scheduled' },
      ],
    })
    w.vm.activeTab = 'hearings'
    await flushPromises()

    // 有结果：表格在，空态不在
    expect(w.find('table').exists()).toBe(true)
    expect(w.findAll('.es[data-title="没有符合当前筛选的开庭"]').length).toBe(0)

    // 筛一个不存在的状态 → 0 条
    w.vm.hearingFilter.status = 'cancelled'
    await flushPromises()
    const empty = w.findAll('.es[data-title="没有符合当前筛选的开庭"]')
    expect(empty.length, '筛出 0 条时正文不能是空白').toBe(1)
    expect(w.find('table').exists()).toBe(false)
  })

  it('keeps the "no hearings at all" state separate from the "filtered to nothing" state', async () => {
    const w = await setup({ hearings: [] })
    w.vm.activeTab = 'hearings'
    await flushPromises()
    expect(w.findAll('.es[data-title="暂无开庭排期"]').length).toBe(1)
    expect(w.findAll('.es[data-title="没有符合当前筛选的开庭"]').length).toBe(0)
  })
})

describe('CaseDetailView 读取失败时的呈现', () => {
  it('does not render a full pane of zeros when the case itself failed to load', async () => {
    const w = await setup({ caseOk: false })
    // tab 栏整块不该出现
    expect(w.find('.detail-tabs').exists(), 'caseData 为 null 时不该渲染 tab 栏').toBe(false)
    // 那张"任务统计"卡也不该出现
    expect(w.text()).not.toContain('任务统计')
    // 但必须有一句人能行动的话
    expect(w.text()).toContain('案件内容读取失败')
  })
})

describe('CaseDetailView 进度环', () => {
  it('binds the donut sweep to the real completion ratio', async () => {
    const tasks = [
      { id: 't1', taskName: '一', completed: true, taskType: 'action' },
      { id: 't2', taskName: '二', completed: true, taskType: 'action' },
      { id: 't3', taskName: '三', completed: false, taskType: 'action' },
      { id: 't4', taskName: '四', completed: false, taskType: 'action' },
    ]
    const w = await setup({ tasks })
    const style = (w.find('.donut-outer').attributes('style') || '')
    expect(style, '2/4 必须是 50%，不是写死的 65%').toContain('var(--c-primary) 50%')
  })

  it('reports 0% for a case with no tasks, not 100%', async () => {
    const w = await setup({ tasks: [] })
    const style = (w.find('.donut-outer').attributes('style') || '')
    expect(style).toContain('var(--c-primary) 0%')
  })
})

describe('CaseDetailView 空态主按钮', () => {
  it('wires the empty-state action buttons to real handlers', async () => {
    const w = await setup({ hearings: [] })
    w.vm.activeTab = 'tasks'
    await flushPromises()
    const empty = w.findAll('.es[data-title="本案暂无关联任务"]')
    expect(empty.length).toBe(1)
    // 那颗按钮派发 action 时必须真的做一件事：这里与右上角主按钮同一条路径
    // ——推到 /tasks?capture=task&caseId=<本案>（TasksView 的 applyCaptureIntent 消费）
    await empty[0].find('.es-action').trigger('click')
    await flushPromises()
    expect(state.push, '"本案暂无关联任务"的主按钮不能是死的').toHaveBeenCalledWith({
      name: 'tasks',
      query: { capture: 'task', caseId: 'a' },
    })
  })

  it('wires the hearing empty state to the real "add hearing" dialog', async () => {
    const w = await setup({ hearings: [] })
    w.vm.activeTab = 'hearings'
    await flushPromises()
    const empty = w.findAll('.es[data-title="暂无开庭排期"]')
    expect(empty.length).toBe(1)
    await empty[0].find('.es-action').trigger('click')
    await flushPromises()
    expect(w.vm.showHearingDialog, '"暂无开庭排期"的主按钮不能是死的').toBe(true)
  })
})
