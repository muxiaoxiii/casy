// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import { createI18n } from 'vue-i18n'
import ElementPlus from 'element-plus'
import CalendarView from '../../src/modules/calendar/views/CalendarView.vue'
import { fixtureServices } from '../fixtures/calendar-ui/data.js'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))
let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())
/** 按视图 key 切换（新增视图时下标会移位；文案受 i18n 影响，故用 data-view） */
async function switchView(wrapper: any, key: string) {
  const button = wrapper.findAll('.switch-btn').find((node: any) => node.attributes('data-view') === key)
  if (!button) throw new Error(`未找到视图按钮：${key}`)
  await button.trigger('click')
}

async function setup(mode = 'mixed') {
  Object.assign(context, fixtureServices(mode))
  const router = createRouter({ history: createMemoryHistory(), routes: [
    { path: '/calendar', component: { template: '<div />' } },
    { path: '/cases/:id', name: 'case-detail', component: { template: '<div />' } },
    { path: '/tasks', name: 'tasks', component: { template: '<div />' } },
  ] })
  await router.push('/calendar?date=2026-09-25&view=timeline')
  await router.isReady()
  wrapper = mount(CalendarView, { global: {
    plugins: [router, ElementPlus, createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} })],
    stubs: { PersonalDaysDialog: true, ElDialog: { props: ['modelValue', 'title'], template: '<section v-if="modelValue" role="dialog" :aria-label="title"><slot/><slot name="footer"/></section>' } },
  } })
  await flushPromises()
  return { wrapper, router }
}
describe('calendar timeline interactions', () => {
  it('shows holiday-only dates with source, name and an explicit empty schedule', async () => {
    const { wrapper } = await setup('holidays')
    expect(wrapper.findAll('.timeline-date-group')).toHaveLength(5)
    expect(wrapper.findAll('.timeline-event-card')).toHaveLength(0)
    expect(wrapper.get('[aria-label="2026年9月25日"]').text()).toContain('个人休息安排')
    expect(wrapper.get('[aria-label="2026年9月25日"]').text()).toContain('法定休')
    expect(wrapper.get('[aria-label="2026年9月25日"]').text()).toContain('自休')
    expect(wrapper.findAll('.timeline-holiday-note').every(row => row.text().includes('当日暂无已排期事项'))).toBe(true)
  })
  it('shows a useful empty state when no work or holidays exist', async () => {
    const { wrapper } = await setup('empty')
    expect(wrapper.get('.timeline-empty-hint').text()).toContain('暂无已排期')
  })
  it('opens the original task fields without duplicating its calendar projection', async () => {
    const { wrapper } = await setup()
    const cards = wrapper.findAll('.timeline-event-card').filter(card => card.text().includes('核对证据目录'))
    expect(cards).toHaveLength(1)
    await cards[0].trigger('click')
    const dialog = wrapper.get('[aria-label="编辑任务详情"]')
    expect((dialog.get('input[type=date]').element as HTMLInputElement).value).toBe('2026-09-25')
    expect((dialog.get('input[type=time]').element as HTMLInputElement).value).toBe('09:00')
    expect((dialog.get('input[type=number]').element as HTMLInputElement).value).toBe('90')
    expect((dialog.get('select').element as HTMLSelectElement).value).toBe('case1')
    expect((dialog.get('textarea').element as HTMLTextAreaElement).value).toBe('原始任务说明')
  })
  it('opens ordinary events as events with their end time and notes', async () => {
    const { wrapper } = await setup()
    await wrapper.findAll('.timeline-event-card').find(card => card.text().includes('独立日程'))!.trigger('click')
    const dialog = wrapper.get('[aria-label="编辑日程排期"]')
    expect(dialog.findAll('input[type=time]').map(el => (el.element as HTMLInputElement).value)).toEqual(['11:00', '12:00'])
    expect((dialog.get('textarea').element as HTMLTextAreaElement).value).toBe('原始日程备注')
  })
  it.each([['开庭核对', 'hearings'], ['上诉期限', 'tracks']])('routes %s to its original case tab', async (title, tab) => {
    const { wrapper, router } = await setup()
    await wrapper.findAll('.timeline-event-card').find(card => card.text().includes(title))!.trigger('click')
    await flushPromises()
    expect(router.currentRoute.value.params.id).toBe('case1')
    expect(router.currentRoute.value.query.tab).toBe(tab)
  })
  it('supports checkbox change for case filtering, keeping holiday context', async () => {
    const { wrapper } = await setup()
    await wrapper.findAll('.case-native-checkbox')[2].setValue(true)
    expect(wrapper.text()).not.toContain('核对证据目录')
    expect(wrapper.text()).toContain('中秋节')
    await wrapper.findAll('.case-native-checkbox')[0].setValue(true)
    expect(wrapper.text()).toContain('核对证据目录')
    await wrapper.findAll('.case-native-checkbox')[0].setValue(false)
    expect(wrapper.text()).not.toContain('核对证据目录')
    expect((wrapper.findAll('.case-native-checkbox')[0].element as HTMLInputElement).checked).toBe(false)
  })
  // 议程视图原先调用一个不存在的 getCaseName(task)，模板编译成
  // `_ctx.getCaseName(_ctx.task)`，于是每个带 caseId 的任务行一渲染就抛
  // TypeError，整个议程视图白屏。这条测试锁住"能渲染 + 案件名真的显示出来"。
  // 议程是"从今天起 14 天"，所以任务得落在真实今天——共享 fixture 的 2026-09-25
  // 落在窗口之外，渲染出来必然是空列表，那样即使崩了也看不出来。
  function todayISO() {
    const now = new Date()
    return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`
  }

  async function mountAgenda(view = 'agenda') {
    const base = fixtureServices('mixed')
    const today = todayISO()
    base.tasks = { list: () => Promise.resolve({ ok: true, data: [
      { id: 'task-today', taskName: '今日待办', startDate: today, dueDate: today, startTime: '09:00', estimatedMinutes: 60, caseId: 'case1', completed: 0 },
    ] }) }
    Object.assign(context, base)
    const router = createRouter({ history: createMemoryHistory(), routes: [
      { path: '/calendar', component: { template: '<div />' } },
      { path: '/cases/:id', name: 'case-detail', component: { template: '<div />' } },
      { path: '/tasks', name: 'tasks', component: { template: '<div />' } },
    ] })
    await router.push(`/calendar?date=${today}&view=${view}`)
    await router.isReady()
    const local = mount(CalendarView, { global: {
      plugins: [router, ElementPlus, createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} })],
      stubs: { PersonalDaysDialog: true, ElDialog: { props: ['modelValue', 'title'], template: '<section v-if="modelValue" role="dialog" :aria-label="title"><slot/><slot name="footer"/></section>' } },
    } })
    await flushPromises()
    return local
  }

  it('renders the agenda view with real case names instead of throwing', async () => {
    const local = await mountAgenda()
    const rows = local.findAll('.agenda-item.is-task')
    expect(rows.length).toBeGreaterThan(0)
    // 带 caseId 的行必须显示案件名：不能为空，也不能是机器键
    const label = rows[0].find('.agenda-item-case')
    expect(label.exists()).toBe(true)
    expect(label.text().trim()).toContain('测试案件')
    local.unmount()
  })

  // `?view=agenda` 深链原先被视图白名单漏掉，静默回落到月视图：
  // 用户在议程里刷新或分享链接就跳回月视图，且没有任何提示。
  it('honours ?view=agenda deep links instead of silently falling back to month', async () => {
    const local = await mountAgenda('agenda')
    expect(local.find('.agenda-layout').exists()).toBe(true)
    expect(local.find('.timeline-global-layout').exists()).toBe(false)
    local.unmount()
  })

  // 取消独立计划后任务只剩截止日期：月/周/日/议程四个视图都不能把它弄丢。
  it('keeps a task whose independent plan was cleared visible by its due date', async () => {
    const base = fixtureServices('mixed')
    const today = todayISO()
    base.tasks = { list: () => Promise.resolve({ ok: true, data: [
      { id: 'task-today', taskName: '计划已取消', startDate: today, dueDate: today, caseId: 'case1', completed: 0 },
    ] }) }
    // save_task_plan(null, null) 留下的正是这种起止皆空的计划行
    base.calendar = { ...base.calendar, taskPlans: () => Promise.resolve({ ok: true, data: [
      { taskId: 'task-today', startDate: null, endDate: null, revision: 1 },
    ] }) }
    Object.assign(context, base)
    const router = createRouter({ history: createMemoryHistory(), routes: [
      { path: '/calendar', component: { template: '<div />' } },
    ] })
    await router.push(`/calendar?date=${today}&view=agenda`)
    await router.isReady()
    const local = mount(CalendarView, { global: {
      plugins: [router, ElementPlus, createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} })],
      stubs: { PersonalDaysDialog: true, ElDialog: { props: ['modelValue', 'title'], template: '<section v-if="modelValue" role="dialog" :aria-label="title"><slot/><slot name="footer"/></section>' } },
    } })
    await flushPromises()
    const rows = local.findAll('.agenda-item.is-task')
    expect(rows.length).toBe(1)
    expect(rows[0].text()).toContain('计划已取消')
    local.unmount()
  })

  it('propagates saved Gantt ranges into month and year views while retaining task deadlines', async () => {
    const { wrapper } = await setup('gantt')
    await switchView(wrapper, 'forecast')
    await wrapper.findAll('.forecast-mode-switch button')[1].trigger('click')
    await flushPromises()
    await wrapper.get('[aria-label="移动计划：核对证据目录"]').trigger('keydown', { key: 'ArrowRight' })
    await flushPromises();await wrapper.get('.plan-form').trigger('submit'); await flushPromises()
    expect(wrapper.get('.task-deadline').attributes('title')).toContain('2026-09-25')
    await switchView(wrapper, 'month'); await flushPromises()
    const ribbons=wrapper.findAll('[title]').filter(el=>el.attributes('title')?.includes('核对证据目录 (2026-09-26 ~ 2026-09-28)'))
    expect(ribbons).toHaveLength(3)
    await switchView(wrapper, 'year'); await flushPromises()
    expect(wrapper.get('[aria-label^="2026-09-28 ·"]').attributes('aria-label')).toContain('2 项任务')
  })

})
